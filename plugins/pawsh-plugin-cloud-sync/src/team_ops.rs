//! Modular async coordinator operations for Team Vault Ed25519 manifest management,
//! key rotation/revocation, and off-UI-thread tamper-evident audit trail persistence.
//!
//! Kept outside `state.rs` so `state.rs` remains focused and avoids bloat.

use crate::config::{TeamMemberRole, TeamVaultConfig, TeamVaultRole};
use crate::providers::build_team_provider;
use crate::state::{CloudSyncCoordinator, PendingSyncAction, SyncOp, SyncStatus};
use crate::team::{
    TeamPullOutcome, TeamPullRequest, TeamPullVerifyContext, TeamPushOutcome, TeamPushRequest,
    TeamPushSigningContext, execute_team_pull, execute_team_push, export_team_payload,
};
use crate::team_audit::{
    MAX_TEAM_AUDIT_ENTRIES, NewAuditEvent, TeamAuditAction, TeamAuditStore, team_audit_file_path,
};
use crate::team_crypto::{
    TeamCryptoError, TrustedManifestState, bootstrap_team_owner_manifest,
    delete_signing_key_from_keychain, revoke_member_keys, rotate_own_signing_key,
    team_manifest_cache_path,
};
use crate::vault::export_ssh_credentials_in_memory;
use pawsh_plugin_api::HostAction;
use std::path::Path;
use std::sync::Arc;

/// Derives a safe local member ID from team config or device ID when not explicitly set.
#[must_use]
pub fn effective_local_member_id(team: &TeamVaultConfig, device_id: &str) -> String {
    if !team.local_member_id.trim().is_empty() {
        return team.local_member_id.trim().to_string();
    }
    let clean: String = device_id
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(48)
        .collect();
    if clean.is_empty() {
        "local-owner".to_string()
    } else {
        format!("member-{clean}")
    }
}

/// Lazily loads a team vault's cached `TrustedManifestState` and `TeamAuditStore` off the UI thread.
pub fn ensure_team_security_loaded_async(coord: &Arc<CloudSyncCoordinator>, vault_id: String) {
    let (config_root, pinned_root, runtime) = {
        let mut st = coord.inner.write();
        if st.team_security_loading.contains(&vault_id)
            || st.team_security_loaded.contains(&vault_id)
        {
            return;
        }
        let pinned = st
            .config
            .find_team_vault(&vault_id)
            .and_then(|t| t.pinned_root_owner_pubkey_b64.clone());
        let root = st.config_root.clone();
        let Some(rt) = st.runtime.clone() else {
            // Headless synchronous fallback when no Tokio runtime is mounted.
            if !root.as_os_str().is_empty() {
                if !st.team_manifests.contains_key(&vault_id) {
                    match TrustedManifestState::load_checked(
                        &team_manifest_cache_path(&root, &vault_id),
                        &vault_id,
                        pinned.as_deref(),
                    ) {
                        Ok(Some(m)) => {
                            st.team_manifests.insert(vault_id.clone(), m);
                        }
                        Ok(None) => {}
                        Err(err) => {
                            st.set_raw_error(err.to_string());
                        }
                    }
                }
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    st.team_audit_stores.entry(vault_id.clone())
                {
                    match TeamAuditStore::load_checked(
                        &team_audit_file_path(&root, entry.key()),
                        entry.key(),
                        MAX_TEAM_AUDIT_ENTRIES,
                    ) {
                        Ok(a) => {
                            entry.insert(a);
                        }
                        Err(err) => {
                            st.set_raw_error(err.to_string());
                        }
                    }
                }
            }
            st.team_security_loaded.insert(vault_id);
            return;
        };
        st.team_security_loading.insert(vault_id.clone());
        (root, pinned, rt)
    };

    let coord_c = Arc::clone(coord);
    runtime.spawn_blocking(move || {
        let manifest_res = if config_root.as_os_str().is_empty() {
            Ok(None)
        } else {
            TrustedManifestState::load_checked(
                &team_manifest_cache_path(&config_root, &vault_id),
                &vault_id,
                pinned_root.as_deref(),
            )
        };
        let audit_res = if config_root.as_os_str().is_empty() {
            Ok(TeamAuditStore::new(&vault_id, MAX_TEAM_AUDIT_ENTRIES))
        } else {
            TeamAuditStore::load_checked(
                &team_audit_file_path(&config_root, &vault_id),
                &vault_id,
                MAX_TEAM_AUDIT_ENTRIES,
            )
        };

        let should_notify = {
            let mut st = coord_c.inner.write();
            st.team_security_loading.remove(&vault_id);
            st.team_security_loaded.insert(vault_id.clone());
            let mut changed = false;
            match manifest_res {
                Ok(Some(m)) => {
                    st.team_manifests.insert(vault_id.clone(), m);
                    changed = true;
                }
                Ok(None) => {}
                Err(err) => {
                    tracing::error!(%vault_id, %err, "failed to verify cached team manifest");
                    st.team_statuses.insert(vault_id.clone(), err.to_string());
                    st.set_raw_error(err.to_string());
                    changed = true;
                }
            }
            match audit_res {
                Ok(a) => {
                    if !a.entries.is_empty() || !st.team_audit_stores.contains_key(&vault_id) {
                        st.team_audit_stores.insert(vault_id, a);
                        changed = true;
                    }
                }
                Err(err) => {
                    tracing::error!(%vault_id, %err, "failed to load team audit trail");
                    st.team_statuses.insert(vault_id, err.to_string());
                    st.set_raw_error(err.to_string());
                    changed = true;
                }
            }
            changed
        };
        if should_notify {
            coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
        }
    });
}

