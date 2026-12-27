//! Personal vault unlock/lock/deactivate and encrypted credential persistence.

use super::CloudSyncCoordinator;
use super::spawn_remove_file_if_present;
use super::types::CloudSyncInputFocus;
use super::types::PendingSyncAction;
use super::types::SavedSecretHints;
use super::types::SyncNotice;
use super::types::SyncOp;
use super::types::SyncStatus;
use crate::PLUGIN_ID;
use crate::config::ProviderSecrets;
use crate::crypto::CryptoError;
use crate::crypto::PERSONAL_NAMESPACE;
use crate::crypto::PERSONAL_VAULT_ID;
use crate::crypto::load_encrypted_credentials;
use crate::crypto::open_encrypted_credentials_bytes;
use crate::crypto::save_encrypted_credentials;
use crate::crypto::seal_encrypted_credentials_bytes;
use crate::crypto::validate_passphrase;
use pawsh_core::PluginId;
use pawsh_plugin_api::HostAction;
use std::path::PathBuf;
use std::sync::Arc;
use zeroize::Zeroizing;

impl CloudSyncCoordinator {
    /// Unlocks the personal vault and restores saved encrypted provider & team credentials from
    /// either `credentials.enc` (disk) or the in-memory sealed session blob (`sealed_session_secrets`).
    pub fn unlock_vault(self: &Arc<Self>) -> Vec<HostAction> {
        let (pass, vault_path, has_disk_vault, sealed_session, remember, has_config_root, runtime) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let pass = Zeroizing::new(st.inputs.passphrase.text().to_string());
            if let Err(err) = validate_passphrase(&pass) {
                st.set_error_notice(SyncNotice::WeakPassphrase, err.to_string());
                return vec![HostAction::NotifyPluginUi];
            }
            let vault_path = st.credentials_vault_path();
            let has_disk_vault = st.has_encrypted_vault_on_disk();
            let sealed_session = st.sealed_session_secrets.clone();
            let remember = st.config.remember_encrypted_credentials;
            let has_config_root = !st.config_root.as_os_str().is_empty();

            if has_disk_vault || sealed_session.is_some() {
                st.status = SyncStatus::Busy(SyncOp::Unlocking);
                st.status_notice = None;
                (
                    pass,
                    vault_path,
                    has_disk_vault,
                    sealed_session,
                    remember,
                    has_config_root,
                    st.runtime.clone(),
                )
            } else {
                let (cfg_changed, sec) = st.collect_persistable_secrets();
                let mut actions = Vec::new();
                if cfg_changed {
                    actions.push(HostAction::SavePluginConfig {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        config: st.config.to_toml(),
                    });
                }
                st.passphrase = Some(pass);
                st.vault_epoch = st.vault_epoch.wrapping_add(1);
                st.inputs.passphrase.zeroize_and_clear();
                if st.inputs.focused == Some(CloudSyncInputFocus::Passphrase) {
                    st.inputs.focused = None;
                }
                st.set_ready_notice(
                    SyncNotice::VaultUnlockedInMemory,
                    "Vault unlocked in memory",
                );
                let should_persist = remember && has_config_root && !sec.is_empty();
                drop(st);
                if should_persist {
                    self.persist_credentials_quietly();
                }
                self.ensure_history_store_async(
                    PERSONAL_VAULT_ID.to_string(),
                    PERSONAL_NAMESPACE.to_string(),
                );
                actions.push(HostAction::NotifyPluginUi);
                return actions;
            }
        };

