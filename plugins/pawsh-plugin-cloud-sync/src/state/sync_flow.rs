//! Connectivity tests, push/pull flows, interactive conflict resolution, and debounced auto-sync.

use super::CloudSyncCoordinator;
use super::execution::PullOutcome;
use super::execution::PushOutcome;
use super::execution::execute_pull_full;
use super::execution::execute_push_full;
use super::types::PendingSyncAction;
use super::types::SavedSecretHints;
use super::types::SyncNotice;
use super::types::SyncOp;
use super::types::SyncStatus;
use crate::config::MAX_AUTO_SYNC_DEBOUNCE_SECS;
use crate::config::MIN_AUTO_SYNC_DEBOUNCE_SECS;
use crate::crypto::PERSONAL_NAMESPACE;
use crate::crypto::PERSONAL_VAULT_ID;
use crate::crypto::save_encrypted_credentials;
use crate::history::RecordSnapshotParams;
use crate::history::SnapshotReason;
use crate::payload::write_custom_themes;
use crate::providers::build_provider;
use crate::vault::import_contributor_scopes;
use crate::vault::import_ssh_credentials_in_memory;
use crate::vault::import_ssh_key_pairs;
use pawsh_plugin_api::HostAction;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl CloudSyncCoordinator {
    /// Tests connectivity & authentication against the currently selected third-party provider.
    pub fn test_connection(self: &Arc<Self>) -> Vec<HostAction> {
        let (cfg, secrets, should_persist_on_ok, runtime) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let (_, sec) = st.collect_persistable_secrets();
            st.config.sanitize();
            let cfg = st.config.clone();

            // If vault is locked and saved credentials exist for a secret-requiring provider,
            // give a direct actionable prompt to unlock instead of a cryptic missing-key error.
            if !st.is_unlocked()
                && st.active_provider_missing_secret()
                && st.has_saved_credentials()
            {
                st.set_error_notice(
                    SyncNotice::VaultLockedForTest,
                    "Vault is locked. Unlock the vault first to restore saved provider credentials before testing connection.",
                );
                return vec![HostAction::NotifyPluginUi];
            }

            let should_persist = st.is_unlocked()
                && cfg.remember_encrypted_credentials
                && !sec.is_empty()
                && !st.config_root.as_os_str().is_empty();
            st.status = SyncStatus::Busy(SyncOp::Testing);
            st.status_notice = None;
            (cfg, sec, should_persist, st.runtime.clone())
        };

        let Some(rt) = runtime else {
            let mut st = self.inner.write();
            st.set_raw_error("async runtime unavailable");
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        rt.spawn(async move {
            let result = match build_provider(&cfg, &secrets) {
                Ok(provider) => provider.test_connection().await,
                Err(err) => Err(err),
            };
            match result {
                Ok(msg) => {
                    {
                        let mut st = coord.inner.write();
                        st.status = SyncStatus::Ready(msg);
                        st.status_notice = None;
                    }
                    if should_persist_on_ok {
                        coord.persist_credentials_quietly();
                    }
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                }
                Err(err) => {
                    coord.inner.write().set_sync_error(&err);
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                }
            }
        });

        vec![HostAction::NotifyPluginUi]
    }

    /// Encrypts and pushes selected local Pawsh settings (and opt-in Encrypted Vault scopes) to the
    /// configured provider, recording an encrypted revision snapshot and building a structured
    /// [`ConflictSession`] if a remote conflict is detected.
    pub fn push_now(self: &Arc<Self>, force: bool) -> Vec<HostAction> {
        let (
            cfg,
            secrets,
            pass,
            snap_provider,
            contributors,
            runbooks_provider,
            history_service,
            cred_store,
            ssh_dir,
            vault_path,
            has_config_root,
            secrets_gen,
            base_snap,
            runtime,
        ) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let Some(pass) = st.passphrase.clone() else {
                st.set_error_notice(
                    SyncNotice::VaultLockedForSync,
                    "Vault is locked. Unlock the sync vault with your passphrase first.",
                );
                return vec![HostAction::NotifyPluginUi];
            };
            let Some(snap_provider) = st.snapshot_provider.clone() else {
                st.set_raw_error("settings snapshot service unavailable");
                return vec![HostAction::NotifyPluginUi];
            };
            let (_, sec) = st.collect_persistable_secrets();
            st.config.sanitize();
            let cfg = st.config.clone();
            let has_root = !st.config_root.as_os_str().is_empty();
            st.status = SyncStatus::Busy(SyncOp::Pushing);
            st.status_notice = None;
            (
                cfg,
                sec,
                pass,
                snap_provider,
                st.sync_contributors.clone(),
                st.runbooks_provider.clone(),
                st.history_service.clone(),
                Arc::clone(&st.credential_store),
                st.effective_ssh_dir(),
                st.credentials_vault_path(),
                has_root,
                st.secrets_gen,
                st.last_synced_base.clone(),
                st.runtime.clone(),
            )
        };

        let Some(rt) = runtime else {
            let mut st = self.inner.write();
            st.set_raw_error("async runtime unavailable");
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        rt.spawn(async move {
            let provider = match build_provider(&cfg, &secrets) {
                Ok(p) => p,
                Err(err) => {
                    coord.inner.write().set_sync_error(&err);
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }
            };

            let outcome = execute_push_full(
                provider.as_ref(),
                &cfg,
                &pass,
                snap_provider.as_ref(),
                contributors.as_deref(),
                runbooks_provider.as_deref(),
                history_service.as_deref(),
                Some(cred_store.as_ref()),
                ssh_dir.as_deref(),
                base_snap.as_ref(),
                force,
                cfg.vault_kdf_profile.params(),
                true,
            )
            .await;

            match outcome {
                PushOutcome::Pushed {
                    envelope_hash,
                    revision,
                    updated_at,
                    etag,
                    created_gist_id,
                    pushed_snapshot,
                    scope_statuses,
                } => {
                    let saved_creds = if cfg.remember_encrypted_credentials
                        && has_config_root
                        && !secrets.is_empty()
                    {
                        let pass_c = pass.clone();
                        let sec_c = secrets.clone();
                        let vp = vault_path.clone();
                        tokio::task::spawn_blocking(move || {
                            save_encrypted_credentials(&vp, &sec_c, &pass_c).is_ok()
                        })
                        .await
                        .unwrap_or(false)
                    } else {
                        false
                    };

                    // Record encrypted revision snapshot on blocking pool.
                    if let Some(ref snap) = pushed_snapshot {
                        coord
                            .record_history_entry_async(
                                PERSONAL_VAULT_ID.to_string(),
                                PERSONAL_NAMESPACE.to_string(),
                                snap.clone(),
                                pass.clone(),
                                RecordSnapshotParams {
                                    revision,
                                    device_id: cfg.device_id.clone(),
                                    author_label: cfg.device_name.clone(),
                                    reason: SnapshotReason::PostPush,
                                    scopes: cfg.scopes.as_labels(),
                                    cipher: cfg.vault_cipher,
                                    kdf_params: cfg.vault_kdf_profile.params(),
                                },
                            )
                            .await;
                    }

                    let updated_toml = {
                        let mut st = coord.inner.write();
                        if saved_creds {
                            st.has_disk_credentials_vault = true;
                            st.saved_secret_hints = SavedSecretHints::from_secrets(&secrets);
                            st.sealed_session_secrets = None;
                            if st.secrets_gen == secrets_gen {
                                st.persisted_secrets_gen = secrets_gen;
                            }
                        }
                        if let Some(gid) = created_gist_id {
                            st.config.gist_id.clone_from(&gid);
                            st.inputs.gist_id.set_text(gid);
                        }
                        st.config.last_synced_hash = Some(envelope_hash);
                        st.config.last_synced_revision = revision;
                        st.config.last_synced_at = Some(updated_at.clone());
                        st.config.last_remote_etag = etag;
                        st.last_synced_base = pushed_snapshot;
                        st.personal_scope_statuses = scope_statuses;
                        st.active_conflict = None;
                        let msg = format!("Pushed encrypted vault (rev {revision})");
                        st.set_synced_notice(
                            updated_at,
                            revision,
                            SyncNotice::Pushed { revision },
                            msg,
                        );
                        st.config.to_toml()
                    };

                    coord.push_async_actions(vec![
                        PendingSyncAction::SavePluginConfig(updated_toml),
                        PendingSyncAction::NotifyPluginUi,
                    ]);
                }
                PushOutcome::Conflict {
                    remote_device,
                    remote_updated_at,
                    remote_revision,
                    remote_hash,
                    conflict_session,
                } => {
                    if cfg.remember_encrypted_credentials && has_config_root && !secrets.is_empty()
                    {
                        coord.persist_credentials_quietly();
                    }
                    {
                        let mut st = coord.inner.write();
                        st.active_conflict = conflict_session.map(|c| *c);
                        st.status = SyncStatus::Conflict {
                            remote_device,
                            remote_updated_at,
                            remote_revision,
                            remote_hash,
                        };
                        st.status_notice = None;
                    }
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                }
                PushOutcome::ScopeError {
                    message,
                    scope_statuses,
                } => {
                    coord.inner.write().personal_scope_statuses = scope_statuses;
                    coord.fail_sync(message);
                }
                PushOutcome::Error(err) => {
                    coord.fail_sync(err);
                }
            }
        });

        vec![HostAction::NotifyPluginUi]
    }

    /// Downloads, authenticates, decrypts, and live-applies the remote encrypted envelope/vault.
    pub fn pull_now(self: &Arc<Self>) -> Vec<HostAction> {
        let (
            cfg,
            secrets,
            pass,
            snap_provider,
            contributors,
            runbooks_provider,
            history_service,
            cred_store,
            ssh_dir,
            vault_path,
            has_config_root,
            secrets_gen,
            runtime,
        ) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let Some(pass) = st.passphrase.clone() else {
                st.set_error_notice(
                    SyncNotice::VaultLockedForSync,
                    "Vault is locked. Unlock the sync vault with your passphrase first.",
                );
                return vec![HostAction::NotifyPluginUi];
            };
            let Some(snap_provider) = st.snapshot_provider.clone() else {
                st.set_raw_error("settings snapshot service unavailable");
                return vec![HostAction::NotifyPluginUi];
            };
            let (_, sec) = st.collect_persistable_secrets();
            st.config.sanitize();
            let cfg = st.config.clone();
            let has_root = !st.config_root.as_os_str().is_empty();
            st.status = SyncStatus::Busy(SyncOp::Pulling);
            st.status_notice = None;
            (
                cfg,
                sec,
                pass,
                snap_provider,
                st.sync_contributors.clone(),
                st.runbooks_provider.clone(),
                st.history_service.clone(),
                Arc::clone(&st.credential_store),
                st.effective_ssh_dir(),
                st.credentials_vault_path(),
                has_root,
                st.secrets_gen,
                st.runtime.clone(),
            )
        };

        let Some(rt) = runtime else {
            let mut st = self.inner.write();
            st.set_raw_error("async runtime unavailable");
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        rt.spawn(async move {
            let provider = match build_provider(&cfg, &secrets) {
                Ok(p) => p,
                Err(err) => {
                    coord.inner.write().set_sync_error(&err);
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }
            };

            let outcome = execute_pull_full(
                provider.as_ref(),
                &cfg,
                &pass,
                snap_provider.as_ref(),
                contributors.as_deref(),
                runbooks_provider.as_deref(),
                history_service.as_deref(),
                Some(cred_store.as_ref()),
                ssh_dir.as_deref(),
                true,
            )
            .await;

            match outcome {
                PullOutcome::Empty => {
                    if cfg.remember_encrypted_credentials && has_config_root && !secrets.is_empty()
                    {
                        let pass_c = pass.clone();
                        let sec_c = secrets.clone();
                        let vp = vault_path.clone();
                        let saved = tokio::task::spawn_blocking(move || {
                            save_encrypted_credentials(&vp, &sec_c, &pass_c).is_ok()
                        })
                        .await
                        .unwrap_or(false);
                        if saved {
                            let mut st = coord.inner.write();
                            st.has_disk_credentials_vault = true;
                            st.saved_secret_hints = SavedSecretHints::from_secrets(&secrets);
                            st.sealed_session_secrets = None;
                            if st.secrets_gen == secrets_gen {
                                st.persisted_secrets_gen = secrets_gen;
                            }
                        }
                    }
                    coord.inner.write().set_ready_notice(
                        SyncNotice::NoRemoteVaultYet,
                        "No remote encrypted vault found yet — push from this device first",
                    );
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                }
                PullOutcome::Pulled {
                    merged_config,
                    reload_custom_themes,
                    envelope_hash,
                    revision,
                    updated_at,
                    etag,
                    remote_device,
                    contributor_actions,
                    pre_pull_snapshot,
                    pulled_snapshot,
                    scope_statuses,
                } => {
                    let saved_creds = if cfg.remember_encrypted_credentials
                        && has_config_root
                        && !secrets.is_empty()
                    {
                        let pass_c = pass.clone();
                        let sec_c = secrets.clone();
                        let vp = vault_path.clone();
                        tokio::task::spawn_blocking(move || {
                            save_encrypted_credentials(&vp, &sec_c, &pass_c).is_ok()
                        })
                        .await
                        .unwrap_or(false)
                    } else {
                        false
                    };

                    if let Some(pre) = pre_pull_snapshot {
                        coord
                            .record_history_entry_async(
                                PERSONAL_VAULT_ID.to_string(),
                                PERSONAL_NAMESPACE.to_string(),
                                *pre,
                                pass.clone(),
                                RecordSnapshotParams {
                                    revision: cfg.last_synced_revision,
                                    device_id: cfg.device_id.clone(),
                                    author_label: cfg.device_name.clone(),
                                    reason: SnapshotReason::PrePull,
                                    scopes: cfg.scopes.as_labels(),
                                    cipher: cfg.vault_cipher,
                                    kdf_params: cfg.vault_kdf_profile.params(),
                                },
                            )
                            .await;
                    }

                    let updated_toml = {
                        let mut st = coord.inner.write();
                        if saved_creds {
                            st.has_disk_credentials_vault = true;
                            st.saved_secret_hints = SavedSecretHints::from_secrets(&secrets);
                            st.sealed_session_secrets = None;
                            if st.secrets_gen == secrets_gen {
                                st.persisted_secrets_gen = secrets_gen;
                            }
                        }
                        st.config.last_synced_hash = Some(envelope_hash);
                        st.config.last_synced_revision = revision;
                        st.config.last_synced_at = Some(updated_at.clone());
                        st.config.last_remote_etag = etag;
                        st.last_synced_base = pulled_snapshot.map(|s| *s);
                        st.personal_scope_statuses = scope_statuses;
                        st.active_conflict = None;
                        let msg = format!(
                            "Pulled & applied encrypted vault from {remote_device} (rev {revision})"
                        );
                        st.set_synced_notice(
                            updated_at,
                            revision,
                            SyncNotice::Pulled {
                                remote_device,
                                revision,
                            },
                            msg,
                        );
                        st.config.to_toml()
                    };

                    let mut actions = vec![
                        PendingSyncAction::ApplySyncedConfig {
                            config: merged_config,
                            reload_custom_themes,
                        },
                        PendingSyncAction::SavePluginConfig(updated_toml),
                    ];
                    actions.extend(contributor_actions);
                    actions.push(PendingSyncAction::NotifyPluginUi);
                    coord.push_async_actions(actions);
                }
                PullOutcome::ScopeError {
                    message,
                    scope_statuses,
                } => {
                    coord.inner.write().personal_scope_statuses = scope_statuses;
                    coord.fail_sync(message);
                }
                PullOutcome::Error(err) => {
                    coord.fail_sync(err);
                }
            }
        });

        vec![HostAction::NotifyPluginUi]
    }

    /// Applies the user's per-field conflict resolution (`ConflictSession`), creating a Pre-Merge
    /// safety snapshot first, live-applying merged config/credentials/keys/contributors, and
    /// closing the conflict modal.
    pub fn apply_conflict_resolution(self: &Arc<Self>) -> Vec<HostAction> {
        let (session, cfg, pass, snap_provider, contributors, cred_store, ssh_dir, runtime) = {
            let mut st = self.inner.write();
            let Some(session) = st.active_conflict.clone() else {
                return vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
            };
            let Some(pass) = st.passphrase.clone() else {
                st.set_error_notice(
                    SyncNotice::VaultLockedForAction,
                    "Unlock vault before applying conflict merge",
                );
                return vec![HostAction::NotifyPluginUi];
            };
            st.status = SyncStatus::Busy(SyncOp::Merging);
            st.status_notice = None;
            (
                session,
                st.config.clone(),
                pass,
                st.snapshot_provider.clone(),
                st.sync_contributors.clone(),
                Arc::clone(&st.credential_store),
                st.effective_ssh_dir(),
                st.runtime.clone(),
            )
        };

        let coord = Arc::clone(self);
        let apply_fut = async move {
            let merged = match session.build_merged_snapshot() {
                Ok(m) => m,
                Err(err) => {
                    coord.fail_sync(err);
                    return;
                }
            };

            // 1. Capture Pre-Merge safety snapshot of local state first.
            coord
                .record_history_entry_async(
                    session.meta.vault_id.clone(),
                    if session.meta.vault_id == PERSONAL_VAULT_ID {
                        PERSONAL_NAMESPACE.to_string()
                    } else {
                        format!("team/{}", session.meta.vault_id)
                    },
                    session.local_snapshot.clone(),
                    pass.clone(),
                    RecordSnapshotParams {
                        revision: cfg.last_synced_revision,
                        device_id: cfg.device_id.clone(),
                        author_label: cfg.device_name.clone(),
                        reason: SnapshotReason::PreMerge,
                        scopes: cfg.scopes.as_labels(),
                        cipher: cfg.vault_cipher,
                        kdf_params: cfg.vault_kdf_profile.params(),
                    },
                )
                .await;

            // 2. Apply merged credentials, keys, themes, contributors, and config.
            let local_baseline = snap_provider
                .as_ref()
                .map_or_default(|p| p.current_config_table().1);
            let config_root = snap_provider.as_ref().map_or_else(
                || coord.inner.read().config_root.clone(),
                |p| p.config_root(),
            );

            if !merged.custom_themes.is_empty()
                && let Err(err) = write_custom_themes(&config_root, &merged.custom_themes)
            {
                coord.fail_sync(err);
                return;
            }
            if !merged.credentials.is_empty()
                && let Err(err) =
                    import_ssh_credentials_in_memory(cred_store.as_ref(), &merged.credentials, true)
                        .await
            {
                coord.fail_sync(err);
                return;
            }
            if !merged.ssh_keys.is_empty()
                && let Some(ref dir) = ssh_dir
                && let Err(err) = import_ssh_key_pairs(dir, &merged.ssh_keys, true)
            {
                coord.fail_sync(err);
                return;
            }
            let mut contributor_actions = Vec::new();
            if let Some(ref reg) = contributors
                && !merged.contributors.is_empty()
            {
                match import_contributor_scopes(reg.as_ref(), &merged.contributors, &cfg) {
                    Ok(acts) => contributor_actions = acts,
                    Err(err) => {
                        coord.fail_sync(err);
                        return;
                    }
                }
            }
            let merged_toml = match merged.to_merged_toml_table(&local_baseline) {
                Ok(t) => t,
                Err(err) => {
                    coord.fail_sync(err);
                    return;
                }
            };

            let updated_plugin_cfg = {
                let mut st = coord.inner.write();
                st.config.last_synced_hash = Some(session.meta.remote_hash.clone());
                st.config.last_synced_revision = session.meta.remote_revision;
                st.last_synced_base = Some(merged.clone());
                if let Some(ref mut active) = st.active_conflict {
                    active.wipe_secrets();
                }
                st.active_conflict = None;
                st.set_ready_notice(
                    SyncNotice::ConflictMergeApplied,
                    "Merged conflict resolution applied locally — click Push Now to publish",
                );
                st.config.to_toml()
            };

            let mut actions = vec![
                PendingSyncAction::ApplySyncedConfig {
                    config: merged_toml,
                    reload_custom_themes: !merged.custom_themes.is_empty(),
                },
                PendingSyncAction::SavePluginConfig(updated_plugin_cfg),
            ];
            for ca in contributor_actions {
                if let Some(pa) = PendingSyncAction::from_contributor_action(ca) {
                    actions.push(pa);
                }
            }
            actions.push(PendingSyncAction::CloseOverlay);
            actions.push(PendingSyncAction::NotifyPluginUi);
            coord.push_async_actions(actions);
        };

        if let Some(rt) = runtime {
            rt.spawn(apply_fut);
        }
        vec![HostAction::NotifyPluginUi]
    }

    /// Schedules a debounced automatic push when `auto_sync == true`, the vault is unlocked,
    /// scopes are enabled, and the active provider is configured.
    ///
    /// Coalesces rapid edits by aborting any prior pending sleep handle so a burst of edits
    /// triggers a single sync after the debounce window, with **zero** idle wakeups when disabled
    /// or unconfigured.
    pub fn schedule_auto_sync(self: &Arc<Self>) {
        let delay = {
            let st = self.inner.read();
            Duration::from_secs(
                st.config
                    .auto_sync_debounce_secs
                    .clamp(MIN_AUTO_SYNC_DEBOUNCE_SECS, MAX_AUTO_SYNC_DEBOUNCE_SECS),
            )
        };
        self.schedule_auto_sync_with_delay(delay);
    }

    pub(crate) fn schedule_auto_sync_with_delay(self: &Arc<Self>, delay: Duration) {
        let runtime = {
            let st = self.inner.read();
            if !st.active
                || !st.config.auto_sync
                || !st.is_unlocked()
                || st.is_busy()
                || !st.config.scopes.any_selected()
                || !st.is_provider_configured()
            {
                return;
            }
            if matches!(st.status, SyncStatus::Conflict { .. }) {
                return;
            }
            st.runtime.clone()
        };
        let Some(rt) = runtime else {
            return;
        };

        let seq = self
            .auto_sync_seq
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let seq_ref = Arc::clone(&self.auto_sync_seq);
        let coord = Arc::clone(self);
        let handle = rt.spawn(async move {
            tokio::time::sleep(delay).await;
            if seq_ref.load(Ordering::Acquire) != seq {
                return;
            }
            {
                let st = coord.inner.read();
                if !st.active || !st.config.auto_sync || !st.is_unlocked() {
                    return;
                }
            }
            let actions = coord.push_now(false);
            if !actions.is_empty() {
                coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
        });
        let mut slot = self.auto_sync_handle.lock();
        if let Some(prev) = slot.replace(handle) {
            prev.abort();
        }
    }

    pub(super) fn fail_sync(&self, err: String) {
        self.inner.write().set_raw_error(err);
        self.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
    }
}
