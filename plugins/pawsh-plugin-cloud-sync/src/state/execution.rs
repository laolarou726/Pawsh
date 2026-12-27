//! Low-level encrypted snapshot capture, remote envelope decryption, and push/pull execution.

use super::types::PendingSyncAction;
use crate::config::CloudSyncConfig;
use crate::conflict::ConflictMeta;
use crate::conflict::ConflictSession;
use crate::conflict::SyncDocumentSnapshot;
use crate::crypto::EncryptedEnvelope;
use crate::crypto::EnvelopeMetadata;
use crate::crypto::KdfParams;
use crate::crypto::PERSONAL_NAMESPACE;
use crate::crypto::PERSONAL_VAULT_ID;
use crate::crypto::decrypt_envelope;
use crate::crypto::encrypt_envelope;
use crate::payload::SyncPayload;
use crate::payload::export_payload;
use crate::payload::merge_payload_into_config;
use crate::payload::write_custom_themes;
use crate::personal_scopes::IncomingPersonalScopes;
use crate::personal_scopes::PersonalScopeStatusMap;
use crate::personal_scopes::apply_personal_scopes;
use crate::personal_scopes::export_personal_scopes;
use crate::providers::SyncProvider;
use crate::vault::EncryptedVaultBundle;
use crate::vault::VAULT_BUNDLE_FORMAT;
use crate::vault::VaultBundleInput;
use crate::vault::VaultBundleSealMeta;
use crate::vault::VaultContributorScopeData;
use crate::vault::VaultCredentialItem;
use crate::vault::VaultSshKeyPair;
use crate::vault::export_contributor_scopes;
use crate::vault::export_ssh_credentials_in_memory;
use crate::vault::export_ssh_key_pairs;
use crate::vault::import_contributor_scopes;
use crate::vault::import_ssh_credentials_in_memory;
use crate::vault::import_ssh_key_pairs;
use crate::vault::open_vault_bundle;
use crate::vault::seal_vault_bundle;
use jiff::Timestamp;
use pawsh_plugin_api::RunbooksSyncProvider;
use pawsh_plugin_api::SettingsSnapshotProvider;
use pawsh_plugin_api::SyncContributorRegistry;
use pawsh_ssh::credentials::CredentialStore;
use std::collections::BTreeMap;
use std::path::Path;
use zeroize::Zeroizing;

pub(crate) enum PushOutcome {
    Pushed {
        envelope_hash: String,
        revision: u64,
        updated_at: String,
        etag: Option<String>,
        created_gist_id: Option<String>,
        pushed_snapshot: Option<SyncDocumentSnapshot>,
        scope_statuses: PersonalScopeStatusMap,
    },
    Conflict {
        remote_device: String,
        remote_updated_at: String,
        remote_revision: u64,
        remote_hash: String,
        conflict_session: Option<Box<ConflictSession>>,
    },
    ScopeError {
        message: String,
        scope_statuses: PersonalScopeStatusMap,
    },
    Error(String),
}

pub(crate) enum PullOutcome {
    Empty,
    Pulled {
        merged_config: toml::Table,
        reload_custom_themes: bool,
        envelope_hash: String,
        revision: u64,
        updated_at: String,
        etag: Option<String>,
        remote_device: String,
        contributor_actions: Vec<PendingSyncAction>,
        pre_pull_snapshot: Option<Box<SyncDocumentSnapshot>>,
        pulled_snapshot: Option<Box<SyncDocumentSnapshot>>,
        scope_statuses: PersonalScopeStatusMap,
    },
    ScopeError {
        message: String,
        scope_statuses: PersonalScopeStatusMap,
    },
    Error(String),
}

