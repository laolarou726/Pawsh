//! Shared Team Vaults engine: isolated encrypted remote namespaces (`team/<vault_id>/...`),
//! independent Argon2id key derivation, per-member Ed25519 push signing & verification,
//! hash-chained [`crate::team_crypto::SignedMemberManifest`] cryptographic role enforcement,
//! key rotation/revocation, and selectable team sync categories.

use crate::config::{
    CloudSyncConfig, TeamMemberRole, TeamVaultConfig, TeamVaultRole, is_valid_vault_id,
};
use crate::crypto::{
    CryptoError, KdfParams, VaultAadContext, VaultEncryptedEnvelope,
    decrypt_vault_envelope_checked, encrypt_vault_envelope_with_kdf,
};
use crate::providers::{SyncError, SyncProvider};
use crate::state::PendingSyncAction;
use crate::team_crypto::{
    SignedMemberManifest, SignedTeamPushEnvelope, TeamCryptoError, TrustedManifestState,
    VerifiedTeamPush, sign_team_push_envelope, verify_signed_team_push,
};
use crate::vault::{VaultCredentialItem, import_ssh_credentials_in_memory};
use jiff::Timestamp;
use pawsh_plugin_api::SyncContributorRegistry;
use pawsh_ssh::credentials::CredentialStore;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use thiserror::Error;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

pub const TEAM_VAULT_SCHEMA_VERSION: u32 = 1;
pub const TEAM_VAULT_SCOPE: &str = "team_vault";

/// Errors returned by Shared Team Vault sync operations.
#[derive(Debug, Error)]
pub enum TeamSyncError {
    #[error(
        "team vault '{vault_name}' ({vault_id}) is Read-Only; remote pushes are blocked by access policy"
    )]
    ReadOnlyPolicyBlocked {
        vault_id: String,
        vault_name: String,
    },
    #[error("invalid team vault ID: {0}")]
    InvalidVaultId(String),
    #[error("team vault '{0}' is locked — unlock with the team passphrase first")]
    VaultLocked(String),
    #[error("team vault has no enabled sync categories")]
    NoCategoriesSelected,
    #[error("team vault crypto error: {0}")]
    Crypto(#[from] CryptoError),
    #[error("team vault signature/manifest verification failed: {0}")]
    Signature(#[from] TeamCryptoError),
    #[error("team vault provider error: {0}")]
    Provider(#[from] SyncError),
    #[error("team vault payload error: {0}")]
    Payload(String),
}

/// Computes and validates the canonical remote namespace `team/<vault_id>`.
pub fn team_namespace(vault_id: &str) -> Result<String, TeamSyncError> {
    if !is_valid_vault_id(vault_id) {
        return Err(TeamSyncError::InvalidVaultId(vault_id.to_string()));
    }
    Ok(format!("team/{vault_id}"))
}

/// Plaintext payload encrypted inside a Team Vault envelope under namespace `team/<vault_id>`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamVaultPayload {
    pub schema_version: u32,
    pub vault_id: String,
    pub team_name: String,
    pub exported_at: String,
    pub author_device: String,
    /// Shared team SSH hosts (`SshProfile` JSON objects carrying optional `environment` tags).
    #[serde(default)]
    pub shared_hosts: Vec<JsonValue>,
    /// Shared visual environment isolation presets (`PROD`, `STAGING`, `DEV`, custom tags).
    #[serde(default)]
    pub environment_tags: BTreeMap<String, JsonValue>,
    /// Shared SSH port-forwarding tunnels (`TunnelConfig` JSON objects).
    #[serde(default)]
    pub ssh_tunnels: Vec<JsonValue>,
    /// Shared command snippets (`SnippetEntry` JSON objects).
    #[serde(default)]
    pub snippets: Vec<JsonValue>,
    /// Opt-in shared team vault credentials (wiped on drop).
    #[serde(default)]
    pub shared_credentials: Vec<VaultCredentialItem>,
}

impl Zeroize for TeamVaultPayload {
    fn zeroize(&mut self) {
        for c in &mut self.shared_credentials {
            c.zeroize();
        }
        self.shared_credentials.clear();
    }
}

impl Drop for TeamVaultPayload {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for TeamVaultPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TeamVaultPayload")
            .field("vault_id", &self.vault_id)
            .field("team_name", &self.team_name)
            .field("shared_hosts", &self.shared_hosts.len())
            .field("environment_tags", &self.environment_tags.len())
            .field("ssh_tunnels", &self.ssh_tunnels.len())
            .field("snippets", &self.snippets.len())
            .field("shared_credentials", &self.shared_credentials.len())
            .finish_non_exhaustive()
    }
}

/// UI metadata badge tracking an item synced from a Team Vault (marking `read_only = true` when
/// the vault's role is [`TeamVaultRole::ReadOnly`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSyncedItemRecord {
    pub vault_id: String,
    pub team_name: String,
    pub item_kind: String,
    pub item_id: String,
    pub label: String,
    pub env_tag: Option<String>,
    pub read_only: bool,
}

/// Outcome of pushing a signed Shared Team Vault.
pub enum TeamPushOutcome {
    Pushed {
        vault_id: String,
        envelope_hash: String,
        revision: u64,
        revision_id: String,
        updated_at: String,
        etag: Option<String>,
        author_member_id: String,
        author_key_id: String,
        manifest_epoch: u64,
    },
    Conflict {
        vault_id: String,
        remote_device: String,
        remote_updated_at: String,
        remote_revision: u64,
        remote_hash: String,
        remote_envelope: Box<VaultEncryptedEnvelope>,
    },
}

/// Cryptographic signing inputs required to publish an authenticated team-vault push.
pub struct TeamPushSigningContext<'a> {
    pub credential_store: &'a dyn CredentialStore,
    pub trusted_manifest: &'a TrustedManifestState,
    pub author_member_id: &'a str,
    pub author_key_id: &'a str,
}

