//! Bounded encrypted snapshot revision history, inspection, and safe rollback.

use super::CloudSyncCoordinator;
use super::execution::capture_local_snapshot;
use super::types::PendingSyncAction;
use super::types::SnapshotInspectionView;
use super::types::SyncNotice;
use super::types::SyncOp;
use super::types::SyncStatus;
use crate::conflict::SyncDocumentSnapshot;
use crate::crypto::CryptoError;
use crate::crypto::PERSONAL_NAMESPACE;
use crate::crypto::PERSONAL_VAULT_ID;
use crate::history::RecordSnapshotParams;
use crate::history::RevisionHistoryStore;
use crate::history::SnapshotReason;
use crate::history::history_file_path_for;
use crate::payload::write_custom_themes;
use crate::vault::import_contributor_scopes;
use crate::vault::import_ssh_credentials_in_memory;
use crate::vault::import_ssh_key_pairs;
use pawsh_plugin_api::HostAction;
use std::sync::Arc;
use zeroize::Zeroizing;

impl CloudSyncCoordinator {
    /// Creates a manual encrypted checkpoint snapshot in bounded revision history.
    pub fn create_manual_snapshot(self: &Arc<Self>) -> Vec<HostAction> {
        let (
            vault_id,
            namespace,
            cfg,
            pass,
            snap_provider,
            contributors,
            cred_store,
            ssh_dir,
            runtime,
        ) = {
            let mut st = self.inner.write();
            let vault_id = st.active_history_vault_id.clone();
            let (namespace, pass) = if vault_id == PERSONAL_VAULT_ID {
                (PERSONAL_NAMESPACE.to_string(), st.passphrase.clone())
            } else {
                (
                    format!("team/{vault_id}"),
                    st.team_passphrases.get(&vault_id).cloned(),
                )
            };
            let Some(pass) = pass else {
                st.set_error_notice(
                    SyncNotice::VaultLockedForAction,
                    "Unlock the vault before creating a snapshot",
                );
                return vec![HostAction::NotifyPluginUi];
            };
            (
                vault_id,
                namespace,
                st.config.clone(),
                pass,
                st.snapshot_provider.clone(),
                st.sync_contributors.clone(),
                Arc::clone(&st.credential_store),
                st.effective_ssh_dir(),
                st.runtime.clone(),
            )
        };

        let Some(rt) = runtime else {
            return vec![HostAction::NotifyPluginUi];
        };
        let coord = Arc::clone(self);
        rt.spawn(async move {
            let local_table = snap_provider
                .as_ref()
                .map_or_default(|p| p.current_config_table().1);
            let config_root = snap_provider.as_ref().map_or_else(
                || coord.inner.read().config_root.clone(),
                |p| p.config_root(),
            );
            let snap = match capture_local_snapshot(
                &local_table,
                &config_root,
                &cfg,
                contributors.as_deref(),
                Some(cred_store.as_ref()),
                ssh_dir.as_deref(),
            )
            .await
            {
                Ok(s) => s,
                Err(err) => {
                    coord.fail_sync(err);
                    return;
                }
            };
            coord
                .record_history_entry_async(
                    vault_id,
                    namespace,
                    snap,
                    pass,
                    RecordSnapshotParams {
                        revision: cfg.last_synced_revision,
                        device_id: cfg.device_id.clone(),
                        author_label: cfg.device_name.clone(),
                        reason: SnapshotReason::ManualCheckpoint,
                        scopes: cfg.scopes.as_labels(),
                        cipher: cfg.vault_cipher,
                        kdf_params: cfg.vault_kdf_profile.params(),
                    },
                )
                .await;
            coord.inner.write().set_ready_notice(
                SyncNotice::CheckpointSaved,
                "Saved encrypted checkpoint snapshot",
            );
            coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
        });

        vec![HostAction::NotifyPluginUi]
    }