pub(super) async fn capture_local_snapshot(
    local_table: &toml::Table,
    config_root: &Path,
    cfg: &CloudSyncConfig,
    contributors: Option<&SyncContributorRegistry>,
    cred_store: Option<&dyn CredentialStore>,
    ssh_dir: Option<&Path>,
) -> Result<SyncDocumentSnapshot, String> {
    let custom_themes = if cfg.scopes.appearance {
        export_payload(
            local_table,
            config_root,
            crate::config::SyncScopes {
                core_terminal: false,
                appearance: true,
                plugins: false,
                ..crate::config::SyncScopes::default()
            },
            Timestamp::now().to_string(),
        )?
        // `custom_themes` is genuinely optional when the user has no custom themes.
        .custom_themes
        .unwrap_or_default()
    } else {
        BTreeMap::new()
    };

    let credentials = if cfg.scopes.encrypted_vault
        && cfg.scopes.vault_ssh_credentials
        && let Some(store) = cred_store
    {
        export_ssh_credentials_in_memory(store, local_table, &[], false).await?
    } else {
        Vec::new()
    };

    let ssh_keys = if cfg.scopes.encrypted_vault
        && cfg.scopes.vault_ssh_keys
        && let Some(dir) = ssh_dir
    {
        export_ssh_key_pairs(dir, local_table)
    } else {
        Vec::new()
    };

    let contrib_map = if cfg.scopes.encrypted_vault
        && cfg.scopes.vault_plugin_scopes
        && let Some(reg) = contributors
    {
        export_contributor_scopes(reg, cfg)?
    } else {
        BTreeMap::new()
    };

    SyncDocumentSnapshot::from_toml_table(
        local_table,
        custom_themes,
        credentials,
        ssh_keys,
        contrib_map,
    )
}

pub(super) fn decrypt_remote_to_snapshot(
    raw_json: &[u8],
    passphrase: &str,
    local_table: &toml::Table,
    scopes: crate::config::SyncScopes,
    enforce_production_kdf: bool,
) -> Result<(String, String, u64, String, SyncDocumentSnapshot), String> {
    if let Ok(bundle) = serde_json::from_slice::<EncryptedVaultBundle>(raw_json)
        && bundle.format == VAULT_BUNDLE_FORMAT
    {
        let hash = bundle.bundle_hash();
        let dev = bundle.device_name.clone();
        let ts = bundle.updated_at.clone();
        let rev = bundle.revision;
        let mut dec = open_vault_bundle(
            &bundle,
            passphrase,
            Some(PERSONAL_VAULT_ID),
            Some(PERSONAL_NAMESPACE),
            enforce_production_kdf,
        )
        .map_err(|e| e.to_string())?;
        let merged_tbl = if let Some(ref settings) = dec.settings {
            merge_payload_into_config(local_table, settings, scopes)?.0
        } else {
            local_table.clone()
        };
        let custom_themes = dec
            .settings
            .as_ref()
            // Optional field when no custom themes exist in settings payload.
            .and_then(|s| s.custom_themes.clone())
            .unwrap_or_default();
        let snap = SyncDocumentSnapshot::from_toml_table(
            &merged_tbl,
            custom_themes,
            std::mem::take(&mut dec.credentials),
            std::mem::take(&mut dec.ssh_keys),
            std::mem::take(&mut dec.contributors),
        )?;
        return Ok((dev, ts, rev, hash, snap));
    }

    let env = serde_json::from_slice::<EncryptedEnvelope>(raw_json)
        .map_err(|e| format!("corrupted remote sync envelope: {e}"))?;
    let hash = env.envelope_hash();
    let dev = env.device_name.clone();
    let ts = env.updated_at.clone();
    let rev = env.revision;
    let plain = if enforce_production_kdf {
        decrypt_envelope(&env, passphrase).map_err(|e| e.to_string())?
    } else {
        crate::crypto::decrypt_envelope_inner(&env, passphrase, false).map_err(|e| e.to_string())?
    };
    let payload: SyncPayload = serde_json::from_slice(&plain)
        .map_err(|e| format!("corrupted decrypted sync payload: {e}"))?;
    let (merged_tbl, _) = merge_payload_into_config(local_table, &payload, scopes)?;
    let snap = SyncDocumentSnapshot::from_toml_table(
        &merged_tbl,
        // Optional field when no custom themes exist in legacy payload.
        payload.custom_themes.unwrap_or_default(),
        Vec::new(),
        Vec::new(),
        BTreeMap::new(),
    )?;
    Ok((dev, ts, rev, hash, snap))
}