/// Cryptographic verification anchor required on every team-vault pull/apply.
pub struct TeamPullVerifyContext<'a> {
    pub trusted_manifest: Option<&'a SignedMemberManifest>,
    pub pinned_root_owner_pubkey_b64: Option<&'a str>,
    pub acknowledged_encryption_key_epoch: u64,
}

/// Outcome of pulling a cryptographically verified Shared Team Vault.
pub struct TeamPullOutcome {
    pub vault_id: String,
    pub empty: bool,
    pub merged_config: Option<toml::Table>,
    pub contributor_actions: Vec<PendingSyncAction>,
    pub imported_credentials: usize,
    pub synced_items: Vec<TeamSyncedItemRecord>,
    pub synced_host_ids: Vec<String>,
    pub synced_tunnel_ids: Vec<String>,
    pub synced_snippet_ids: Vec<String>,
    pub envelope_hash: Option<String>,
    pub revision: u64,
    pub updated_at: Option<String>,
    pub etag: Option<String>,
    pub remote_device: Option<String>,
    pub payload: Option<TeamVaultPayload>,
    pub verified: Option<VerifiedTeamPush>,
    pub manifest_chain: Vec<SignedMemberManifest>,
}

/// Exports selected team categories from `local_config` and optional `SyncContributorRegistry`.
pub fn export_team_payload(
    team: &TeamVaultConfig,
    local_config: &toml::Table,
    contributors: Option<&SyncContributorRegistry>,
    shared_credentials: Vec<VaultCredentialItem>,
    author_device: String,
) -> Result<TeamVaultPayload, TeamSyncError> {
    if !team.categories.any_selected() {
        return Err(TeamSyncError::NoCategoriesSelected);
    }

    let mut payload = TeamVaultPayload {
        schema_version: TEAM_VAULT_SCHEMA_VERSION,
        vault_id: team.vault_id.clone(),
        team_name: team.name.clone(),
        exported_at: Timestamp::now().to_string(),
        author_device,
        shared_hosts: Vec::new(),
        environment_tags: BTreeMap::new(),
        ssh_tunnels: Vec::new(),
        snippets: Vec::new(),
        shared_credentials: if team.categories.shared_credentials {
            shared_credentials
        } else {
            Vec::new()
        },
    };

    let settings_tbl = local_config
        .get("plugins")
        .and_then(toml::Value::as_table)
        .and_then(|p| p.get("settings"))
        .and_then(toml::Value::as_table);

    if team.categories.shared_hosts
        && let Some(hosts_arr) = settings_tbl
            .and_then(|s| s.get("pawsh.ssh"))
            .and_then(toml::Value::as_table)
            .and_then(|ssh| ssh.get("hosts"))
            .and_then(toml::Value::as_array)
    {
        for h in hosts_arr {
            let mut jv = serde_json::to_value(h)
                .map_err(|e| TeamSyncError::Payload(format!("host serialize failed: {e}")))?;
            if !team.categories.environment_tags
                && let Some(obj) = jv.as_object_mut()
            {
                obj.remove("environment");
            }
            payload.shared_hosts.push(jv);
        }
    }

    if team.categories.environment_tags {
        if let Some(env_tbl) = settings_tbl
            .and_then(|s| s.get("pawsh.env_isolation"))
            .and_then(toml::Value::as_table)
        {
            for (k, v) in env_tbl {
                if let Ok(jv) = serde_json::to_value(v) {
                    payload.environment_tags.insert(k.clone(), jv);
                }
            }
        }
        // Also collect explicit PROD/STAGING/DEV tags attached to shared hosts.
        for host in &payload.shared_hosts {
            if let (Some(hid), Some(env_val)) = (
                host.get("id").and_then(JsonValue::as_str),
                host.get("environment"),
            ) {
                payload
                    .environment_tags
                    .insert(format!("host:{hid}"), env_val.clone());
            }
        }
    }

    if team.categories.ssh_tunnels
        && let Some(tunnels_arr) = settings_tbl
            .and_then(|s| s.get("pawsh.ssh_tunnels"))
            .and_then(toml::Value::as_table)
            .and_then(|t| t.get("tunnels"))
            .and_then(toml::Value::as_array)
    {
        for t in tunnels_arr {
            if let Ok(jv) = serde_json::to_value(t) {
                payload.ssh_tunnels.push(jv);
            }
        }
    }

    if team.categories.snippets {
        if let Some(reg) = contributors
            && let Some(snip_contrib) = reg.get("snippets")
            && let Ok(bytes) = snip_contrib.export_sync_payload()
            && let Ok(parsed) = serde_json::from_slice::<JsonValue>(&bytes)
            && let Some(arr) = parsed.get("snippets").and_then(JsonValue::as_array)
        {
            payload.snippets.clone_from(arr);
        } else if let Some(snips_arr) = settings_tbl
            .and_then(|s| s.get("pawsh.snippets"))
            .and_then(toml::Value::as_table)
            .and_then(|sn| sn.get("snippets"))
            .and_then(toml::Value::as_array)
        {
            for s in snips_arr {
                if let Ok(jv) = serde_json::to_value(s) {
                    payload.snippets.push(jv);
                }
            }
        }
    }

    Ok(payload)
}

/// Parameters bundled for [`execute_team_push`].
pub struct TeamPushRequest<'a> {
    pub cfg: &'a CloudSyncConfig,
    pub team: &'a TeamVaultConfig,
    pub team_passphrase: &'a Zeroizing<String>,
    pub payload: &'a TeamVaultPayload,
    pub signing: TeamPushSigningContext<'a>,
    pub force: bool,
    pub kdf_params: KdfParams,
}