        let coord = Arc::clone(self);
        let run = move || {
            let from_disk = has_disk_vault;
            let res = if has_disk_vault {
                load_encrypted_credentials(&vault_path, &pass)
            } else if let Some(ref raw) = sealed_session {
                open_encrypted_credentials_bytes(raw, &pass)
            } else {
                Ok(ProviderSecrets::default())
            };

            let (loaded_secrets, typed_overrides) = match res {
                Ok(loaded) => {
                    let st = coord.inner.read();
                    let typed_pat = st.inputs.github_pat.text().trim().to_string();
                    let typed_dav = st.inputs.webdav_password.text().to_string();
                    let typed_s3 = st.inputs.s3_secret_key.text().trim().to_string();
                    (loaded, (typed_pat, typed_dav, typed_s3))
                }
                Err(err) => {
                    let mut st = coord.inner.write();
                    match err {
                        CryptoError::DecryptionFailed => {
                            st.set_error_notice(SyncNotice::WrongPassphrase, err.to_string());
                        }
                        other => {
                            st.set_raw_error(other.to_string());
                        }
                    }
                    drop(st);
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }
            };

            let (typed_pat, typed_dav, typed_s3) = typed_overrides;
            let mut merged = loaded_secrets.clone();
            if !typed_pat.is_empty() {
                merged.github_pat = typed_pat;
            }
            if !typed_dav.is_empty() {
                merged.webdav_password = typed_dav;
            }
            if !typed_s3.is_empty() {
                merged.s3_secret_access_key = typed_s3;
            }
            let typed_overrode = merged != loaded_secrets;

            // If user typed updated credentials before unlocking (or restored from an in-memory
            // seal while disk persistence is enabled), persist the merged credentials right away.
            let persisted_to_disk = if remember
                && has_config_root
                && !merged.is_empty()
                && (typed_overrode || !from_disk)
            {
                save_encrypted_credentials(&vault_path, &merged, &pass).is_ok()
            } else {
                from_disk
            };

            let mut st = coord.inner.write();
            for (tid, tpass) in &merged.team_passphrases {
                if !tpass.is_empty() {
                    st.team_passphrases
                        .entry(tid.clone())
                        .or_insert_with(|| Zeroizing::new(tpass.clone()));
                }
            }
            st.inputs.sync_from_secrets(&merged);
            st.secrets = merged.clone();
            st.saved_secret_hints = SavedSecretHints::from_secrets(&merged);
            st.sealed_session_secrets = None;
            st.secrets_gen = st.secrets_gen.saturating_add(1);
            if persisted_to_disk {
                st.persisted_secrets_gen = st.secrets_gen;
            }
            st.passphrase = Some(pass);
            st.vault_epoch = st.vault_epoch.wrapping_add(1);
            st.inputs.passphrase.zeroize_and_clear();
            if st.inputs.focused == Some(CloudSyncInputFocus::Passphrase) {
                st.inputs.focused = None;
            }
            st.ensure_history_store(PERSONAL_VAULT_ID, PERSONAL_NAMESPACE);
            if from_disk {
                st.set_ready_notice(
                    SyncNotice::VaultUnlockedRestoredDisk,
                    "Unlocked vault & restored saved encrypted credentials",
                );
            } else {
                st.set_ready_notice(
                    SyncNotice::VaultUnlockedRestoredSession,
                    "Unlocked vault & restored session credentials",
                );
            }
            drop(st);
            coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
        };