    /// Decrypts a snapshot entry for non-secret inspection inside the Revision History viewer.
    pub fn inspect_snapshot(self: &Arc<Self>, snapshot_id: String) -> Vec<HostAction> {
        let (store_clone, entry_opt, pass_opt, runtime) = {
            let mut st = self.inner.write();
            let vid = st.active_history_vault_id.clone();
            let ns = if vid == PERSONAL_VAULT_ID {
                PERSONAL_NAMESPACE.to_string()
            } else {
                format!("team/{vid}")
            };
            let pass = if vid == PERSONAL_VAULT_ID {
                st.passphrase.clone()
            } else {
                st.team_passphrases.get(&vid).cloned()
            };
            let store = st.ensure_history_store(&vid, &ns).clone();
            let entry = store
                .entries
                .iter()
                .find(|e| e.snapshot_id == snapshot_id)
                .cloned();
            (store, entry, pass, st.runtime.clone())
        };

        let (Some(entry), Some(pass)) = (entry_opt, pass_opt) else {
            self.inner.write().set_error_notice(
                SyncNotice::VaultLockedForAction,
                "Unlock the vault to inspect encrypted snapshots",
            );
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        let run = move || {
            let res = store_clone.inspect_snapshot(&snapshot_id, &pass, true);
            let mut st = coord.inner.write();
            match res {
                Ok(snap) => {
                    st.inspected_snapshot = Some(SnapshotInspectionView::from_decrypted(
                        entry.snapshot_id,
                        entry.revision,
                        entry.timestamp,
                        entry.author_label,
                        entry.content_hash,
                        &snap,
                    ));
                }
                Err(err) => {
                    st.status = SyncStatus::Error(err.to_string());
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

    /// Performs one-click safe rollback to `snapshot_id`, creating an automatic
    /// `PreRollbackBackup` safety snapshot of current state first!
    pub fn confirm_rollback(self: &Arc<Self>, snapshot_id: String) -> Vec<HostAction> {
        let (
            vault_id,
            namespace,
            cfg,
            pass,
            snap_provider,
            contributors,
            cred_store,
            ssh_dir,
            history_store,
            history_path,
            runtime,
        ) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let vault_id = st.active_history_vault_id.clone();
            let (namespace, pass) = if vault_id == PERSONAL_VAULT_ID {
                (PERSONAL_NAMESPACE.to_string(), st.passphrase.clone())
            } else {
                (
                    format!("team/{vault_id}"),
                    st.team_passphrases.get(&vault_id).cloned(),
                )
            };
            let Some(pass) = pass else {
                st.set_error_notice(
                    SyncNotice::VaultLockedForAction,
                    "Unlock the vault before rolling back",
                );
                return vec![HostAction::NotifyPluginUi];
            };
            let store = st.ensure_history_store(&vault_id, &namespace).clone();
            let hpath = (!st.config_root.as_os_str().is_empty())
                .then(|| history_file_path_for(&st.config_root, &vault_id));
            st.status = SyncStatus::Busy(SyncOp::RollingBack);
            st.status_notice = None;
            st.pending_rollback_id = None;
            (
                vault_id,
                namespace,
                st.config.clone(),
                pass,
                st.snapshot_provider.clone(),
                st.sync_contributors.clone(),
                Arc::clone(&st.credential_store),
                st.effective_ssh_dir(),
                store,
                hpath,
                st.runtime.clone(),
            )
        };

        let Some(rt) = runtime else {
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        rt.spawn(async move {
            let local_table = snap_provider
                .as_ref()
                .map_or_default(|p| p.current_config_table().1);
            let config_root = snap_provider.as_ref().map_or_else(
                || coord.inner.read().config_root.clone(),
                |p| p.config_root(),
            );

            let current_snap = match capture_local_snapshot(
                &local_table,
                &config_root,
                &cfg,
                contributors.as_deref(),
                Some(cred_store.as_ref()),
                ssh_dir.as_deref(),
            )
            .await
            {
                Ok(s) => s,
                Err(err) => {
                    coord.fail_sync(err);
                    return;
                }
            };

            let mut store_mut = history_store;
            let cfg_clone = cfg.clone();
            let pass_clone = pass.clone();
            let snap_id_clone = snapshot_id.clone();
            let hpath_clone = history_path.clone();

            let rb_res = tokio::task::spawn_blocking(move || {
                let res = store_mut.rollback_to_snapshot(
                    &snap_id_clone,
                    &current_snap,
                    &pass_clone,
                    cfg_clone.device_id.clone(),
                    cfg_clone.device_name.clone(),
                    cfg_clone.last_synced_revision,
                    cfg_clone.scopes.as_labels(),
                    cfg_clone.vault_cipher,
                    cfg_clone.vault_kdf_profile.params(),
                    true,
                )?;
                if let Some(ref p) = hpath_clone {
                    store_mut.save_to_disk(p)?;
                }
                Ok::<_, CryptoError>((store_mut, res))
            })
            .await;

            let (updated_store, rollback) = match rb_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(err)) => {
                    coord.fail_sync(err.to_string());
                    return;
                }
                Err(err) => {
                    coord.fail_sync(err.to_string());
                    return;
                }
            };

            let restored = rollback.restored_snapshot;
            if !restored.custom_themes.is_empty()
                && let Err(err) = write_custom_themes(&config_root, &restored.custom_themes)
            {
                coord.fail_sync(err);
                return;
            }
            if !restored.credentials.is_empty()
                && let Err(err) = import_ssh_credentials_in_memory(
                    cred_store.as_ref(),
                    &restored.credentials,
                    true,
                )
                .await
            {
                coord.fail_sync(err);
                return;
            }
            if !restored.ssh_keys.is_empty()
                && let Some(ref dir) = ssh_dir
                && let Err(err) = import_ssh_key_pairs(dir, &restored.ssh_keys, true)
            {
                coord.fail_sync(err);
                return;
            }
            let mut contributor_actions = Vec::new();
            if let Some(ref reg) = contributors
                && !restored.contributors.is_empty()
            {
                match import_contributor_scopes(reg.as_ref(), &restored.contributors, &cfg) {
                    Ok(acts) => contributor_actions = acts,
                    Err(err) => {
                        coord.fail_sync(err);
                        return;
                    }
                }
            }
            let restored_toml = match restored.to_merged_toml_table(&local_table) {
                Ok(t) => t,
                Err(err) => {
                    coord.fail_sync(err);
                    return;
                }
            };

            {
                let mut st = coord.inner.write();
                st.history_stores.insert(vault_id, updated_store);
                st.set_ready_notice(
                    SyncNotice::RolledBack {
                        revision: rollback.target_entry.revision,
                    },
                    format!(
                        "Rolled back to rev {} (safety backup saved automatically)",
                        rollback.target_entry.revision
                    ),
                );
                let _ = namespace;
            }

            let mut actions = vec![PendingSyncAction::ApplySyncedConfig {
                config: restored_toml,
                reload_custom_themes: !restored.custom_themes.is_empty(),
            }];
            for ca in contributor_actions {
                if let Some(pa) = PendingSyncAction::from_contributor_action(ca) {
                    actions.push(pa);
                }
            }
            actions.push(PendingSyncAction::NotifyPluginUi);
            coord.push_async_actions(actions);
        });

        vec![HostAction::NotifyPluginUi]
    }

    pub(super) async fn record_history_entry_async(
        &self,
        vault_id: String,
        namespace: String,
        snapshot: SyncDocumentSnapshot,
        passphrase: Zeroizing<String>,
        params: RecordSnapshotParams,
    ) {
        let (cached_store, disk_path, max_entries) = {
            let st = self.inner.read();
            let cached = st.history_stores.get(&vault_id).cloned();
            let path = (!st.config_root.as_os_str().is_empty())
                .then(|| history_file_path_for(&st.config_root, &vault_id));
            (cached, path, st.config.max_history_snapshots)
        };

        let vid_bg = vault_id.clone();
        let ns_bg = namespace.clone();
        let updated =
            tokio::task::spawn_blocking(move || -> Result<RevisionHistoryStore, CryptoError> {
                let mut store = match cached_store {
                    Some(s) => s,
                    None => match disk_path {
                        Some(ref p) => {
                            RevisionHistoryStore::load_checked(p, &vid_bg, &ns_bg, max_entries)?
                        }
                        None => RevisionHistoryStore::new(&vid_bg, &ns_bg, max_entries),
                    },
                };
                store.record_snapshot(&snapshot, &passphrase, params)?;
                if let Some(ref p) = disk_path {
                    store.save_to_disk(p)?;
                }
                Ok(store)
            })
            .await;

        match updated {
            Ok(Ok(store_ok)) => {
                let mut st = self.inner.write();
                st.history_loading.remove(&vault_id);
                st.history_stores.insert(vault_id, store_ok);
            }
            Ok(Err(err)) => {
                tracing::error!(%vault_id, %err, "failed to record encrypted revision history snapshot");
                let mut st = self.inner.write();
                st.history_loading.remove(&vault_id);
                st.set_raw_error(format!("Revision history error: {err}"));
                drop(st);
                self.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
            Err(err) => {
                tracing::error!(%vault_id, %err, "revision history background task failed");
                self.inner.write().history_loading.remove(&vault_id);
            }
        }
    }
}