/// Pushes an Ed25519-signed encrypted Team Vault payload into isolated namespace
/// `team/<vault_id>/...`.
///
/// **Cryptographic & Policy Enforcement**:
/// 1. Verifies the pushing member's cryptographic role inside `trusted_manifest` (rejecting
///    `Viewer`s and revoked/unknown keys BEFORE any encryption or network mutation!).
/// 2. Rejects local `ReadOnly` vaults with [`TeamSyncError::ReadOnlyPolicyBlocked`].
/// 3. Wraps the AEAD-encrypted [`VaultEncryptedEnvelope`] inside a canonical
///    [`SignedTeamPushEnvelope`] signed with the author's OS-keychain Ed25519 key.
pub async fn execute_team_push(
    provider: &dyn SyncProvider,
    req: TeamPushRequest<'_>,
) -> Result<TeamPushOutcome, TeamSyncError> {
    let TeamPushRequest {
        cfg,
        team,
        team_passphrase,
        payload,
        signing,
        force,
        kdf_params,
    } = req;

    // 1. CRYPTOGRAPHIC ROLE ENFORCEMENT: verify active key + push permission in trusted manifest!
    let (member, _) = signing
        .trusted_manifest
        .current
        .body
        .resolve_active_key(signing.author_member_id, signing.author_key_id)?;
    if !member.role.can_push() {
        return Err(TeamSyncError::Signature(
            TeamCryptoError::ViewerPushForbidden {
                member_id: member.member_id.clone(),
            },
        ));
    }

    // Secondary defense: honor local ReadOnly safety toggle as well.
    if team.role == TeamVaultRole::ReadOnly {
        return Err(TeamSyncError::ReadOnlyPolicyBlocked {
            vault_id: team.vault_id.clone(),
            vault_name: team.name.clone(),
        });
    }

    let namespace = team_namespace(&team.vault_id)?;

    // 2. Check remote signed envelope for zero-knowledge conflict detection & parent hash chaining.
    let remote_existing = provider.fetch_envelope().await?;
    let mut base_revision = team.last_synced_revision;
    let mut parent_hash = team
        .last_synced_hash
        .clone()
        .unwrap_or_else(|| "genesis".to_string());

    if let Some(remote) = remote_existing {
        match serde_json::from_slice::<SignedTeamPushEnvelope>(&remote.envelope_json) {
            Ok(remote_signed) => {
                let remote_hash = remote_signed.signed_envelope_hash();
                base_revision = base_revision.max(remote_signed.encrypted_envelope.revision);
                if !force && team.last_synced_hash.as_deref() != Some(remote_hash.as_str()) {
                    return Ok(TeamPushOutcome::Conflict {
                        vault_id: team.vault_id.clone(),
                        remote_device: remote_signed.encrypted_envelope.device_name.clone(),
                        remote_updated_at: remote_signed.encrypted_envelope.updated_at.clone(),
                        remote_revision: remote_signed.encrypted_envelope.revision,
                        remote_hash,
                        remote_envelope: Box::new(remote_signed.encrypted_envelope),
                    });
                }
                parent_hash = remote_hash;
            }
            Err(err) if !force => {
                return Err(TeamSyncError::Payload(format!(
                    "remote team vault payload is unsigned, corrupted, or unrecognized (use Force Push only to overwrite): {err}"
                )));
            }
            Err(err) => {
                tracing::warn!(
                    vault_id = %team.vault_id,
                    %err,
                    "force-overwriting corrupted/legacy remote team vault payload with signed envelope"
                );
            }
        }
    }

    // 3. Encrypt payload with independent team passphrase + namespace AAD binding on blocking pool.
    let next_revision = base_revision.saturating_add(1);
    let revision_id = Uuid::new_v4().to_string();
    let updated_at = Timestamp::now().to_string();
    let ctx = VaultAadContext {
        vault_id: team.vault_id.clone(),
        namespace,
        scope: TEAM_VAULT_SCOPE.to_string(),
        schema_version: TEAM_VAULT_SCHEMA_VERSION,
        revision_id: revision_id.clone(),
        revision: next_revision,
        device_id: cfg.device_id.clone(),
        device_name: cfg.device_name.clone(),
        updated_at: updated_at.clone(),
    };
    let cipher = team.cipher;
    let pass_clone = team_passphrase.clone();
    let payload_clone = payload.clone();

    let encrypted_env =
        tokio::task::spawn_blocking(move || -> Result<VaultEncryptedEnvelope, TeamSyncError> {
            let plain = Zeroizing::new(
                serde_json::to_vec(&payload_clone)
                    .map_err(|e| TeamSyncError::Payload(e.to_string()))?,
            );
            let env =
                encrypt_vault_envelope_with_kdf(&plain, &pass_clone, ctx, cipher, kdf_params)?;
            Ok(env)
        })
        .await
        .map_err(|e| TeamSyncError::Payload(e.to_string()))??;

    // 4. Sign push envelope with member's Ed25519 key in OS keychain!
    let signed_envelope = sign_team_push_envelope(
        signing.credential_store,
        signing.trusted_manifest,
        signing.author_member_id,
        signing.author_key_id,
        parent_hash,
        encrypted_env,
    )
    .await?;
    let envelope_hash = signed_envelope.signed_envelope_hash();
    let manifest_epoch = signed_envelope.manifest.body.manifest_epoch;
    let envelope_json = serde_json::to_vec_pretty(&signed_envelope)
        .map_err(|e| TeamSyncError::Payload(e.to_string()))?;

    let put_res = provider.put_envelope(&envelope_json).await?;
    Ok(TeamPushOutcome::Pushed {
        vault_id: team.vault_id.clone(),
        envelope_hash,
        revision: next_revision,
        revision_id,
        updated_at,
        etag: put_res.etag,
        author_member_id: signing.author_member_id.to_string(),
        author_key_id: signing.author_key_id.to_string(),
        manifest_epoch,
    })
}