        if let Some(rt) = runtime {
            rt.spawn_blocking(run);
        } else {
            run();
        }
        vec![HostAction::NotifyPluginUi]
    }

    /// Safely locks the personal vault while preserving configured provider & team credentials:
    /// - When `remember_encrypted_credentials` is enabled (and `config_root` is available), any
    ///   unsaved secrets are encrypted atomically into `credentials.enc` before RAM is wiped.
    /// - When `remember_encrypted_credentials` is disabled (memory-only mode), secrets are sealed
    ///   under the sync passphrase into an in-memory authenticated ciphertext blob (never touching
    ///   disk) before plaintext RAM is wiped, so unlocking within the same session restores them
    ///   without forcing re-entry.
    pub fn lock_vault(self: &Arc<Self>) -> Vec<HostAction> {
        enum LockPlan {
            Immediate,
            PersistDisk {
                pass: Zeroizing<String>,
                secrets: ProviderSecrets,
                vault_path: PathBuf,
            },
            SealSession {
                pass: Zeroizing<String>,
                secrets: ProviderSecrets,
            },
        }
        self.cancel_auto_sync();

        let (plan, actions, runtime) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let Some(pass) = st.passphrase.clone() else {
                st.lock();
                return vec![HostAction::NotifyPluginUi];
            };

            let (cfg_changed, secrets) = st.collect_persistable_secrets();
            let mut actions = Vec::new();
            if cfg_changed {
                actions.push(HostAction::SavePluginConfig {
                    plugin_id: PluginId::from(PLUGIN_ID),
                    config: st.config.to_toml(),
                });
            }

            let remember = st.config.remember_encrypted_credentials;
            let has_config_root = !st.config_root.as_os_str().is_empty();
            let vault_path = st.credentials_vault_path();
            let has_disk_vault = st.has_encrypted_vault_on_disk();
            let dirty = st.secrets_gen != st.persisted_secrets_gen;

            let plan = if secrets.is_empty() {
                if dirty && remember && has_disk_vault {
                    spawn_remove_file_if_present(st.runtime.clone(), vault_path);
                    st.has_disk_credentials_vault = false;
                }
                if dirty || !has_disk_vault {
                    st.sealed_session_secrets = None;
                    st.saved_secret_hints = SavedSecretHints::default();
                }
                st.lock();
                LockPlan::Immediate
            } else if remember && has_config_root {
                if !dirty && has_disk_vault {
                    st.saved_secret_hints = SavedSecretHints::from_secrets(&secrets);
                    st.sealed_session_secrets = None;
                    st.lock();
                    LockPlan::Immediate
                } else {
                    st.status = SyncStatus::Busy(SyncOp::Locking);
                    st.status_notice = None;
                    LockPlan::PersistDisk {
                        pass,
                        secrets,
                        vault_path,
                    }
                }
            } else {
                st.status = SyncStatus::Busy(SyncOp::Locking);
                st.status_notice = None;
                LockPlan::SealSession { pass, secrets }
            };

            (plan, actions, st.runtime.clone())
        };

        let coord = Arc::clone(self);
        match plan {
            LockPlan::Immediate => {
                let mut out = actions;
                out.push(HostAction::NotifyPluginUi);
                out
            }
            LockPlan::PersistDisk {
                pass,
                secrets,
                vault_path,
            } => {
                let run = move || {
                    let hints = SavedSecretHints::from_secrets(&secrets);
                    let disk_res = save_encrypted_credentials(&vault_path, &secrets, &pass);
                    let fallback_seal = match disk_res {
                        Ok(()) => None,
                        Err(err) => {
                            tracing::warn!(
                                error = %err,
                                "failed to persist credentials.enc before lock; falling back to in-memory seal"
                            );
                            match seal_encrypted_credentials_bytes(&secrets, &pass) {
                                Ok(bytes) => Some(bytes),
                                Err(seal_err) => {
                                    tracing::error!(error = %seal_err, "failed to seal cloud-sync credentials in memory");
                                    None
                                }
                            }
                        }
                    };
                    let mut st = coord.inner.write();
                    st.has_disk_credentials_vault = fallback_seal.is_none();
                    st.saved_secret_hints = hints;
                    st.sealed_session_secrets = fallback_seal;
                    st.persisted_secrets_gen = st.secrets_gen;
                    st.lock();
                    drop(st);
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                };
                if let Some(rt) = runtime {
                    rt.spawn_blocking(run);
                } else {
                    run();
                }
                let mut out = actions;
                out.push(HostAction::NotifyPluginUi);
                out
            }
            LockPlan::SealSession { pass, secrets } => {
                let run = move || {
                    let hints = SavedSecretHints::from_secrets(&secrets);
                    let sealed = match seal_encrypted_credentials_bytes(&secrets, &pass) {
                        Ok(bytes) => Some(bytes),
                        Err(err) => {
                            tracing::error!(error = %err, "failed to seal cloud-sync credentials for session lock");
                            None
                        }
                    };
                    let mut st = coord.inner.write();
                    if let Some(bytes) = sealed {
                        st.sealed_session_secrets = Some(bytes);
                        st.saved_secret_hints = hints;
                    }
                    st.lock();
                    drop(st);
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                };
                if let Some(rt) = runtime {
                    rt.spawn_blocking(run);
                } else {
                    run();
                }
                let mut out = actions;
                out.push(HostAction::NotifyPluginUi);
                out
            }
        }
    }

    /// Persists any unsaved encrypted credentials when disk persistence is enabled, then wipes all
    /// plaintext and in-memory sealed session secrets on plugin deactivation / shutdown.
    pub fn deactivate_and_lock(&self) {
        self.cancel_auto_sync();
        let (pending_disk, runtime) = {
            let mut st = self.inner.write();
            let (_, secrets) = st.collect_persistable_secrets();
            let save = if st.config.remember_encrypted_credentials
                && !st.config_root.as_os_str().is_empty()
                && !secrets.is_empty()
                && st.has_unsaved_secrets()
            {
                st.passphrase
                    .clone()
                    .map(|pass| (st.credentials_vault_path(), secrets, pass))
            } else {
                None
            };
            let rt = st.runtime.clone();
            st.active = false;
            st.history_service = None;
            st.runbooks_provider = None;
            st.active_team_security_vault_id = None;
            st.team_editor = None;
            st.inspected_snapshot = None;
            st.pending_rollback_id = None;
            st.inputs.focused = None;
            st.team_security_loaded.clear();
            st.team_security_loading.clear();
            st.lock_and_wipe_session();
            (save, rt)
        };
        if let Some((path, secrets, pass)) = pending_disk {
            let run = move || {
                if let Err(err) = save_encrypted_credentials(&path, &secrets, &pass) {
                    tracing::error!(
                        path = %path.display(),
                        %err,
                        "failed to persist encrypted cloud-sync credentials during deactivation"
                    );
                }
            };
            if let Some(rt) = runtime {
                rt.spawn_blocking(run);
            } else {
                run();
            }
        }
    }

    /// Quietly persists current unlocked secrets to `credentials.enc` in the background without
    /// overwriting the visible status banner.
    pub fn persist_credentials_quietly(self: &Arc<Self>) {
        let task_data = {
            let mut st = self.inner.write();
            if !st.config.remember_encrypted_credentials || st.config_root.as_os_str().is_empty() {
                return;
            }
            let Some(pass) = st.passphrase.clone() else {
                return;
            };
            let (_, secrets) = st.collect_persistable_secrets();
            let vault_path = st.credentials_vault_path();
            if secrets.is_empty() {
                if st.has_encrypted_vault_on_disk() {
                    spawn_remove_file_if_present(st.runtime.clone(), vault_path);
                    st.has_disk_credentials_vault = false;
                }
                st.saved_secret_hints = SavedSecretHints::default();
                st.persisted_secrets_gen = st.secrets_gen;
                return;
            }
            if !st.has_unsaved_secrets() {
                return;
            }
            (
                pass,
                secrets,
                vault_path,
                st.secrets_gen,
                st.runtime.clone(),
            )
        };

        let (pass, secrets, vault_path, gen_at_start, runtime) = task_data;
        let coord = Arc::clone(self);
        let run = move || match save_encrypted_credentials(&vault_path, &secrets, &pass) {
            Ok(()) => {
                let mut st = coord.inner.write();
                st.has_disk_credentials_vault = true;
                st.saved_secret_hints = SavedSecretHints::from_secrets(&secrets);
                st.sealed_session_secrets = None;
                if st.secrets_gen == gen_at_start {
                    st.persisted_secrets_gen = gen_at_start;
                }
                drop(st);
                coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
            Err(err) => {
                tracing::warn!(
                    path = %vault_path.display(),
                    %err,
                    "failed to persist encrypted cloud-sync credentials in background"
                );
                coord.inner.write().set_raw_error(format!(
                    "Failed to save encrypted cloud-sync credentials: {err}"
                ));
                coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
        };

        if let Some(rt) = runtime {
            rt.spawn_blocking(run);
        } else {
            run();
        }
    }

    /// Encrypts current RAM [`ProviderSecrets`] (including unlocked team vault passphrases) to
    /// `credentials.enc` (if unlocked & enabled).
    pub fn save_encrypted_credentials_async(self: &Arc<Self>) -> Vec<HostAction> {
        let (pass_opt, secrets, vault_path, remember, has_config_root, gen_at_start, runtime) = {
            let mut st = self.inner.write();
            let (_, sec) = st.collect_persistable_secrets();
            let pass = st.passphrase.clone();
            let path = st.credentials_vault_path();
            let has_root = !st.config_root.as_os_str().is_empty();
            (
                pass,
                sec,
                path,
                st.config.remember_encrypted_credentials,
                has_root,
                st.secrets_gen,
                st.runtime.clone(),
            )
        };

        if !remember {
            if has_config_root {
                spawn_remove_file_if_present(runtime, vault_path);
            }
            let mut st = self.inner.write();
            st.has_disk_credentials_vault = false;
            st.set_ready_notice(
                SyncNotice::CredentialsMemoryOnly,
                "Credentials kept in memory for this session only",
            );
            return vec![HostAction::NotifyPluginUi];
        }

        let Some(pass) = pass_opt else {
            let mut st = self.inner.write();
            st.set_error_notice(
                SyncNotice::VaultLockedForSave,
                "Unlock the vault with your sync passphrase before saving encrypted credentials",
            );
            return vec![HostAction::NotifyPluginUi];
        };

        if !has_config_root {
            return vec![HostAction::NotifyPluginUi];
        }

        let coord = Arc::clone(self);
        let run = move || {
            let res = save_encrypted_credentials(&vault_path, &secrets, &pass);
            let mut st = coord.inner.write();
            match res {
                Ok(()) => {
                    st.has_disk_credentials_vault = true;
                    st.saved_secret_hints = SavedSecretHints::from_secrets(&secrets);
                    st.sealed_session_secrets = None;
                    if st.secrets_gen == gen_at_start {
                        st.persisted_secrets_gen = gen_at_start;
                    }
                    st.set_ready_notice(
                        SyncNotice::CredentialsSaved,
                        "Encrypted credentials saved locally",
                    );
                }
                Err(err) => {
                    st.set_raw_error(err.to_string());
                }
            }
            drop(st);
            coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
        };

        if let Some(rt) = runtime {
            rt.spawn_blocking(run);
        } else {
            run();
        }
        vec![HostAction::NotifyPluginUi]
    }
}