/// Backward-compatible push helper used by tests.
#[cfg(test)]
pub(crate) async fn execute_push(
    provider: &dyn SyncProvider,
    cfg: &CloudSyncConfig,
    passphrase: &Zeroizing<String>,
    snap_provider: &dyn SettingsSnapshotProvider,
    force: bool,
    kdf_params: KdfParams,
) -> PushOutcome {
    execute_push_full(
        provider,
        cfg,
        passphrase,
        snap_provider,
        None,
        None,
        None,
        None,
        None,
        None,
        force,
        kdf_params,
        kdf_params == KdfParams::PRODUCTION,
    )
    .await
}

#[allow(
    clippy::too_many_arguments,
    reason = "push orchestration threads provider, config, passphrase, snapshot, optional vaults/contributors/runbooks/history, and KDF settings"
)]
pub(crate) async fn execute_push_full(
    provider: &dyn SyncProvider,
    cfg: &CloudSyncConfig,
    passphrase: &Zeroizing<String>,
    snap_provider: &dyn SettingsSnapshotProvider,
    contributors: Option<&SyncContributorRegistry>,
    runbooks_provider: Option<&dyn RunbooksSyncProvider>,
    history_service: Option<&pawsh_core::HistoryService>,
    cred_store: Option<&dyn CredentialStore>,
    ssh_dir: Option<&Path>,
    base_snapshot: Option<&SyncDocumentSnapshot>,
    force: bool,
    kdf_params: KdfParams,
    enforce_production_kdf: bool,
) -> PushOutcome {
    let (_, current_table) = snap_provider.current_config_table();
    let config_root = snap_provider.config_root();

    // 1. Fetch remote envelope metadata first for zero-knowledge conflict detection.
    let remote_existing = match provider.fetch_envelope().await {
        Ok(val) => val,
        Err(err) => return PushOutcome::Error(err.to_string()),
    };

    let mut base_revision = cfg.last_synced_revision;
    if let Some(remote) = remote_existing {
        let remote_meta = if let Ok(bundle) =
            serde_json::from_slice::<EncryptedVaultBundle>(&remote.envelope_json)
            && bundle.format == VAULT_BUNDLE_FORMAT
        {
            Ok((
                bundle.device_name.clone(),
                bundle.updated_at.clone(),
                bundle.revision,
                bundle.bundle_hash(),
            ))
        } else {
            serde_json::from_slice::<EncryptedEnvelope>(&remote.envelope_json)
                .map(|env| {
                    (
                        env.device_name.clone(),
                        env.updated_at.clone(),
                        env.revision,
                        env.envelope_hash(),
                    )
                })
                .map_err(|err| {
                    format!(
                        "remote sync payload is corrupted or unrecognized (use Force Push only to overwrite): {err}"
                    )
                })
        };

        let remote_meta = match remote_meta {
            Ok(meta) => Some(meta),
            Err(err) if !force => return PushOutcome::Error(err),
            Err(err) => {
                tracing::warn!(%err, "force-overwriting corrupted remote sync payload");
                None
            }
        };

        if let Some((remote_device, remote_updated_at, remote_revision, remote_hash)) = remote_meta
        {
            base_revision = base_revision.max(remote_revision);
            if !force && cfg.last_synced_hash.as_deref() != Some(remote_hash.as_str()) {
                // Attempt to build an interactive field-level ConflictSession in memory!
                let local_snap = match capture_local_snapshot(
                    &current_table,
                    &config_root,
                    cfg,
                    contributors,
                    cred_store,
                    ssh_dir,
                )
                .await
                {
                    Ok(snap) => Some(snap),
                    Err(err) => {
                        tracing::warn!(%err, "failed to capture local snapshot for conflict diff");
                        None
                    }
                };
                let pass_c = passphrase.clone();
                let raw_remote = remote.envelope_json;
                let lt_clone = current_table.clone();
                let scopes = cfg.scopes;
                let remote_dec = match tokio::task::spawn_blocking(move || {
                    decrypt_remote_to_snapshot(
                        &raw_remote,
                        &pass_c,
                        &lt_clone,
                        scopes,
                        enforce_production_kdf,
                    )
                })
                .await
                {
                    Ok(Ok(dec)) => Some(dec),
                    Ok(Err(err)) => {
                        tracing::warn!(%err, "failed to decrypt remote snapshot for conflict diff");
                        None
                    }
                    Err(err) => {
                        tracing::warn!(%err, "conflict diff decryption task failed");
                        None
                    }
                };

                let conflict_session = match (local_snap, remote_dec) {
                    (Some(ls), Some((dev, ts, rev, hash, rs))) => {
                        Some(Box::new(ConflictSession::compute(
                            base_snapshot,
                            ls,
                            rs,
                            ConflictMeta {
                                vault_id: PERSONAL_VAULT_ID.to_string(),
                                vault_label: "Personal Vault".to_string(),
                                remote_device: dev,
                                remote_updated_at: ts,
                                remote_revision: rev,
                                remote_hash: hash,
                            },
                        )))
                    }
                    _ => None,
                };

                return PushOutcome::Conflict {
                    remote_device,
                    remote_updated_at,
                    remote_revision,
                    remote_hash,
                    conflict_session,
                };
            }
        }
    }

    // 2. Collect opted-in vault data strictly in zeroizing RAM buffers.
    let credentials = if cfg.scopes.encrypted_vault
        && cfg.scopes.vault_ssh_credentials
        && let Some(store) = cred_store
    {
        match export_ssh_credentials_in_memory(store, &current_table, &[], false).await {
            Ok(c) => c,
            Err(err) => return PushOutcome::Error(err),
        }
    } else {
        Vec::new()
    };

    let ssh_keys = if cfg.scopes.encrypted_vault
        && cfg.scopes.vault_ssh_keys
        && let Some(dir) = ssh_dir
    {
        export_ssh_key_pairs(dir, &current_table)
    } else {
        Vec::new()
    };

    let contrib_map = if cfg.scopes.encrypted_vault
        && cfg.scopes.vault_plugin_scopes
        && let Some(reg) = contributors
    {
        match export_contributor_scopes(reg, cfg) {
            Ok(m) => m,
            Err(err) => return PushOutcome::Error(err),
        }
    } else {
        BTreeMap::new()
    };

    let scopes = cfg.scopes;
    let updated_at = Timestamp::now().to_string();

    let personal_exported = match export_personal_scopes(
        scopes,
        &current_table,
        &config_root,
        runbooks_provider,
        contributors,
        history_service,
        &updated_at,
    )
    .await
    {
        Ok(p) => p,
        Err((message, scope_statuses)) => {
            return PushOutcome::ScopeError {
                message,
                scope_statuses,
            };
        }
    };
    let scope_statuses = personal_exported.statuses.clone();
    let hosts_payload = personal_exported.hosts;
    let keybindings_payload = personal_exported.keybindings;
    let launch_configs_payload = personal_exported.launch_configs;
    let runbooks_payload = personal_exported.runbooks;
    let history_snapshot = personal_exported.history;

    let next_revision = base_revision.saturating_add(1);
    let pass_clone = passphrase.clone();
    let exported_at = updated_at.clone();
    let device_id = cfg.device_id.clone();
    let device_name = cfg.device_name.clone();
    let cipher = cfg.vault_cipher;

    let enc_res = tokio::task::spawn_blocking(
        move || -> Result<(String, Vec<u8>, SyncDocumentSnapshot), String> {
            let has_std_scopes = scopes.core_terminal || scopes.appearance || scopes.plugins;
            let settings_payload = if has_std_scopes {
                Some(export_payload(
                    &current_table,
                    &config_root,
                    scopes,
                    exported_at.clone(),
                )?)
            } else {
                None
            };
            let custom_themes = settings_payload
                .as_ref()
                .and_then(|p| p.custom_themes.clone())
                .unwrap_or_default();

            let doc_snap = SyncDocumentSnapshot::from_toml_table(
                &current_table,
                custom_themes,
                credentials.clone(),
                ssh_keys.clone(),
                contrib_map.clone(),
            )?;

            if scopes.uses_v2_bundle() {
                let meta = VaultBundleSealMeta {
                    vault_id: PERSONAL_VAULT_ID.to_string(),
                    namespace: PERSONAL_NAMESPACE.to_string(),
                    revision: next_revision,
                    revision_id: uuid::Uuid::new_v4().to_string(),
                    device_id,
                    device_name,
                    updated_at: exported_at,
                    cipher,
                    kdf_params,
                };
                let bundle = seal_vault_bundle(
                    &VaultBundleInput {
                        settings: settings_payload.as_ref(),
                        hosts: hosts_payload.as_ref(),
                        keybindings: keybindings_payload.as_ref(),
                        launch_configs: launch_configs_payload.as_ref(),
                        runbooks: runbooks_payload.as_ref(),
                        history: history_snapshot.as_ref(),
                        credentials: &credentials,
                        ssh_keys: &ssh_keys,
                        contributors: &contrib_map,
                    },
                    &pass_clone,
                    meta,
                )
                .map_err(|e| e.to_string())?;
                let hash = bundle.bundle_hash();
                let json_bytes = serde_json::to_vec_pretty(&bundle)
                    .map_err(|e| format!("failed to serialize vault bundle: {e}"))?;
                Ok((hash, json_bytes, doc_snap))
            } else {
                let payload = settings_payload
                    .ok_or_else(|| "at least one sync scope must be enabled".to_string())?;
                let plaintext = Zeroizing::new(
                    serde_json::to_vec(&payload)
                        .map_err(|e| format!("failed to serialize payload: {e}"))?,
                );
                let meta = EnvelopeMetadata {
                    device_id,
                    device_name,
                    updated_at: exported_at,
                    revision: next_revision,
                    scopes: scopes.as_labels(),
                };
                let env = if kdf_params == KdfParams::PRODUCTION {
                    encrypt_envelope(&plaintext, &pass_clone, meta).map_err(|e| e.to_string())?
                } else {
                    crate::crypto::encrypt_envelope_with_kdf(
                        &plaintext,
                        &pass_clone,
                        meta,
                        kdf_params,
                    )
                    .map_err(|e| e.to_string())?
                };
                let hash = env.envelope_hash();
                let json_bytes = serde_json::to_vec_pretty(&env)
                    .map_err(|e| format!("failed to serialize envelope: {e}"))?;
                Ok((hash, json_bytes, doc_snap))
            }
        },
    )
    .await;

    let (envelope_hash, envelope_json, pushed_snapshot) = match enc_res {
        Ok(Ok(triple)) => triple,
        Ok(Err(err)) => return PushOutcome::Error(err),
        Err(err) => return PushOutcome::Error(err.to_string()),
    };

    // 3. Upload encrypted envelope/bundle JSON.
    match provider.put_envelope(&envelope_json).await {
        Ok(put_res) => PushOutcome::Pushed {
            envelope_hash,
            revision: next_revision,
            updated_at,
            etag: put_res.etag,
            created_gist_id: put_res.created_gist_id,
            pushed_snapshot: Some(pushed_snapshot),
            scope_statuses,
        },
        Err(err) => PushOutcome::Error(err.to_string()),
    }
}