/// Parameters bundled for [`execute_team_pull`].
pub struct TeamPullRequest<'a> {
    pub team: &'a TeamVaultConfig,
    pub team_passphrase: &'a Zeroizing<String>,
    pub local_config: &'a toml::Table,
    pub verify: TeamPullVerifyContext<'a>,
    pub contributors: Option<&'a SyncContributorRegistry>,
    pub credential_store: Option<&'a dyn CredentialStore>,
    pub enforce_production_kdf: bool,
}

/// Pulls, cryptographically verifies Ed25519 manifest chain & push signature + role authorization,
/// verifies namespace/vault AAD, decrypts, and merges a Shared Team Vault into local config.
///
/// **NEVER decrypts or applies any payload whose Ed25519 signature, manifest chain, rollback
/// epoch, revoked-key check, or cryptographic push role (`Viewer` rejected!) fails!**
pub async fn execute_team_pull(
    provider: &dyn SyncProvider,
    req: TeamPullRequest<'_>,
) -> Result<TeamPullOutcome, TeamSyncError> {
    let TeamPullRequest {
        team,
        team_passphrase,
        local_config,
        verify,
        contributors,
        credential_store,
        enforce_production_kdf,
    } = req;

    let namespace = team_namespace(&team.vault_id)?;
    let Some(fetched) = provider.fetch_envelope().await? else {
        return Ok(TeamPullOutcome {
            vault_id: team.vault_id.clone(),
            empty: true,
            merged_config: None,
            contributor_actions: Vec::new(),
            imported_credentials: 0,
            synced_items: Vec::new(),
            synced_host_ids: Vec::new(),
            synced_tunnel_ids: Vec::new(),
            synced_snippet_ids: Vec::new(),
            envelope_hash: None,
            revision: team.last_synced_revision,
            updated_at: None,
            etag: None,
            remote_device: None,
            payload: None,
            verified: None,
            manifest_chain: Vec::new(),
        });
    };

    let vault_id = team.vault_id.clone();
    let pass_clone = team_passphrase.clone();
    let raw_bytes = fetched.envelope_json;
    let etag = fetched.etag;
    let trusted_manifest_clone = verify.trusted_manifest.cloned();
    let pinned_root_clone = verify.pinned_root_owner_pubkey_b64.map(ToOwned::to_owned);
    let ack_enc_epoch = verify.acknowledged_encryption_key_epoch;

    let (payload, envelope_hash, revision, updated_at, remote_device, verified, manifest_chain) =
        tokio::task::spawn_blocking(
            move || -> Result<
                (
                    TeamVaultPayload,
                    String,
                    u64,
                    String,
                    String,
                    VerifiedTeamPush,
                    Vec<SignedMemberManifest>,
                ),
                TeamSyncError,
            > {
                let signed: SignedTeamPushEnvelope =
                    serde_json::from_slice(&raw_bytes).map_err(|e| {
                        TeamSyncError::Payload(format!(
                            "invalid or unsigned team envelope (Ed25519 signature required): {e}"
                        ))
                    })?;

                // 1. CRYPTOGRAPHIC VERIFICATION BEFORE DECRYPTION!
                let verified = verify_signed_team_push(
                    &signed,
                    &vault_id,
                    &namespace,
                    TEAM_VAULT_SCOPE,
                    trusted_manifest_clone.as_ref(),
                    pinned_root_clone.as_deref(),
                    ack_enc_epoch,
                )?;

                let hash = signed.signed_envelope_hash();
                let rev = signed.encrypted_envelope.revision;
                let ts = signed.encrypted_envelope.updated_at.clone();
                let dev = signed.encrypted_envelope.device_name.clone();
                let chain = signed.manifest_chain.clone();

                // 2. Decrypt AEAD payload ONLY after Ed25519 + manifest + role checks passed!
                let plain = decrypt_vault_envelope_checked(
                    &signed.encrypted_envelope,
                    &pass_clone,
                    Some(&vault_id),
                    Some(&namespace),
                    Some(TEAM_VAULT_SCOPE),
                    enforce_production_kdf,
                )?;
                let parsed: TeamVaultPayload = serde_json::from_slice(&plain).map_err(|e| {
                    TeamSyncError::Payload(format!("invalid decrypted team payload: {e}"))
                })?;
                if parsed.schema_version != TEAM_VAULT_SCHEMA_VERSION {
                    return Err(TeamSyncError::Crypto(CryptoError::UnsupportedVersion(
                        parsed.schema_version,
                    )));
                }
                if parsed.vault_id != vault_id {
                    return Err(TeamSyncError::Crypto(CryptoError::AuthenticationFailed(
                        "team payload vault_id mismatch".to_string(),
                    )));
                }
                Ok((parsed, hash, rev, ts, dev, verified, chain))
            },
        )
        .await
        .map_err(|e| TeamSyncError::Payload(e.to_string()))??;

    // Derive read_only strictly from the cryptographically verified manifest role when present!
    let verified_local_role = verified
        .verified_manifest
        .body
        .find_member(&team.local_member_id)
        .map(|m| m.role);
    let read_only = match verified_local_role {
        Some(TeamMemberRole::Viewer) => true,
        Some(_) | None => team.role == TeamVaultRole::ReadOnly,
    };
    let mut synced_items = Vec::new();
    let mut synced_host_ids = Vec::new();
    let mut synced_tunnel_ids = Vec::new();
    let mut synced_snippet_ids = Vec::new();

    // Merge team items non-destructively into local config (preserving personal entries!)
    let merged_config = merge_team_payload_into_config(
        local_config,
        team,
        &payload,
        read_only,
        &mut synced_items,
        &mut synced_host_ids,
        &mut synced_tunnel_ids,
    )?;

    // Merge team snippets into `pawsh.snippets` contributor if registered and enabled.
    let mut contributor_actions = Vec::new();
    if team.categories.snippets && !payload.snippets.is_empty() {
        for snip in &payload.snippets {
            let sid = snip
                .get("id")
                .and_then(JsonValue::as_str)
                .unwrap_or("snippet")
                .to_string();
            let title = snip
                .get("title")
                .and_then(JsonValue::as_str)
                .unwrap_or(&sid)
                .to_string();
            synced_snippet_ids.push(sid.clone());
            synced_items.push(TeamSyncedItemRecord {
                vault_id: team.vault_id.clone(),
                team_name: team.name.clone(),
                item_kind: "snippet".to_string(),
                item_id: sid,
                label: title,
                env_tag: None,
                read_only,
            });
        }
        if let Some(reg) = contributors
            && let Some(snip_contrib) = reg.get("snippets")
            && let Ok(existing_bytes) = snip_contrib.export_sync_payload()
            && let Ok(mut bundle_json) = serde_json::from_slice::<JsonValue>(&existing_bytes)
        {
            if let Some(arr) = bundle_json
                .get_mut("snippets")
                .and_then(JsonValue::as_array_mut)
            {
                let team_ids: BTreeSet<String> = synced_snippet_ids.iter().cloned().collect();
                arr.retain(|s| {
                    s.get("id")
                        .and_then(JsonValue::as_str)
                        .is_none_or(|id| !team_ids.contains(id))
                });
                for s in &payload.snippets {
                    arr.push(s.clone());
                }
            }
            if let Ok(updated_bytes) = serde_json::to_vec(&bundle_json)
                && let Ok(actions) = snip_contrib.import_sync_payload(&updated_bytes)
            {
                for act in actions {
                    if let Some(pa) = PendingSyncAction::from_contributor_action(act) {
                        contributor_actions.push(pa);
                    }
                }
            }
        }
    }

    // Opt-in shared credentials imported directly into CredentialStore in RAM.
    let imported_credentials = if team.categories.shared_credentials
        && !payload.shared_credentials.is_empty()
        && let Some(store) = credential_store
    {
        import_ssh_credentials_in_memory(store, &payload.shared_credentials, true)
            .await
            .map_err(TeamSyncError::Payload)?
    } else {
        0
    };

    Ok(TeamPullOutcome {
        vault_id: team.vault_id.clone(),
        empty: false,
        merged_config: Some(merged_config),
        contributor_actions,
        imported_credentials,
        synced_items,
        synced_host_ids,
        synced_tunnel_ids,
        synced_snippet_ids,
        envelope_hash: Some(envelope_hash),
        revision,
        updated_at: Some(updated_at),
        etag,
        remote_device: Some(remote_device),
        payload: Some(payload),
        verified: Some(verified),
        manifest_chain,
    })
}