/// Bootstraps an Owner Ed25519 signing key in the OS keychain + epoch 1 signed manifest for
/// `vault_id` if one does not already exist.
pub fn bootstrap_team_identity_async(
    coord: &Arc<CloudSyncCoordinator>,
    vault_id: String,
) -> Vec<HostAction> {
    let (member_id, display_name, cred_store, config_root, runtime) = {
        let mut st = coord.inner.write();
        if st.is_busy() {
            return Vec::new();
        }
        let Some(team) = st.config.find_team_vault(&vault_id).cloned() else {
            st.set_raw_error(format!("Team vault '{vault_id}' not found"));
            return vec![HostAction::NotifyPluginUi];
        };
        let mid = effective_local_member_id(&team, &st.config.device_id);
        let dname = if team.local_display_name.trim().is_empty() {
            st.config.device_name.clone()
        } else {
            team.local_display_name
        };
        let Some(rt) = st.runtime.clone() else {
            st.set_raw_error("async runtime unavailable");
            return vec![HostAction::NotifyPluginUi];
        };
        st.status = SyncStatus::Busy(SyncOp::TeamSyncing);
        (
            mid,
            dname,
            Arc::clone(&st.credential_store),
            st.config_root.clone(),
            rt,
        )
    };

    let coord_c = Arc::clone(coord);
    runtime.spawn(async move {
        match bootstrap_team_owner_manifest(
            cred_store.as_ref(),
            &vault_id,
            &member_id,
            &display_name,
        )
        .await
        {
            Ok((gen_key, trusted)) => {
                let mut audit =
                    match load_or_new_audit_async(&coord_c, &config_root, &vault_id).await {
                        Ok(a) => a,
                        Err(err) => {
                            let mut st = coord_c.inner.write();
                            st.team_statuses.insert(vault_id, err.clone());
                            st.set_raw_error(err);
                            drop(st);
                            coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                            return;
                        }
                    };
                audit
                    .append_signed_entry(
                        cred_store.as_ref(),
                        NewAuditEvent {
                            action: TeamAuditAction::ManifestUpdate,
                            actor_member_id: member_id.clone(),
                            actor_key_id: gen_key.key_id.clone(),
                            target_member_id: Some(member_id.clone()),
                            target_key_id: Some(gen_key.key_id.clone()),
                            revision: None,
                            manifest_epoch: Some(1),
                            detail: format!("epoch 1 · {}", gen_key.key_id),
                        },
                        Some((&member_id, &gen_key.key_id)),
                    )
                    .await;

                if let Err(err) = persist_manifest_and_audit_blocking(
                    &config_root,
                    &vault_id,
                    Some(&trusted),
                    Some(&audit),
                )
                .await
                {
                    let mut st = coord_c.inner.write();
                    st.team_statuses.insert(vault_id, err.clone());
                    st.set_raw_error(err);
                    drop(st);
                    coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }

                let updated_toml = {
                    let mut st = coord_c.inner.write();
                    if let Some(tv) = st.config.find_team_vault_mut(&vault_id) {
                        tv.local_member_id = member_id;
                        tv.local_display_name = display_name;
                        tv.local_signing_key_id = Some(gen_key.key_id.clone());
                        tv.pinned_root_owner_pubkey_b64 = Some(gen_key.public_key_b64);
                        tv.trusted_manifest_epoch = 1;
                        tv.trusted_manifest_hash = Some(trusted.current.canonical_hash());
                        tv.verified_role = Some(TeamMemberRole::Owner);
                        tv.role = TeamVaultRole::ReadWrite;
                    }
                    st.team_manifests.insert(vault_id.clone(), trusted);
                    st.team_audit_stores.insert(vault_id.clone(), audit);
                    st.team_security_loaded.insert(vault_id.clone());
                    let msg = format!("Ed25519 · {}", gen_key.key_id);
                    st.team_statuses.insert(vault_id, msg.clone());
                    st.status = SyncStatus::Ready(msg);
                    st.config.to_toml()
                };
                coord_c.push_async_actions(vec![
                    PendingSyncAction::SavePluginConfig(updated_toml),
                    PendingSyncAction::NotifyPluginUi,
                ]);
            }
            Err(err) => {
                coord_c
                    .inner
                    .write()
                    .team_statuses
                    .insert(vault_id, err.to_string());
                coord_c.inner.write().set_raw_error(err.to_string());
                coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
        }
    });

    vec![HostAction::NotifyPluginUi]
}

/// Rotates the local member's Ed25519 signing key in the OS keychain and signs manifest epoch E+1.
pub fn rotate_team_signing_key_async(
    coord: &Arc<CloudSyncCoordinator>,
    vault_id: String,
    revoke_old_immediately: bool,
) -> Vec<HostAction> {
    let (member_id, old_key_id, trusted, cred_store, config_root, runtime) = {
        let mut st = coord.inner.write();
        if st.is_busy() {
            return Vec::new();
        }
        let Some(team) = st.config.find_team_vault(&vault_id).cloned() else {
            st.set_raw_error(format!("Team vault '{vault_id}' not found"));
            return vec![HostAction::NotifyPluginUi];
        };
        let Some(old_key_id) = team.local_signing_key_id.clone() else {
            st.set_raw_error("Initialize an Ed25519 signing key first before rotating");
            return vec![HostAction::NotifyPluginUi];
        };
        let Some(trusted) = st.team_manifests.get(&vault_id).cloned() else {
            st.set_raw_error("Team member manifest not loaded yet");
            return vec![HostAction::NotifyPluginUi];
        };
        let Some(rt) = st.runtime.clone() else {
            st.set_raw_error("async runtime unavailable");
            return vec![HostAction::NotifyPluginUi];
        };
        let mid = effective_local_member_id(&team, &st.config.device_id);
        st.status = SyncStatus::Busy(SyncOp::TeamSyncing);
        (
            mid,
            old_key_id,
            trusted,
            Arc::clone(&st.credential_store),
            st.config_root.clone(),
            rt,
        )
    };

    let coord_c = Arc::clone(coord);
    runtime.spawn(async move {
        match rotate_own_signing_key(
            cred_store.as_ref(),
            &trusted,
            &member_id,
            &old_key_id,
            revoke_old_immediately,
        )
        .await
        {
            Ok(outcome) => {
                let mut next_trusted = trusted;
                if let Err(err) =
                    next_trusted.advance_with_verified(&[], outcome.updated_manifest.clone())
                {
                    coord_c.inner.write().set_raw_error(err.to_string());
                    coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }

                let epoch = next_trusted.current.body.manifest_epoch;
                let mut audit = match load_or_new_audit_async(&coord_c, &config_root, &vault_id)
                    .await
                {
                    Ok(a) => a,
                    Err(err) => {
                        let mut st = coord_c.inner.write();
                        st.team_statuses.insert(vault_id, err.clone());
                        st.set_raw_error(err);
                        drop(st);
                        coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                        return;
                    }
                };
                audit
                    .append_signed_entry(
                        cred_store.as_ref(),
                        NewAuditEvent {
                            action: TeamAuditAction::KeyRotated,
                            actor_member_id: member_id.clone(),
                            actor_key_id: outcome.new_key.key_id.clone(),
                            target_member_id: Some(member_id.clone()),
                            target_key_id: Some(outcome.new_key.key_id.clone()),
                            revision: None,
                            manifest_epoch: Some(epoch),
                            detail: format!("{} -> {} (epoch #{epoch})", outcome.old_key_id, outcome.new_key.key_id),
                        },
                        Some((&member_id, &outcome.new_key.key_id)),
                    )
                    .await;

                if let Err(err) = persist_manifest_and_audit_blocking(
                    &config_root,
                    &vault_id,
                    Some(&next_trusted),
                    Some(&audit),
                )
                .await
                {
                    let mut st = coord_c.inner.write();
                    st.team_statuses.insert(vault_id, err.clone());
                    st.set_raw_error(err);
                    drop(st);
                    coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }

                // Crash-safe ordering: delete old key from OS keychain ONLY AFTER persisting manifest!
                if outcome.old_key_revoked
                    && let Err(err) = delete_signing_key_from_keychain(
                        cred_store.as_ref(),
                        &vault_id,
                        &member_id,
                        &outcome.old_key_id,
                    )
                    .await
                {
                    tracing::warn!(%vault_id, old_key_id = %outcome.old_key_id, %err, "failed to purge revoked old signing key from OS keychain");
                }

                let updated_toml = {
                    let mut st = coord_c.inner.write();
                    if let Some(tv) = st.config.find_team_vault_mut(&vault_id) {
                        tv.local_signing_key_id = Some(outcome.new_key.key_id.clone());
                        tv.trusted_manifest_epoch = epoch;
                        tv.trusted_manifest_hash = Some(next_trusted.current.canonical_hash());
                    }
                    st.team_manifests.insert(vault_id.clone(), next_trusted);
                    st.team_audit_stores.insert(vault_id.clone(), audit);
                    st.team_security_loaded.insert(vault_id.clone());
                    let msg = format!("{} · #{epoch}", outcome.new_key.key_id);
                    st.team_statuses.insert(vault_id, msg.clone());
                    st.status = SyncStatus::Ready(msg);
                    st.config.to_toml()
                };
                coord_c.push_async_actions(vec![
                    PendingSyncAction::SavePluginConfig(updated_toml),
                    PendingSyncAction::NotifyPluginUi,
                ]);
            }
            Err(err) => {
                coord_c
                    .inner
                    .write()
                    .team_statuses
                    .insert(vault_id, err.to_string());
                coord_c.inner.write().set_raw_error(err.to_string());
                coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
        }
    });

    vec![HostAction::NotifyPluginUi]
}

/// Revokes a member's key (or all keys), bumps `manifest_epoch` & `encryption_key_epoch`, flags
/// `encryption_key_rotation_required = true`, and records a signed `KeyRevoked` audit entry.
pub fn revoke_team_member_key_async(
    coord: &Arc<CloudSyncCoordinator>,
    vault_id: String,
    target_member_id: String,
    target_key_id: Option<String>,
    reason: String,
) -> Vec<HostAction> {
    let (signer_member_id, signer_key_id, trusted, cred_store, config_root, runtime) = {
        let mut st = coord.inner.write();
        if st.is_busy() {
            return Vec::new();
        }
        let Some(team) = st.config.find_team_vault(&vault_id).cloned() else {
            st.set_raw_error(format!("Team vault '{vault_id}' not found"));
            return vec![HostAction::NotifyPluginUi];
        };
        let Some(signer_key_id) = team.local_signing_key_id.clone() else {
            st.set_raw_error("Local Ed25519 signing key is required to revoke keys");
            return vec![HostAction::NotifyPluginUi];
        };
        let Some(trusted) = st.team_manifests.get(&vault_id).cloned() else {
            st.set_raw_error("Team member manifest not loaded yet");
            return vec![HostAction::NotifyPluginUi];
        };
        let Some(rt) = st.runtime.clone() else {
            st.set_raw_error("async runtime unavailable");
            return vec![HostAction::NotifyPluginUi];
        };
        let mid = effective_local_member_id(&team, &st.config.device_id);
        st.status = SyncStatus::Busy(SyncOp::TeamSyncing);
        (
            mid,
            signer_key_id,
            trusted,
            Arc::clone(&st.credential_store),
            st.config_root.clone(),
            rt,
        )
    };

    let coord_c = Arc::clone(coord);
    runtime.spawn(async move {
        match revoke_member_keys(
            cred_store.as_ref(),
            &trusted,
            &signer_member_id,
            &signer_key_id,
            &target_member_id,
            target_key_id.as_deref(),
            &reason,
        )
        .await
        {
            Ok(outcome) => {
                let mut next_trusted = trusted;
                if let Err(err) =
                    next_trusted.advance_with_verified(&[], outcome.updated_manifest.clone())
                {
                    coord_c.inner.write().set_raw_error(err.to_string());
                    coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }
                let epoch = next_trusted.current.body.manifest_epoch;
                let mut audit =
                    match load_or_new_audit_async(&coord_c, &config_root, &vault_id).await {
                        Ok(a) => a,
                        Err(err) => {
                            let mut st = coord_c.inner.write();
                            st.team_statuses.insert(vault_id, err.clone());
                            st.set_raw_error(err);
                            drop(st);
                            coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                            return;
                        }
                    };
                audit
                    .append_signed_entry(
                        cred_store.as_ref(),
                        NewAuditEvent {
                            action: TeamAuditAction::KeyRevoked,
                            actor_member_id: signer_member_id.clone(),
                            actor_key_id: signer_key_id.clone(),
                            target_member_id: Some(target_member_id.clone()),
                            target_key_id: outcome.revoked_key_ids.first().cloned(),
                            revision: None,
                            manifest_epoch: Some(epoch),
                            detail: format!(
                                "{target_member_id} · #{} (key_epoch={})",
                                outcome.revoked_key_ids.len(),
                                outcome.new_encryption_key_epoch
                            ),
                        },
                        Some((&signer_member_id, &signer_key_id)),
                    )
                    .await;

                if let Err(err) = persist_manifest_and_audit_blocking(
                    &config_root,
                    &vault_id,
                    Some(&next_trusted),
                    Some(&audit),
                )
                .await
                {
                    let mut st = coord_c.inner.write();
                    st.team_statuses.insert(vault_id, err.clone());
                    st.set_raw_error(err);
                    drop(st);
                    coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }

                let updated_toml = {
                    let mut st = coord_c.inner.write();
                    if let Some(tv) = st.config.find_team_vault_mut(&vault_id) {
                        tv.trusted_manifest_epoch = epoch;
                        tv.trusted_manifest_hash = Some(next_trusted.current.canonical_hash());
                        tv.encryption_key_rotation_required = true;
                    }
                    st.team_manifests.insert(vault_id.clone(), next_trusted);
                    st.team_audit_stores.insert(vault_id.clone(), audit);
                    st.team_security_loaded.insert(vault_id.clone());
                    let msg = format!("{target_member_id} · #{epoch}");
                    st.team_statuses.insert(vault_id, msg.clone());
                    st.status = SyncStatus::Ready(msg);
                    st.config.to_toml()
                };
                coord_c.push_async_actions(vec![
                    PendingSyncAction::SavePluginConfig(updated_toml),
                    PendingSyncAction::NotifyPluginUi,
                ]);
            }
            Err(err) => {
                coord_c
                    .inner
                    .write()
                    .team_statuses
                    .insert(vault_id, err.to_string());
                coord_c.inner.write().set_raw_error(err.to_string());
                coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
        }
    });

    vec![HostAction::NotifyPluginUi]
}

/// Executes a cryptographically verified Team Vault pull and updates trusted manifest + audit trail.
pub fn run_signed_team_pull(
    coord: &Arc<CloudSyncCoordinator>,
    vault_id: String,
) -> Vec<HostAction> {
    let (
        cfg,
        secrets,
        team,
        team_pass,
        snap_provider,
        contributors,
        cred_store,
        existing_trusted,
        config_root,
        runtime,
    ) = {
        let mut st = coord.inner.write();
        if st.is_busy() {
            return Vec::new();
        }
        let Some(team) = st.config.find_team_vault(&vault_id).cloned() else {
            st.set_raw_error(format!("Team vault '{vault_id}' not found"));
            return vec![HostAction::NotifyPluginUi];
        };
        let Some(team_pass) = st.team_passphrases.get(&vault_id).cloned() else {
            st.active_team_unlock_id = Some(vault_id);
            st.set_raw_error(format!(
                "Unlock team vault '{}' with its passphrase first",
                team.name
            ));
            return vec![HostAction::NotifyPluginUi];
        };
        let (_, sec) = st.collect_persistable_secrets();
        st.status = SyncStatus::Busy(SyncOp::TeamSyncing);
        st.status_notice = None;
        (
            st.config.clone(),
            sec,
            team,
            team_pass,
            st.snapshot_provider.clone(),
            st.sync_contributors.clone(),
            Arc::clone(&st.credential_store),
            st.team_manifests.get(&vault_id).cloned(),
            st.config_root.clone(),
            st.runtime.clone(),
        )
    };

    let Some(rt) = runtime else {
        return vec![HostAction::NotifyPluginUi];
    };

    let coord_c = Arc::clone(coord);
    rt.spawn(async move {
        let provider = match build_team_provider(&cfg, &secrets, &team) {
            Ok(p) => p,
            Err(err) => {
                coord_c.inner.write().set_raw_error(err.to_string());
                coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                return;
            }
        };
        let local_table = snap_provider
            .as_ref()
            .map_or_default(|p| p.current_config_table().1);

        // Propagate cached manifest load/verification errors explicitly — NEVER fall back to
        // `None` on a corrupted/tampered local manifest cache (which would bypass anti-rollback!).
        let trusted_state = match existing_trusted {
            Some(m) => Some(m),
            None if !config_root.as_os_str().is_empty() => {
                let p = team_manifest_cache_path(&config_root, &vault_id);
                let pin = team.pinned_root_owner_pubkey_b64.clone();
                let vid = vault_id.clone();
                match tokio::task::spawn_blocking(move || {
                    TrustedManifestState::load_checked(&p, &vid, pin.as_deref())
                })
                .await
                {
                    Ok(Ok(loaded)) => loaded,
                    Ok(Err(err)) => {
                        let msg = err.to_string();
                        let mut st = coord_c.inner.write();
                        st.team_statuses.insert(vault_id, msg.clone());
                        st.set_raw_error(msg);
                        drop(st);
                        coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                        return;
                    }
                    Err(join_err) => {
                        let msg = format!("manifest load worker failed: {join_err}");
                        let mut st = coord_c.inner.write();
                        st.team_statuses.insert(vault_id, msg.clone());
                        st.set_raw_error(msg);
                        drop(st);
                        coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                        return;
                    }
                }
            }
            None => None,
        };

        let res = execute_team_pull(
            provider.as_ref(),
            TeamPullRequest {
                team: &team,
                team_passphrase: &team_pass,
                local_config: &local_table,
                verify: TeamPullVerifyContext {
                    trusted_manifest: trusted_state.as_ref().map(|t| &t.current),
                    pinned_root_owner_pubkey_b64: team.pinned_root_owner_pubkey_b64.as_deref(),
                    acknowledged_encryption_key_epoch: team.acknowledged_encryption_key_epoch,
                },
                contributors: contributors.as_deref(),
                credential_store: Some(cred_store.as_ref()),
                enforce_production_kdf: true,
            },
        )
        .await;

        match res {
            Ok(TeamPullOutcome {
                vault_id: vid,
                empty: true,
                ..
            }) => {
                let mut st = coord_c.inner.write();
                let msg = format!("Team vault '{}' has no remote snapshot yet", team.name);
                st.team_statuses.insert(vid, msg.clone());
                st.status = SyncStatus::Ready(msg);
                drop(st);
                coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
            Ok(outcome) => {
                let mut next_trusted = trusted_state;
                let mut audit = match load_or_new_audit_async(&coord_c, &config_root, &vault_id)
                    .await
                {
                    Ok(a) => a,
                    Err(err) => {
                        let mut st = coord_c.inner.write();
                        st.team_statuses.insert(vault_id, err.clone());
                        st.set_raw_error(err);
                        drop(st);
                        coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                        return;
                    }
                };
                let mut verified_local_role = team.verified_role;
                let mut rotation_needed = team.encryption_key_rotation_required;
                let mut new_epoch = team.trusted_manifest_epoch;
                let mut new_hash = team.trusted_manifest_hash.clone();
                let mut pinned_root = team.pinned_root_owner_pubkey_b64.clone();

                if let Some(ref verified) = outcome.verified {
                    // Defense-in-depth anti-rollback check against persisted config epoch too!
                    if verified.manifest_epoch < team.trusted_manifest_epoch {
                        let err = TeamCryptoError::ManifestRollback {
                            vault_id: vault_id.clone(),
                            trusted_epoch: team.trusted_manifest_epoch,
                            incoming_epoch: verified.manifest_epoch,
                        };
                        let mut st = coord_c.inner.write();
                        st.team_statuses.insert(vault_id, err.to_string());
                        st.set_raw_error(err.to_string());
                        drop(st);
                        coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                        return;
                    }
                    let advance_res = match next_trusted.as_mut() {
                        Some(existing) => existing.advance_with_verified(
                            &outcome.manifest_chain,
                            verified.verified_manifest.clone(),
                        ),
                        None => TrustedManifestState::from_chain(
                            &outcome.manifest_chain,
                            verified.verified_manifest.clone(),
                            &vault_id,
                            pinned_root.as_deref(),
                        )
                        .map(|fresh| {
                            pinned_root.clone_from(&fresh.pinned_root_owner_pubkey_b64);
                            next_trusted = Some(fresh);
                        }),
                    };
                    if let Err(err) = advance_res {
                        let mut st = coord_c.inner.write();
                        st.team_statuses.insert(vault_id, err.to_string());
                        st.set_raw_error(err.to_string());
                        drop(st);
                        coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                        return;
                    }
                    new_epoch = verified.manifest_epoch;
                    new_hash = Some(verified.verified_manifest.canonical_hash());
                    rotation_needed |= verified.encryption_key_rotation_recommended;
                    let mid = effective_local_member_id(&team, &cfg.device_id);
                    if let Some(m) = verified.verified_manifest.body.find_member(&mid) {
                        verified_local_role = Some(m.role);
                    }
                    audit.append_entry(
                        NewAuditEvent {
                            action: TeamAuditAction::Push,
                            actor_member_id: verified.author_member_id.clone(),
                            actor_key_id: verified.author_key_id.clone(),
                            target_member_id: None,
                            target_key_id: None,
                            revision: Some(outcome.revision),
                            manifest_epoch: Some(verified.manifest_epoch),
                            detail: format!(
                                "rev {} · {} ({})",
                                outcome.revision,
                                verified.author_display_name,
                                verified.author_role.as_str()
                            ),
                        },
                        None,
                    );
                }

                if let Err(err) = persist_manifest_and_audit_blocking(
                    &config_root,
                    &vault_id,
                    next_trusted.as_ref(),
                    Some(&audit),
                )
                .await
                {
                    let mut st = coord_c.inner.write();
                    st.team_statuses.insert(vault_id, err.clone());
                    st.set_raw_error(err);
                    drop(st);
                    coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }

                let updated_cfg_toml = {
                    let mut st = coord_c.inner.write();
                    if let Some(tv) = st.config.find_team_vault_mut(&outcome.vault_id) {
                        tv.last_synced_hash.clone_from(&outcome.envelope_hash);
                        tv.last_synced_revision = outcome.revision;
                        tv.last_synced_at.clone_from(&outcome.updated_at);
                        tv.last_remote_etag.clone_from(&outcome.etag);
                        tv.synced_host_ids.clone_from(&outcome.synced_host_ids);
                        tv.synced_tunnel_ids.clone_from(&outcome.synced_tunnel_ids);
                        tv.synced_snippet_ids
                            .clone_from(&outcome.synced_snippet_ids);
                        tv.trusted_manifest_epoch = new_epoch;
                        tv.trusted_manifest_hash = new_hash;
                        tv.pinned_root_owner_pubkey_b64 = pinned_root;
                        tv.verified_role = verified_local_role;
                        if let Some(vr) = verified_local_role
                            && !vr.can_push()
                        {
                            tv.role = TeamVaultRole::ReadOnly;
                        }
                        tv.encryption_key_rotation_required = rotation_needed;
                    }
                    if let Some(tm) = next_trusted {
                        st.team_manifests.insert(outcome.vault_id.clone(), tm);
                    }
                    st.team_audit_stores.insert(outcome.vault_id.clone(), audit);
                    st.team_synced_items
                        .insert(outcome.vault_id.clone(), outcome.synced_items.clone());
                    let msg = format!(
                        "Pulled verified team vault '{}' (rev {}, epoch {new_epoch}, {} items)",
                        team.name,
                        outcome.revision,
                        outcome.synced_items.len()
                    );
                    st.team_statuses
                        .insert(outcome.vault_id.clone(), msg.clone());
                    st.status = SyncStatus::Synced {
                        at: outcome.updated_at.unwrap_or_default(),
                        revision: outcome.revision,
                        message: msg,
                    };
                    st.config.to_toml()
                };

                let mut actions = Vec::new();
                if let Some(merged_cfg) = outcome.merged_config {
                    actions.push(PendingSyncAction::ApplySyncedConfig {
                        config: merged_cfg,
                        reload_custom_themes: false,
                    });
                }
                actions.push(PendingSyncAction::SavePluginConfig(updated_cfg_toml));
                actions.extend(outcome.contributor_actions);
                actions.push(PendingSyncAction::NotifyPluginUi);
                coord_c.push_async_actions(actions);
            }
            Err(err) => {
                // Record RejectedVerification event in tamper-evident audit trail (if audit store loads intact).
                if let Ok(mut audit) =
                    load_or_new_audit_async(&coord_c, &config_root, &vault_id).await
                {
                    let mid = effective_local_member_id(&team, &cfg.device_id);
                    let kid = team
                        .local_signing_key_id
                        .clone()
                        .unwrap_or_else(|| "verifier".to_string());
                    let sign_pair = team
                        .local_signing_key_id
                        .as_deref()
                        .map(|k| (mid.as_str(), k));
                    audit
                        .append_signed_entry(
                            cred_store.as_ref(),
                            NewAuditEvent {
                                action: TeamAuditAction::RejectedVerification,
                                actor_member_id: mid.clone(),
                                actor_key_id: kid,
                                target_member_id: None,
                                target_key_id: None,
                                revision: None,
                                manifest_epoch: Some(team.trusted_manifest_epoch),
                                detail: err.to_string(),
                            },
                            sign_pair,
                        )
                        .await;
                    if let Err(persist_err) =
                        persist_manifest_and_audit_blocking(&config_root, &vault_id, None, Some(&audit))
                            .await
                    {
                        tracing::error!(%vault_id, error = %persist_err, "failed to persist RejectedVerification audit entry");
                    }
                    coord_c
                        .inner
                        .write()
                        .team_audit_stores
                        .insert(vault_id.clone(), audit);
                }
                {
                    let mut st = coord_c.inner.write();
                    st.team_statuses.insert(vault_id, err.to_string());
                    st.set_raw_error(err.to_string());
                }
                coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
        }
    });

    vec![HostAction::NotifyPluginUi]
}

/// Executes an Ed25519-signed Team Vault push (auto-bootstrapping Owner keypair on first push if
/// no manifest exists yet and the vault is configured as ReadWrite).
pub fn run_signed_team_push(
    coord: &Arc<CloudSyncCoordinator>,
    vault_id: String,
    force: bool,
) -> Vec<HostAction> {
    let (
        cfg,
        secrets,
        team,
        team_pass,
        snap_provider,
        contributors,
        cred_store,
        existing_trusted,
        config_root,
        runtime,
    ) = {
        let mut st = coord.inner.write();
        if st.is_busy() {
            return Vec::new();
        }
        let Some(team) = st.config.find_team_vault(&vault_id).cloned() else {
            st.set_raw_error(format!("Team vault '{vault_id}' not found"));
            return vec![HostAction::NotifyPluginUi];
        };
        if team.role == TeamVaultRole::ReadOnly
            || team.verified_role == Some(TeamMemberRole::Viewer)
        {
            let err_msg = format!(
                "Team vault '{}' is Read-Only / Viewer; remote pushes are blocked by cryptographic role policy",
                team.name
            );
            st.team_statuses.insert(vault_id, err_msg.clone());
            st.set_raw_error(err_msg);
            return vec![HostAction::NotifyPluginUi];
        }
        let Some(team_pass) = st.team_passphrases.get(&vault_id).cloned() else {
            st.active_team_unlock_id = Some(vault_id);
            st.set_raw_error(format!(
                "Unlock team vault '{}' with its passphrase first",
                team.name
            ));
            return vec![HostAction::NotifyPluginUi];
        };
        let (_, sec) = st.collect_persistable_secrets();
        st.status = SyncStatus::Busy(SyncOp::TeamSyncing);
        st.status_notice = None;
        (
            st.config.clone(),
            sec,
            team,
            team_pass,
            st.snapshot_provider.clone(),
            st.sync_contributors.clone(),
            Arc::clone(&st.credential_store),
            st.team_manifests.get(&vault_id).cloned(),
            st.config_root.clone(),
            st.runtime.clone(),
        )
    };

    let Some(rt) = runtime else {
        return vec![HostAction::NotifyPluginUi];
    };

    let coord_c = Arc::clone(coord);
    rt.spawn(async move {
        let provider = match build_team_provider(&cfg, &secrets, &team) {
            Ok(p) => p,
            Err(err) => {
                coord_c.inner.write().set_raw_error(err.to_string());
                coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                return;
            }
        };
        let local_table = snap_provider
            .as_ref()
            .map_or_default(|p| p.current_config_table().1);

        let member_id = effective_local_member_id(&team, &cfg.device_id);
        let display_name = if team.local_display_name.trim().is_empty() {
            cfg.device_name.clone()
        } else {
            team.local_display_name.clone()
        };

        // Hydrate cached manifest from disk before considering auto-bootstrap so we NEVER fork
        // or clobber an existing team vault whose manifest hasn't been hydrated into RAM yet!
        let (disk_trusted, manifest_file_exists) = match existing_trusted {
            Some(tm) => (Some(tm), true),
            None if !config_root.as_os_str().is_empty() => {
                let p = team_manifest_cache_path(&config_root, &vault_id);
                let pin = team.pinned_root_owner_pubkey_b64.clone();
                let vid = vault_id.clone();
                match tokio::task::spawn_blocking(move || {
                    let exists = p.exists();
                    TrustedManifestState::load_checked(&p, &vid, pin.as_deref())
                        .map(|loaded| (loaded, exists))
                })
                .await
                {
                    Ok(Ok(pair)) => pair,
                    Ok(Err(err)) => {
                        let msg = err.to_string();
                        let mut st = coord_c.inner.write();
                        st.team_statuses.insert(vault_id, msg.clone());
                        st.set_raw_error(msg);
                        drop(st);
                        coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                        return;
                    }
                    Err(join_err) => {
                        let msg = format!("manifest load worker failed: {join_err}");
                        let mut st = coord_c.inner.write();
                        st.team_statuses.insert(vault_id, msg.clone());
                        st.set_raw_error(msg);
                        drop(st);
                        coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                        return;
                    }
                }
            }
            None => (None, false),
        };

        // Resolve or bootstrap Ed25519 signing identity + manifest strictly in OS keychain.
        let (trusted, signing_key_id, newly_bootstrapped_pin) =
            match (disk_trusted, team.local_signing_key_id.clone()) {
                (Some(tm), Some(kid)) => (tm, kid, None),
                (Some(_), None) => {
                    let msg = format!(
                        "Team vault '{vault_id}' already has a verified manifest; configure or import a signing key instead of auto-bootstrapping."
                    );
                    let mut st = coord_c.inner.write();
                    st.team_statuses.insert(vault_id, msg.clone());
                    st.set_raw_error(msg);
                    drop(st);
                    coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }
                (None, _)
                    if team.trusted_manifest_epoch > 0
                        || team.pinned_root_owner_pubkey_b64.is_some()
                        || manifest_file_exists =>
                {
                    let msg = format!(
                        "Refusing to auto-bootstrap epoch 1 for team vault '{vault_id}' (trusted epoch {} / pinned root exists); pull or recover the manifest first.",
                        team.trusted_manifest_epoch
                    );
                    let mut st = coord_c.inner.write();
                    st.team_statuses.insert(vault_id, msg.clone());
                    st.set_raw_error(msg);
                    drop(st);
                    coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }
                (None, _) => match bootstrap_team_owner_manifest(
                    cred_store.as_ref(),
                    &vault_id,
                    &member_id,
                    &display_name,
                )
                .await
                {
                    Ok((gen_key, tm)) => (tm, gen_key.key_id, Some(gen_key.public_key_b64)),
                    Err(err) => {
                        coord_c
                            .inner
                            .write()
                            .team_statuses
                            .insert(vault_id, err.to_string());
                        coord_c.inner.write().set_raw_error(err.to_string());
                        coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                        return;
                    }
                },
            };

        let shared_creds = if team.categories.shared_credentials {
            match export_ssh_credentials_in_memory(cred_store.as_ref(), &local_table, &[], false)
                .await
            {
                Ok(creds) => creds,
                Err(err) => {
                    coord_c
                        .inner
                        .write()
                        .team_statuses
                        .insert(vault_id, err.clone());
                    coord_c.inner.write().set_raw_error(err);
                    coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }
            }
        } else {
            Vec::new()
        };

        let payload = match export_team_payload(
            &team,
            &local_table,
            contributors.as_deref(),
            shared_creds,
            cfg.device_name.clone(),
        ) {
            Ok(p) => p,
            Err(err) => {
                coord_c.inner.write().set_raw_error(err.to_string());
                coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                return;
            }
        };

        let res = execute_team_push(
            provider.as_ref(),
            TeamPushRequest {
                cfg: &cfg,
                team: &team,
                team_passphrase: &team_pass,
                payload: &payload,
                signing: TeamPushSigningContext {
                    credential_store: cred_store.as_ref(),
                    trusted_manifest: &trusted,
                    author_member_id: &member_id,
                    author_key_id: &signing_key_id,
                },
                force,
                kdf_params: team.kdf_profile.params(),
            },
        )
        .await;

        match res {
            Ok(TeamPushOutcome::Pushed {
                vault_id: vid,
                envelope_hash,
                revision,
                updated_at,
                etag,
                author_member_id,
                author_key_id,
                manifest_epoch,
                ..
            }) => {
                let mut audit = match load_or_new_audit_async(&coord_c, &config_root, &vid).await {
                    Ok(a) => a,
                    Err(err) => {
                        let mut st = coord_c.inner.write();
                        st.team_statuses.insert(vid, err.clone());
                        st.set_raw_error(err);
                        drop(st);
                        coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                        return;
                    }
                };
                audit
                    .append_signed_entry(
                        cred_store.as_ref(),
                        NewAuditEvent {
                            action: TeamAuditAction::Push,
                            actor_member_id: author_member_id.clone(),
                            actor_key_id: author_key_id.clone(),
                            target_member_id: None,
                            target_key_id: None,
                            revision: Some(revision),
                            manifest_epoch: Some(manifest_epoch),
                            detail: format!("rev {revision} · #{manifest_epoch}"),
                        },
                        Some((&author_member_id, &author_key_id)),
                    )
                    .await;
                if let Err(err) = persist_manifest_and_audit_blocking(
                    &config_root,
                    &vid,
                    Some(&trusted),
                    Some(&audit),
                )
                .await
                {
                    let mut st = coord_c.inner.write();
                    st.team_statuses.insert(vid, err.clone());
                    st.set_raw_error(err);
                    drop(st);
                    coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                    return;
                }

                let updated_toml = {
                    let mut st = coord_c.inner.write();
                    if let Some(tv) = st.config.find_team_vault_mut(&vid) {
                        tv.last_synced_hash = Some(envelope_hash);
                        tv.last_synced_revision = revision;
                        tv.last_synced_at = Some(updated_at.clone());
                        tv.last_remote_etag = etag;
                        tv.local_member_id = member_id;
                        tv.local_display_name = display_name;
                        tv.local_signing_key_id = Some(signing_key_id);
                        tv.trusted_manifest_epoch = manifest_epoch;
                        tv.trusted_manifest_hash = Some(trusted.current.canonical_hash());
                        if let Some(pin) = newly_bootstrapped_pin {
                            tv.pinned_root_owner_pubkey_b64 = Some(pin);
                            tv.verified_role = Some(TeamMemberRole::Owner);
                        }
                    }
                    st.team_manifests.insert(vid.clone(), trusted);
                    st.team_audit_stores.insert(vid.clone(), audit);
                    let msg = format!(
                        "Signed & pushed team vault '{}' (rev {revision}, epoch {manifest_epoch})",
                        team.name
                    );
                    st.team_statuses.insert(vid, msg.clone());
                    st.status = SyncStatus::Synced {
                        at: updated_at,
                        revision,
                        message: msg,
                    };
                    st.config.to_toml()
                };
                coord_c.push_async_actions(vec![
                    PendingSyncAction::SavePluginConfig(updated_toml),
                    PendingSyncAction::NotifyPluginUi,
                ]);
            }
            Ok(TeamPushOutcome::Conflict {
                vault_id: vid,
                remote_device,
                remote_updated_at,
                remote_revision,
                remote_hash,
                ..
            }) => {
                let mut st = coord_c.inner.write();
                st.team_statuses.insert(
                    vid,
                    format!("Conflict with {remote_device} (rev {remote_revision})"),
                );
                st.status = SyncStatus::Conflict {
                    remote_device,
                    remote_updated_at,
                    remote_revision,
                    remote_hash,
                };
                drop(st);
                coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
            Err(err) => {
                let mut st = coord_c.inner.write();
                st.team_statuses.insert(vault_id, err.to_string());
                st.set_raw_error(err.to_string());
                drop(st);
                coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
        }
    });

    vec![HostAction::NotifyPluginUi]
}

async fn load_or_new_audit_async(
    coord: &CloudSyncCoordinator,
    config_root: &Path,
    vault_id: &str,
) -> Result<TeamAuditStore, String> {
    let cached = coord.inner.read().team_audit_stores.get(vault_id).cloned();
    if let Some(existing) = cached {
        return Ok(existing);
    }
    if config_root.as_os_str().is_empty() {
        return Ok(TeamAuditStore::new(vault_id, MAX_TEAM_AUDIT_ENTRIES));
    }
    let path = team_audit_file_path(config_root, vault_id);
    let vid = vault_id.to_string();
    // Load off the async worker and NEVER overwrite a corrupted/tampered audit trail!
    tokio::task::spawn_blocking(move || {
        TeamAuditStore::load_checked(&path, &vid, MAX_TEAM_AUDIT_ENTRIES).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("audit load worker failed: {e}"))?
}

async fn persist_manifest_and_audit_blocking(
    config_root: &Path,
    vault_id: &str,
    manifest: Option<&TrustedManifestState>,
    audit: Option<&TeamAuditStore>,
) -> Result<(), String> {
    if config_root.as_os_str().is_empty() {
        return Ok(());
    }
    let m_clone = manifest.cloned();
    let a_clone = audit.cloned();
    let m_path = team_manifest_cache_path(config_root, vault_id);
    let a_path = team_audit_file_path(config_root, vault_id);
    tokio::task::spawn_blocking(move || {
        if let Some(m) = m_clone {
            m.save_to_disk(&m_path)
                .map_err(|e| format!("failed to save team manifest cache: {e}"))?;
        }
        if let Some(a) = a_clone {
            a.save_to_disk(&a_path)
                .map_err(|e| format!("failed to save team audit trail: {e}"))?;
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("team persistence worker failed: {e}"))?
}