/// Backward-compatible pull helper used by tests.
#[cfg(test)]
pub(crate) async fn execute_pull(
    provider: &dyn SyncProvider,
    cfg: &CloudSyncConfig,
    passphrase: &Zeroizing<String>,
    snap_provider: &dyn SettingsSnapshotProvider,
    enforce_production_kdf: bool,
) -> PullOutcome {
    execute_pull_full(
        provider,
        cfg,
        passphrase,
        snap_provider,
        None,
        None,
        None,
        None,
        None,
        enforce_production_kdf,
    )
    .await
}

struct DecodedPull {
    merged_config: toml::Table,
    reload_custom_themes: bool,
    envelope_hash: String,
    revision: u64,
    updated_at: String,
    remote_device: String,
    personal: IncomingPersonalScopes,
    credentials: Vec<VaultCredentialItem>,
    ssh_keys: Vec<VaultSshKeyPair>,
    contributors: BTreeMap<String, VaultContributorScopeData>,
    pulled_snapshot: SyncDocumentSnapshot,
}

#[allow(
    clippy::too_many_arguments,
    reason = "pull orchestration threads provider, config, passphrase, snapshot, optional vaults/contributors/runbooks/history, and KDF policy"
)]
pub(crate) async fn execute_pull_full(
    provider: &dyn SyncProvider,
    cfg: &CloudSyncConfig,
    passphrase: &Zeroizing<String>,
    snap_provider: &dyn SettingsSnapshotProvider,
    contributors: Option<&SyncContributorRegistry>,
    runbooks_provider: Option<&dyn RunbooksSyncProvider>,
    history_service: Option<&pawsh_core::HistoryService>,
    cred_store: Option<&dyn CredentialStore>,
    ssh_dir: Option<&Path>,
    enforce_production_kdf: bool,
) -> PullOutcome {
    let fetched = match provider.fetch_envelope().await {
        Ok(Some(f)) => f,
        Ok(None) => return PullOutcome::Empty,
        Err(err) => return PullOutcome::Error(err.to_string()),
    };

    let (_, local_table) = snap_provider.current_config_table();
    let config_root = snap_provider.config_root();
    let pre_pull_snapshot = capture_local_snapshot(
        &local_table,
        &config_root,
        cfg,
        contributors,
        cred_store,
        ssh_dir,
    )
    .await
    .ok();

    let scopes = cfg.scopes;
    let pass_clone = passphrase.clone();
    let etag = fetched.etag;
    let raw_bytes = fetched.envelope_json;
    let local_table_dec = local_table.clone();
    let config_root_dec = config_root.clone();

    let dec_res = tokio::task::spawn_blocking(move || -> Result<DecodedPull, String> {
        if let Ok(bundle) = serde_json::from_slice::<EncryptedVaultBundle>(&raw_bytes)
            && bundle.format == VAULT_BUNDLE_FORMAT
        {
            let envelope_hash = bundle.bundle_hash();
            let revision = bundle.revision;
            let updated_at = bundle.updated_at.clone();
            let remote_device = bundle.device_name.clone();

            // Authenticate & decrypt EVERY scope atomically before touching any local state!
            let mut dec = open_vault_bundle(
                &bundle,
                &pass_clone,
                Some(PERSONAL_VAULT_ID),
                Some(PERSONAL_NAMESPACE),
                enforce_production_kdf,
            )
            .map_err(|e| e.to_string())?;

            let mut reload_themes = false;
            let mut merged_config = local_table_dec.clone();
            let mut custom_themes = BTreeMap::new();
            if let Some(ref payload) = dec.settings {
                if scopes.appearance
                    && let Some(themes) = &payload.custom_themes
                {
                    let _ = write_custom_themes(&config_root_dec, themes)?;
                    custom_themes.clone_from(themes);
                }
                let (merged, reload) =
                    merge_payload_into_config(&local_table_dec, payload, scopes)?;
                merged_config = merged;
                reload_themes = reload;
            }

            let personal = IncomingPersonalScopes {
                hosts: dec.hosts.take(),
                keybindings: dec.keybindings.take(),
                launch_configs: dec.launch_configs.take(),
                runbooks: dec.runbooks.take(),
                history: dec.history.take(),
            };
            let credentials = std::mem::take(&mut dec.credentials);
            let ssh_keys = std::mem::take(&mut dec.ssh_keys);
            let contributors = std::mem::take(&mut dec.contributors);
            let pulled_snapshot = SyncDocumentSnapshot::from_toml_table(
                &merged_config,
                custom_themes,
                credentials.clone(),
                ssh_keys.clone(),
                contributors.clone(),
            )?;

            return Ok(DecodedPull {
                merged_config,
                reload_custom_themes: reload_themes,
                envelope_hash,
                revision,
                updated_at,
                remote_device,
                personal,
                credentials,
                ssh_keys,
                contributors,
                pulled_snapshot,
            });
        }

        // Legacy v1 EncryptedEnvelope path (100% backward compatible!)
        let env: EncryptedEnvelope = serde_json::from_slice(&raw_bytes)
            .map_err(|e| format!("invalid encrypted sync envelope: {e}"))?;
        let envelope_hash = env.envelope_hash();
        let revision = env.revision;
        let updated_at = env.updated_at.clone();
        let remote_device = env.device_name.clone();

        let plaintext = if enforce_production_kdf {
            decrypt_envelope(&env, &pass_clone).map_err(|e| e.to_string())?
        } else {
            crate::crypto::decrypt_envelope_inner(&env, &pass_clone, false)
                .map_err(|e| e.to_string())?
        };
        let payload: SyncPayload = serde_json::from_slice(&plaintext)
            .map_err(|e| format!("failed to parse decrypted payload: {e}"))?;

        let mut custom_themes = BTreeMap::new();
        if scopes.appearance
            && let Some(themes) = &payload.custom_themes
        {
            let _ = write_custom_themes(&config_root_dec, themes)?;
            custom_themes.clone_from(themes);
        }
        let (merged, reload_themes) =
            merge_payload_into_config(&local_table_dec, &payload, scopes)?;
        let pulled_snapshot = SyncDocumentSnapshot::from_toml_table(
            &merged,
            custom_themes,
            Vec::new(),
            Vec::new(),
            BTreeMap::new(),
        )?;

        Ok(DecodedPull {
            merged_config: merged,
            reload_custom_themes: reload_themes,
            envelope_hash,
            revision,
            updated_at,
            remote_device,
            personal: IncomingPersonalScopes::default(),
            credentials: Vec::new(),
            ssh_keys: Vec::new(),
            contributors: BTreeMap::new(),
            pulled_snapshot,
        })
    })
    .await;

    let mut decoded = match dec_res {
        Ok(Ok(d)) => d,
        Ok(Err(err)) => return PullOutcome::Error(err),
        Err(err) => return PullOutcome::Error(err.to_string()),
    };

    // Apply all enabled Cloud Sync 2.0 encrypted personal scopes deterministically & idempotently
    // AFTER AEAD authentication succeeded!
    let (scope_statuses, personal_actions) = match apply_personal_scopes(
        scopes,
        decoded.personal,
        &mut decoded.merged_config,
        &config_root,
        runbooks_provider,
        contributors,
        history_service,
    )
    .await
    {
        Ok(res) => res,
        Err((message, scope_statuses)) => {
            return PullOutcome::ScopeError {
                message,
                scope_statuses,
            };
        }
    };

    // Apply opted-in vault scopes AFTER AEAD verification succeeded!
    if scopes.encrypted_vault
        && scopes.vault_ssh_credentials
        && !decoded.credentials.is_empty()
        && let Some(store) = cred_store
        && let Err(err) = import_ssh_credentials_in_memory(store, &decoded.credentials, true).await
    {
        return PullOutcome::Error(err);
    }

    if scopes.encrypted_vault
        && scopes.vault_ssh_keys
        && !decoded.ssh_keys.is_empty()
        && let Some(dir) = ssh_dir
        && let Err(err) = import_ssh_key_pairs(dir, &decoded.ssh_keys, true)
    {
        return PullOutcome::Error(err);
    }

    let mut contributor_actions = personal_actions;

    if scopes.encrypted_vault
        && scopes.vault_plugin_scopes
        && !decoded.contributors.is_empty()
        && let Some(reg) = contributors
    {
        match import_contributor_scopes(reg, &decoded.contributors, cfg) {
            Ok(actions) => contributor_actions.extend(
                actions
                    .into_iter()
                    .filter_map(PendingSyncAction::from_contributor_action),
            ),
            Err(err) => return PullOutcome::Error(err),
        }
    }

    PullOutcome::Pulled {
        merged_config: decoded.merged_config,
        reload_custom_themes: decoded.reload_custom_themes,
        envelope_hash: decoded.envelope_hash,
        revision: decoded.revision,
        updated_at: decoded.updated_at,
        etag,
        remote_device: decoded.remote_device,
        contributor_actions,
        pre_pull_snapshot: pre_pull_snapshot.map(Box::new),
        pulled_snapshot: Some(Box::new(decoded.pulled_snapshot)),
        scope_statuses,
    }
}