fn merge_team_payload_into_config(
    local_config: &toml::Table,
    team: &TeamVaultConfig,
    payload: &TeamVaultPayload,
    read_only: bool,
    synced_items: &mut Vec<TeamSyncedItemRecord>,
    synced_host_ids: &mut Vec<String>,
    synced_tunnel_ids: &mut Vec<String>,
) -> Result<toml::Table, TeamSyncError> {
    let mut merged = local_config.clone();

    let plugins_tbl = merged
        .entry("plugins".to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .ok_or_else(|| TeamSyncError::Payload("invalid [plugins] table".to_string()))?;
    let settings_tbl = plugins_tbl
        .entry("settings".to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .ok_or_else(|| TeamSyncError::Payload("invalid [plugins.settings] table".to_string()))?;

    // 1. Merge shared SSH hosts & environment tags (preserving personal hosts!).
    if team.categories.shared_hosts && !payload.shared_hosts.is_empty() {
        let ssh_tbl = settings_tbl
            .entry("pawsh.ssh".to_string())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .ok_or_else(|| TeamSyncError::Payload("invalid pawsh.ssh settings".to_string()))?;
        let hosts_arr = ssh_tbl
            .entry("hosts".to_string())
            .or_insert_with(|| toml::Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or_else(|| TeamSyncError::Payload("invalid pawsh.ssh hosts array".to_string()))?;

        // Remove stale entries previously synced from this team vault before inserting updated ones.
        let prev_team_ids: BTreeSet<&str> =
            team.synced_host_ids.iter().map(String::as_str).collect();
        let incoming_ids: BTreeSet<String> = payload
            .shared_hosts
            .iter()
            .filter_map(|h| {
                h.get("id")
                    .and_then(JsonValue::as_str)
                    .map(ToOwned::to_owned)
            })
            .collect();

        hosts_arr.retain(|entry| {
            entry
                .as_table()
                .and_then(|t| t.get("id"))
                .and_then(toml::Value::as_str)
                .is_none_or(|id| !prev_team_ids.contains(id) && !incoming_ids.contains(id))
        });

        for host in &payload.shared_hosts {
            let mut host_copy = host.clone();
            if !team.categories.environment_tags
                && let Some(obj) = host_copy.as_object_mut()
            {
                obj.remove("environment");
            }
            let hid = host_copy
                .get("id")
                .and_then(JsonValue::as_str)
                .unwrap_or("team-host")
                .to_string();
            let label = host_copy
                .get("name")
                .and_then(JsonValue::as_str)
                .unwrap_or(&hid)
                .to_string();
            let env_tag = host_copy
                .get("environment")
                .and_then(|e| e.get("label").or_else(|| e.get("preset")))
                .and_then(JsonValue::as_str)
                .map(str::to_ascii_uppercase);

            // Tag team provenance cleanly on `tags` (and read-only tag when ReadOnly!)
            if let Some(obj) = host_copy.as_object_mut() {
                let tags = obj
                    .entry("tags".to_string())
                    .or_insert_with(|| JsonValue::Array(Vec::new()));
                if let Some(tag_arr) = tags.as_array_mut() {
                    let team_tag = format!("team:{}", team.vault_id);
                    if !tag_arr.iter().any(|t| t.as_str() == Some(&team_tag)) {
                        tag_arr.push(JsonValue::String(team_tag));
                    }
                    if read_only {
                        if !tag_arr.iter().any(|t| t.as_str() == Some("read-only")) {
                            tag_arr.push(JsonValue::String("read-only".to_string()));
                        }
                    } else {
                        tag_arr.retain(|t| t.as_str() != Some("read-only"));
                    }
                }
            }

            let serialized = serde_json::to_string(&host_copy)
                .map_err(|e| TeamSyncError::Payload(e.to_string()))?;
            let tv: toml::Value = serde_json::from_str(&serialized)
                .map_err(|e| TeamSyncError::Payload(e.to_string()))?;
            hosts_arr.push(tv);

            synced_host_ids.push(hid.clone());
            synced_items.push(TeamSyncedItemRecord {
                vault_id: team.vault_id.clone(),
                team_name: team.name.clone(),
                item_kind: "ssh_host".to_string(),
                item_id: hid,
                label,
                env_tag,
                read_only,
            });
        }
    }

    // 2. Merge shared SSH tunnels (preserving personal tunnels!).
    if team.categories.ssh_tunnels && !payload.ssh_tunnels.is_empty() {
        let tunnels_tbl = settings_tbl
            .entry("pawsh.ssh_tunnels".to_string())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .ok_or_else(|| {
                TeamSyncError::Payload("invalid pawsh.ssh_tunnels settings".to_string())
            })?;
        let tunnels_arr = tunnels_tbl
            .entry("tunnels".to_string())
            .or_insert_with(|| toml::Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or_else(|| TeamSyncError::Payload("invalid tunnels array".to_string()))?;

        let prev_ids: BTreeSet<&str> = team.synced_tunnel_ids.iter().map(String::as_str).collect();
        let incoming_ids: BTreeSet<String> = payload
            .ssh_tunnels
            .iter()
            .filter_map(|t| {
                t.get("id")
                    .and_then(JsonValue::as_str)
                    .map(ToOwned::to_owned)
            })
            .collect();
        tunnels_arr.retain(|entry| {
            entry
                .as_table()
                .and_then(|t| t.get("id"))
                .and_then(toml::Value::as_str)
                .is_none_or(|id| !prev_ids.contains(id) && !incoming_ids.contains(id))
        });

        for tunnel in &payload.ssh_tunnels {
            let tid = tunnel
                .get("id")
                .and_then(JsonValue::as_str)
                .unwrap_or("tunnel")
                .to_string();
            let label = tunnel
                .get("name")
                .and_then(JsonValue::as_str)
                .unwrap_or(&tid)
                .to_string();
            let serialized =
                serde_json::to_string(tunnel).map_err(|e| TeamSyncError::Payload(e.to_string()))?;
            let tv: toml::Value = serde_json::from_str(&serialized)
                .map_err(|e| TeamSyncError::Payload(e.to_string()))?;
            tunnels_arr.push(tv);

            synced_tunnel_ids.push(tid.clone());
            synced_items.push(TeamSyncedItemRecord {
                vault_id: team.vault_id.clone(),
                team_name: team.name.clone(),
                item_kind: "ssh_tunnel".to_string(),
                item_id: tid,
                label,
                env_tag: None,
                read_only,
            });
        }
    }

    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ProviderKind, ProviderSecrets, TeamSyncCategories};
    use crate::providers::build_team_provider;
    use crate::team_crypto::{
        MemberPublicKey, TeamMemberRecord, bootstrap_team_owner_manifest,
        generate_and_store_signing_key, upsert_member_and_sign_manifest,
    };
    use pawsh_ssh::credentials::InMemoryCredentialStore;

    #[tokio::test]
    async fn team_vault_enforces_namespace_isolation_and_readonly_vs_readwrite_policy() {
        let sync_dir = std::env::temp_dir().join(format!("pawsh-team-sync-{}", Uuid::new_v4()));
        let creds = InMemoryCredentialStore::new();
        let (owner_key, mut trusted_a) =
            bootstrap_team_owner_manifest(&creds, "sre-prod", "alice", "Alice SRE")
                .await
                .expect("bootstrap team A owner");
        let viewer_key = generate_and_store_signing_key(&creds, "sre-prod", "viewer-carol")
            .await
            .expect("viewer key");
        let epoch2 = upsert_member_and_sign_manifest(
            &creds,
            &trusted_a,
            "alice",
            &owner_key.key_id,
            TeamMemberRecord {
                member_id: "viewer-carol".to_string(),
                display_name: "Carol Viewer".to_string(),
                role: TeamMemberRole::Viewer,
                public_keys: vec![MemberPublicKey {
                    key_id: viewer_key.key_id.clone(),
                    public_key_b64: viewer_key.public_key_b64.clone(),
                    created_at: viewer_key.created_at.clone(),
                }],
            },
        )
        .await
        .expect("add viewer");
        trusted_a
            .advance_with_verified(&[], epoch2)
            .expect("advance epoch 2");
        let root_pin_a = owner_key.public_key_b64.clone();

        let mut cfg = CloudSyncConfig {
            provider: ProviderKind::LocalFolder,
            folder_path: sync_dir.to_string_lossy().into_owned(),
            folder_filename: "vault.json".to_string(),
            device_name: "sre-lead".to_string(),
            ..CloudSyncConfig::default()
        };
        let secrets = ProviderSecrets::default();

        let team_a_rw = TeamVaultConfig {
            vault_id: "sre-prod".to_string(),
            name: "SRE Production".to_string(),
            role: TeamVaultRole::ReadWrite,
            local_member_id: "alice".to_string(),
            local_signing_key_id: Some(owner_key.key_id.clone()),
            pinned_root_owner_pubkey_b64: Some(root_pin_a.clone()),
            categories: TeamSyncCategories::default(),
            ..TeamVaultConfig::default()
        };
        // Even if Viewer spoofs local `role = ReadWrite`, cryptographic manifest check blocks push!
        let team_a_spoofed_viewer = TeamVaultConfig {
            role: TeamVaultRole::ReadWrite,
            local_member_id: "viewer-carol".to_string(),
            local_signing_key_id: Some(viewer_key.key_id.clone()),
            ..team_a_rw.clone()
        };
        let team_a_ro = TeamVaultConfig {
            role: TeamVaultRole::ReadOnly,
            local_member_id: "viewer-carol".to_string(),
            ..team_a_rw.clone()
        };
        let team_b_rw = TeamVaultConfig {
            vault_id: "data-eng".to_string(),
            name: "Data Engineering".to_string(),
            role: TeamVaultRole::ReadWrite,
            ..TeamVaultConfig::default()
        };
        cfg.team_vaults = vec![team_a_rw.clone(), team_b_rw.clone()];

        let team_a_pass = Zeroizing::new("sre-team-shared-key-2026".to_string());
        let team_b_pass = Zeroizing::new("data-team-shared-key-2026".to_string());

        let local_tbl: toml::Table = toml::from_str(
            r#"
[[plugins.settings."pawsh.ssh".hosts]]
id = "prod-bastion"
name = "Prod Bastion"
host = "bastion.prod.corp"
port = 22
username = "sre"
tags = ["core"]

[plugins.settings."pawsh.ssh".hosts.environment]
preset = "production"
label = "PROD"
enabled = true
"#,
        )
        .unwrap();

        let payload = export_team_payload(
            &team_a_rw,
            &local_tbl,
            None,
            Vec::new(),
            "sre-lead".to_string(),
        )
        .expect("export team payload");
        assert_eq!(payload.shared_hosts.len(), 1);
        assert!(payload.environment_tags.contains_key("host:prod-bastion"));

        // 1. Viewer with SPOOFED client ReadWrite flag MUST be cryptographically rejected!
        let prov_a = build_team_provider(&cfg, &secrets, &team_a_ro).unwrap();
        let blocked_viewer = execute_team_push(
            prov_a.as_ref(),
            TeamPushRequest {
                cfg: &cfg,
                team: &team_a_spoofed_viewer,
                team_passphrase: &team_a_pass,
                payload: &payload,
                signing: TeamPushSigningContext {
                    credential_store: &creds,
                    trusted_manifest: &trusted_a,
                    author_member_id: "viewer-carol",
                    author_key_id: &viewer_key.key_id,
                },
                force: false,
                kdf_params: KdfParams::TEST_FAST,
            },
        )
        .await;
        assert!(matches!(
            blocked_viewer,
            Err(TeamSyncError::Signature(
                TeamCryptoError::ViewerPushForbidden { .. }
            ))
        ));
        assert!(prov_a.fetch_envelope().await.unwrap().is_none());

        // 2. Authorized Owner pushes cleanly into isolated namespace `team/sre-prod/vault.json`!
        let pushed = execute_team_push(
            prov_a.as_ref(),
            TeamPushRequest {
                cfg: &cfg,
                team: &team_a_rw,
                team_passphrase: &team_a_pass,
                payload: &payload,
                signing: TeamPushSigningContext {
                    credential_store: &creds,
                    trusted_manifest: &trusted_a,
                    author_member_id: "alice",
                    author_key_id: &owner_key.key_id,
                },
                force: false,
                kdf_params: KdfParams::TEST_FAST,
            },
        )
        .await
        .expect("Owner signed push succeeds");
        assert!(matches!(
            pushed,
            TeamPushOutcome::Pushed { revision: 1, .. }
        ));
        assert!(
            sync_dir
                .join("team")
                .join("sre-prod")
                .join("vault.json")
                .is_file()
        );

        // 3. Team B namespace (`team/data-eng/`) is completely isolated (still empty)!
        let prov_b = build_team_provider(&cfg, &secrets, &team_b_rw).unwrap();
        assert!(prov_b.fetch_envelope().await.unwrap().is_none());

        // 4. Copying Team A's signed envelope into Team B MUST fail vault_id/namespace verification!
        let raw_a =
            std::fs::read(sync_dir.join("team").join("sre-prod").join("vault.json")).unwrap();
        std::fs::create_dir_all(sync_dir.join("team").join("data-eng")).unwrap();
        std::fs::write(
            sync_dir.join("team").join("data-eng").join("vault.json"),
            &raw_a,
        )
        .unwrap();
        let cross_ns = execute_team_pull(
            prov_b.as_ref(),
            TeamPullRequest {
                team: &team_b_rw,
                team_passphrase: &team_a_pass,
                local_config: &toml::Table::new(),
                verify: TeamPullVerifyContext {
                    trusted_manifest: None,
                    pinned_root_owner_pubkey_b64: None,
                    acknowledged_encryption_key_epoch: 1,
                },
                contributors: None,
                credential_store: None,
                enforce_production_kdf: false,
            },
        )
        .await;
        assert!(matches!(
            cross_ns,
            Err(TeamSyncError::Signature(TeamCryptoError::MetadataMismatch(
                _
            )))
        ));
        let _ = team_b_pass;

        // 5. Viewer pulls from Team A cleanly: verified manifest marks team hosts read-only
        //    EVEN IF the local team config had role = ReadWrite!
        let personal_tbl: toml::Table = toml::from_str(
            r#"
[[plugins.settings."pawsh.ssh".hosts]]
id = "my-home-lab"
name = "Home Lab"
host = "192.168.1.50"
port = 22
username = "me"
"#,
        )
        .unwrap();
        let pulled = execute_team_pull(
            prov_a.as_ref(),
            TeamPullRequest {
                team: &team_a_spoofed_viewer,
                team_passphrase: &team_a_pass,
                local_config: &personal_tbl,
                verify: TeamPullVerifyContext {
                    trusted_manifest: None,
                    pinned_root_owner_pubkey_b64: Some(&root_pin_a),
                    acknowledged_encryption_key_epoch: 1,
                },
                contributors: None,
                credential_store: None,
                enforce_production_kdf: false,
            },
        )
        .await
        .expect("Viewer pull succeeds and verifies Ed25519 signature");
        assert!(!pulled.empty);
        assert_eq!(pulled.revision, 1);
        assert_eq!(pulled.synced_items.len(), 1);
        assert!(pulled.synced_items[0].read_only);
        assert_eq!(pulled.synced_items[0].env_tag.as_deref(), Some("PROD"));
        assert_eq!(
            pulled.verified.as_ref().map(|v| v.author_role),
            Some(TeamMemberRole::Owner)
        );

        let merged = pulled.merged_config.expect("merged config");
        let hosts = merged["plugins"]["settings"]["pawsh.ssh"]["hosts"]
            .as_array()
            .unwrap();
        assert_eq!(hosts.len(), 2);
        let team_host = hosts
            .iter()
            .find(|h| h["id"].as_str() == Some("prod-bastion"))
            .expect("team host merged");
        let tags: Vec<&str> = team_host["tags"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(toml::Value::as_str)
            .collect();
        assert!(tags.contains(&"read-only"));
        assert!(tags.contains(&"team:sre-prod"));

        let _ = std::fs::remove_dir_all(&sync_dir);
    }

    #[test]
    fn team_namespace_mapping_isolates_all_four_providers_and_rejects_traversal() {
        use crate::providers::team_namespaced_remote_path;

        assert_eq!(
            team_namespaced_remote_path("vault.json", "sre-prod", ProviderKind::LocalFolder)
                .unwrap(),
            "team/sre-prod/vault.json"
        );
        assert_eq!(
            team_namespaced_remote_path("vault.json", "sre-prod", ProviderKind::S3).unwrap(),
            "team/sre-prod/vault.json"
        );
        assert_eq!(
            team_namespaced_remote_path("vault.json", "sre-prod", ProviderKind::WebDav).unwrap(),
            "team/sre-prod/vault.json"
        );
        assert_eq!(
            team_namespaced_remote_path("vault.json", "sre-prod", ProviderKind::GitHubGist)
                .unwrap(),
            "team--sre-prod--vault.json"
        );

        team_namespace("../escape").unwrap_err();
        team_namespace("a/b").unwrap_err();
        team_namespace("").unwrap_err();
        team_namespaced_remote_path("vault.json", "../escape", ProviderKind::S3).unwrap_err();
    }

    #[tokio::test]
    async fn team_push_and_pull_reject_corrupted_remote_envelope() {
        let sync_dir = std::env::temp_dir().join(format!("pawsh-team-corrupt-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&sync_dir).unwrap();
        let remote_path = sync_dir.join("team-corrupt.enc.json");
        std::fs::write(&remote_path, b"not-json-at-all").unwrap();

        let creds = InMemoryCredentialStore::new();
        let (owner_key, trusted) =
            bootstrap_team_owner_manifest(&creds, "ops-corrupt", "alice", "Alice")
                .await
                .expect("bootstrap");

        let provider = crate::providers::folder::LocalFolderProvider::new(
            &sync_dir.to_string_lossy(),
            "team-corrupt.enc.json",
        )
        .unwrap();
        let cfg = CloudSyncConfig::default();
        let team = TeamVaultConfig {
            vault_id: "ops-corrupt".to_string(),
            name: "Ops Corrupt".to_string(),
            role: TeamVaultRole::ReadWrite,
            local_member_id: "alice".to_string(),
            local_signing_key_id: Some(owner_key.key_id.clone()),
            ..TeamVaultConfig::default()
        };
        let pass = Zeroizing::new("team-corrupt-passphrase-123".to_string());
        let local_tbl: toml::Table = toml::from_str("[terminal]\nfont_size = 14.0\n").unwrap();
        let payload = export_team_payload(&team, &local_tbl, None, Vec::new(), "dev".to_string())
            .expect("export payload");

        let push_err = execute_team_push(
            &provider,
            TeamPushRequest {
                cfg: &cfg,
                team: &team,
                team_passphrase: &pass,
                payload: &payload,
                signing: TeamPushSigningContext {
                    credential_store: &creds,
                    trusted_manifest: &trusted,
                    author_member_id: "alice",
                    author_key_id: &owner_key.key_id,
                },
                force: false,
                kdf_params: KdfParams::TEST_FAST,
            },
        )
        .await
        .err()
        .expect("non-forced team push must reject corrupted remote envelope");
        assert!(matches!(push_err, TeamSyncError::Payload(ref m) if m.contains("corrupted")));

        let pull_err = execute_team_pull(
            &provider,
            TeamPullRequest {
                team: &team,
                team_passphrase: &pass,
                local_config: &local_tbl,
                verify: TeamPullVerifyContext {
                    trusted_manifest: Some(&trusted.current),
                    pinned_root_owner_pubkey_b64: trusted.pinned_root_owner_pubkey_b64.as_deref(),
                    acknowledged_encryption_key_epoch: 1,
                },
                contributors: None,
                credential_store: None,
                enforce_production_kdf: false,
            },
        )
        .await
        .err()
        .expect("team pull must reject corrupted remote envelope");
        assert!(
            matches!(pull_err, TeamSyncError::Payload(ref m) if m.contains("invalid or unsigned team envelope"))
        );

        let _ = std::fs::remove_dir_all(&sync_dir);
    }
}
