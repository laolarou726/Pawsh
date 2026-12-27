//! Opt-in zero-knowledge E2E Encrypted Credential, SSH Key Pair, and Plugin Scope Vault engine.
//!
//! Security invariants:
//! - SSH passwords, key passphrases, and proxy credentials are pulled from and written to
//!   [`pawsh_ssh::credentials::CredentialStore`] strictly in [`Zeroizing`] memory buffers and are
//!   NEVER written unencrypted to disk or sync staging files.
//! - Each scope inside an [`EncryptedVaultBundle`] (`settings`, `ssh_credentials`, `ssh_keys`,
//!   `contributor:<scope_id>`) is encrypted with its own domain-separated HKDF-SHA256 256-bit DEK
//!   derived from the Argon2id master KEK, a unique 96-bit random nonce, and AEAD AAD binding
//!   `(vault_id, namespace, scope, schema_version, revision_id)`.
//! - Decryption authenticates EVERY scope atomically before returning plaintext, so wrong
//!   passphrases or tampered ciphertext/AAD fail cleanly with [`CryptoError::AuthenticationFailed`]
//!   without ever touching or corrupting local credentials or configuration.

use crate::config::CloudSyncConfig;
use crate::crypto::{
    CryptoError, KDF_ARGON2ID, KdfParams, PERSONAL_NAMESPACE, PERSONAL_VAULT_ID,
    VAULT_ENVELOPE_VERSION, VaultAadContext, VaultCipher, VaultEncryptedEnvelope,
    decrypt_vault_envelope_with_kek, derive_vault_master_kek, encrypt_vault_envelope_with_kek,
    generate_random_salt, validate_passphrase, write_private_file_atomic,
};
use crate::payload::{PAYLOAD_SCHEMA_VERSION, SyncPayload};
use crate::personal_scopes::{
    HostsScopePayload, KeybindingsScopePayload, LaunchConfigsScopePayload,
    PERSONAL_HOSTS_SCHEMA_VERSION, PERSONAL_KEYBINDINGS_SCHEMA_VERSION,
    PERSONAL_LAUNCH_CONFIGS_SCHEMA_VERSION, PERSONAL_RUNBOOKS_SCHEMA_VERSION, RunbooksScopePayload,
    SCOPE_HOSTS, SCOPE_KEYBINDINGS, SCOPE_LAUNCH_CONFIGS, SCOPE_RUNBOOKS,
    prepare_history_snapshot_for_export, validate_and_redact_incoming_history,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use jiff::Timestamp;
use pawsh_plugin_api::{HostAction, SyncContributorRegistry};
use pawsh_ssh::credentials::{
    CredentialKey, CredentialKind, CredentialStore, SecretString, VaultCredentialRecord,
    VaultExportOptions, export_vault_credentials, import_vault_credentials,
};
use pawsh_ssh::key_manager::{SshKeyManager, public_key_path_for};
use pawsh_ssh::types::SshProfile;
use ring::digest::{Context as DigestContext, SHA256};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

pub const VAULT_BUNDLE_FORMAT: &str = "pawsh-encrypted-vault-bundle";
pub const VAULT_BUNDLE_VERSION: u32 = 2;
pub const VAULT_CREDENTIALS_SCHEMA_VERSION: u32 = 1;
pub const VAULT_SSH_KEYS_SCHEMA_VERSION: u32 = 1;
pub const VAULT_HISTORY_SCHEMA_VERSION: u32 = pawsh_core::HISTORY_SYNC_SCHEMA_VERSION;

pub const SCOPE_SETTINGS: &str = "settings";
pub const SCOPE_HISTORY: &str = "history";
pub const SCOPE_SSH_CREDENTIALS: &str = "ssh_credentials";
pub const SCOPE_SSH_KEYS: &str = "ssh_keys";
pub const CONTRIBUTOR_SCOPE_PREFIX: &str = "contributor:";

const MAX_SSH_KEY_PAIRS: usize = 32;
const MAX_SSH_KEY_FILE_BYTES: usize = 256 * 1024;

/// Category of an encrypted SSH credential stored in the vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultCredentialKind {
    Password,
    KeyPassphrase,
    ProxyPassword,
}

impl From<CredentialKind> for VaultCredentialKind {
    fn from(kind: CredentialKind) -> Self {
        match kind {
            CredentialKind::Password => Self::Password,
            CredentialKind::KeyPassphrase => Self::KeyPassphrase,
            CredentialKind::ProxyPassword => Self::ProxyPassword,
        }
    }
}

impl From<VaultCredentialKind> for CredentialKind {
    fn from(kind: VaultCredentialKind) -> Self {
        match kind {
            VaultCredentialKind::Password => Self::Password,
            VaultCredentialKind::KeyPassphrase => Self::KeyPassphrase,
            VaultCredentialKind::ProxyPassword => Self::ProxyPassword,
        }
    }
}

/// Zeroizing in-memory representation of an SSH credential synced through the encrypted vault.
///
/// The secret string is wiped on drop and NEVER printed in `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultCredentialItem {
    /// Canonical stable identifier (`CredentialKey::account_key()`).
    pub id: String,
    pub kind: VaultCredentialKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_path: Option<String>,
    /// Sensitive credential value — wiped on drop, encrypted before leaving RAM.
    pub secret: String,
    #[serde(default)]
    pub updated_at: String,
}

impl Zeroize for VaultCredentialItem {
    fn zeroize(&mut self) {
        self.secret.zeroize();
    }
}

impl Drop for VaultCredentialItem {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for VaultCredentialItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultCredentialItem")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("label", &self.label)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("key_path", &self.key_path)
            .field("secret", &"[REDACTED]")
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

impl VaultCredentialItem {
    pub fn from_record(rec: VaultCredentialRecord, updated_at: String) -> Self {
        let label = rec
            .to_credential_key()
            .map_or_else(|| rec.account_key.clone(), |k| k.display_label());
        Self {
            id: rec.account_key,
            kind: VaultCredentialKind::from(rec.kind),
            label,
            host: rec.host,
            port: rec.port,
            username: rec.username,
            key_path: rec.key_path.map(|p| p.to_string_lossy().into_owned()),
            secret: rec.secret.expose().to_string(),
            updated_at,
        }
    }

    pub fn to_record(&self) -> VaultCredentialRecord {
        VaultCredentialRecord {
            account_key: self.id.clone(),
            kind: CredentialKind::from(self.kind),
            host: self.host.clone(),
            port: self.port,
            username: self.username.clone(),
            key_path: self.key_path.as_deref().map(PathBuf::from),
            secret: SecretString::new(self.secret.as_str()),
        }
    }
}

/// Zeroizing in-memory representation of an opt-in synced SSH private/public key pair.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultSshKeyPair {
    /// Stable safe key filename (e.g. `"id_ed25519"`).
    pub id: String,
    pub filename: String,
    #[serde(default)]
    pub algorithm: String,
    #[serde(default)]
    pub fingerprint_sha256: String,
    #[serde(default)]
    pub public_key_openssh: String,
    /// Sensitive OpenSSH private key PEM text — wiped on drop, encrypted before leaving RAM.
    pub private_key_pem: String,
    #[serde(default)]
    pub is_passphrase_encrypted: bool,
    #[serde(default)]
    pub updated_at: String,
}

impl Zeroize for VaultSshKeyPair {
    fn zeroize(&mut self) {
        self.private_key_pem.zeroize();
    }
}

impl Drop for VaultSshKeyPair {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for VaultSshKeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultSshKeyPair")
            .field("id", &self.id)
            .field("filename", &self.filename)
            .field("algorithm", &self.algorithm)
            .field("fingerprint_sha256", &self.fingerprint_sha256)
            .field("public_key_openssh", &self.public_key_openssh)
            .field("private_key_pem", &"[REDACTED]")
            .field("is_passphrase_encrypted", &self.is_passphrase_encrypted)
            .finish_non_exhaustive()
    }
}

/// Decrypted external plugin `SyncContributor` payload (e.g. `"snippets"`, `"triggers"`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultContributorScopeData {
    pub scope_id: String,
    pub owner_plugin_id: String,
    pub label: String,
    #[serde(default)]
    pub sensitive: bool,
    pub schema_version: u32,
    /// UTF-8 JSON/TOML payload exported by the plugin's [`pawsh_plugin_api::SyncContributor`].
    pub payload_utf8: String,
}

impl Zeroize for VaultContributorScopeData {
    fn zeroize(&mut self) {
        if self.sensitive {
            self.payload_utf8.zeroize();
        }
    }
}

impl Drop for VaultContributorScopeData {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for VaultContributorScopeData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultContributorScopeData")
            .field("scope_id", &self.scope_id)
            .field("owner_plugin_id", &self.owner_plugin_id)
            .field("sensitive", &self.sensitive)
            .field("schema_version", &self.schema_version)
            .field(
                "payload_utf8",
                &if self.sensitive {
                    "[REDACTED]"
                } else {
                    self.payload_utf8.as_str()
                },
            )
            .finish_non_exhaustive()
    }
}

/// Decrypted contents of an opt-in Encrypted Vault bundle.
#[derive(Clone, Default, PartialEq)]
pub struct DecryptedVaultBundle {
    pub vault_id: String,
    pub namespace: String,
    pub revision: u64,
    pub revision_id: String,
    pub device_id: String,
    pub device_name: String,
    pub updated_at: String,
    pub settings: Option<SyncPayload>,
    pub hosts: Option<HostsScopePayload>,
    pub keybindings: Option<KeybindingsScopePayload>,
    pub launch_configs: Option<LaunchConfigsScopePayload>,
    pub runbooks: Option<RunbooksScopePayload>,
    pub history: Option<pawsh_core::HistorySyncSnapshot>,
    pub credentials: Vec<VaultCredentialItem>,
    pub ssh_keys: Vec<VaultSshKeyPair>,
    pub contributors: BTreeMap<String, VaultContributorScopeData>,
}

impl Zeroize for DecryptedVaultBundle {
    fn zeroize(&mut self) {
        self.hosts = None;
        self.keybindings = None;
        self.launch_configs = None;
        self.runbooks = None;
        self.history = None;
        for c in &mut self.credentials {
            c.zeroize();
        }
        self.credentials.clear();
        for k in &mut self.ssh_keys {
            k.zeroize();
        }
        self.ssh_keys.clear();
        for contrib in self.contributors.values_mut() {
            contrib.zeroize();
        }
        self.contributors.clear();
    }
}

impl Drop for DecryptedVaultBundle {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for DecryptedVaultBundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecryptedVaultBundle")
            .field("vault_id", &self.vault_id)
            .field("namespace", &self.namespace)
            .field("revision", &self.revision)
            .field("revision_id", &self.revision_id)
            .field("has_settings", &self.settings.is_some())
            .field(
                "hosts_count",
                &self.hosts.as_ref().map_or(0, |h| h.hosts.len()),
            )
            .field(
                "keybindings_count",
                &self.keybindings.as_ref().map_or(0, |k| k.keybindings.len()),
            )
            .field(
                "launch_configs_count",
                &self.launch_configs.as_ref().map_or(0, |l| l.configs.len()),
            )
            .field("has_runbooks", &self.runbooks.is_some())
            .field(
                "history_records_count",
                &self.history.as_ref().map_or(0, |h| h.records.len()),
            )
            .field("credentials_count", &self.credentials.len())
            .field("ssh_keys_count", &self.ssh_keys.len())
            .field("contributors_count", &self.contributors.len())
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
struct HistoryScopePayload {
    schema_version: u32,
    snapshot: pawsh_core::HistorySyncSnapshot,
}

#[derive(Serialize, Deserialize)]
struct CredentialsScopePayload {
    schema_version: u32,
    items: Vec<VaultCredentialItem>,
}

#[derive(Serialize, Deserialize)]
struct SshKeysScopePayload {
    schema_version: u32,
    keys: Vec<VaultSshKeyPair>,
}

/// Zero-knowledge multi-scope encrypted vault bundle uploaded to remote storage.
///
/// Uses a single Argon2id master KEK derivation per bundle with independent HKDF-SHA256
/// domain-separated 256-bit DEKs, unique 96-bit random nonces, and strict AAD binding per scope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedVaultBundle {
    pub format: String,
    pub version: u32,
    pub vault_id: String,
    pub namespace: String,
    pub revision: u64,
    pub revision_id: String,
    pub kdf: String,
    pub kdf_params: KdfParams,
    pub salt_b64: String,
    pub cipher: VaultCipher,
    pub device_id: String,
    pub device_name: String,
    pub updated_at: String,
    pub scopes: Vec<String>,
    pub encrypted_scopes: BTreeMap<String, VaultEncryptedEnvelope>,
}

impl EncryptedVaultBundle {
    /// Computes a deterministic SHA-256 fingerprint across all encrypted scope envelopes for
    /// zero-knowledge conflict detection without decrypting.
    #[must_use]
    pub fn bundle_hash(&self) -> String {
        let mut ctx = DigestContext::new(&SHA256);
        ctx.update(b"pawsh-vault-bundle-hash-v2\0");
        ctx.update(self.vault_id.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.namespace.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.revision_id.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.salt_b64.as_bytes());
        ctx.update(b"\0");
        for (scope_key, env) in &self.encrypted_scopes {
            ctx.update(scope_key.as_bytes());
            ctx.update(b":");
            ctx.update(env.envelope_hash().as_bytes());
            ctx.update(b"\0");
        }
        hex::encode(ctx.finish().as_ref())
    }
}

/// Metadata required to seal an [`EncryptedVaultBundle`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultBundleSealMeta {
    pub vault_id: String,
    pub namespace: String,
    pub revision: u64,
    pub revision_id: String,
    pub device_id: String,
    pub device_name: String,
    pub updated_at: String,
    pub cipher: VaultCipher,
    pub kdf_params: KdfParams,
}

impl VaultBundleSealMeta {
    pub fn personal(
        device_id: String,
        device_name: String,
        revision: u64,
        cipher: VaultCipher,
        kdf_params: KdfParams,
    ) -> Self {
        Self {
            vault_id: PERSONAL_VAULT_ID.to_string(),
            namespace: PERSONAL_NAMESPACE.to_string(),
            revision,
            revision_id: Uuid::new_v4().to_string(),
            device_id,
            device_name,
            updated_at: Timestamp::now().to_string(),
            cipher,
            kdf_params,
        }
    }
}

/// Plaintext inputs passed into [`seal_vault_bundle`].
pub struct VaultBundleInput<'a> {
    pub settings: Option<&'a SyncPayload>,
    pub hosts: Option<&'a HostsScopePayload>,
    pub keybindings: Option<&'a KeybindingsScopePayload>,
    pub launch_configs: Option<&'a LaunchConfigsScopePayload>,
    pub runbooks: Option<&'a RunbooksScopePayload>,
    pub history: Option<&'a pawsh_core::HistorySyncSnapshot>,
    pub credentials: &'a [VaultCredentialItem],
    pub ssh_keys: &'a [VaultSshKeyPair],
    pub contributors: &'a BTreeMap<String, VaultContributorScopeData>,
}

/// Encrypts settings, credentials, SSH keys, and registered `SyncContributor` scopes into a
/// zero-knowledge [`EncryptedVaultBundle`] where every scope receives its own domain-separated
/// HKDF-SHA256 DEK, fresh 96-bit nonce, and canonical AAD.
pub fn seal_vault_bundle(
    input: &VaultBundleInput<'_>,
    passphrase: &str,
    meta: VaultBundleSealMeta,
) -> Result<EncryptedVaultBundle, CryptoError> {
    validate_passphrase(passphrase)?;
    let salt = generate_random_salt()?;
    let master_kek = derive_vault_master_kek(passphrase, &salt, meta.kdf_params)?;

    let mut encrypted_scopes = BTreeMap::new();
    let mut scope_names = Vec::new();

    if let Some(settings) = input.settings {
        let plain = Zeroizing::new(
            serde_json::to_vec(settings).map_err(|_| CryptoError::EncryptionFailed)?,
        );
        let ctx = VaultAadContext {
            vault_id: meta.vault_id.clone(),
            namespace: meta.namespace.clone(),
            scope: SCOPE_SETTINGS.to_string(),
            schema_version: PAYLOAD_SCHEMA_VERSION,
            revision_id: meta.revision_id.clone(),
            revision: meta.revision,
            device_id: meta.device_id.clone(),
            device_name: meta.device_name.clone(),
            updated_at: meta.updated_at.clone(),
        };
        let env = encrypt_vault_envelope_with_kek(
            &plain,
            &master_kek,
            &salt,
            meta.kdf_params,
            ctx,
            meta.cipher,
        )?;
        encrypted_scopes.insert(SCOPE_SETTINGS.to_string(), env);
        scope_names.push(SCOPE_SETTINGS.to_string());
    }

    if let Some(hosts_payload) = input.hosts {
        hosts_payload
            .validate()
            .map_err(|_| CryptoError::EncryptionFailed)?;
        let plain = Zeroizing::new(
            serde_json::to_vec(hosts_payload).map_err(|_| CryptoError::EncryptionFailed)?,
        );
        let ctx = VaultAadContext {
            vault_id: meta.vault_id.clone(),
            namespace: meta.namespace.clone(),
            scope: SCOPE_HOSTS.to_string(),
            schema_version: PERSONAL_HOSTS_SCHEMA_VERSION,
            revision_id: meta.revision_id.clone(),
            revision: meta.revision,
            device_id: meta.device_id.clone(),
            device_name: meta.device_name.clone(),
            updated_at: meta.updated_at.clone(),
        };
        let env = encrypt_vault_envelope_with_kek(
            &plain,
            &master_kek,
            &salt,
            meta.kdf_params,
            ctx,
            meta.cipher,
        )?;
        encrypted_scopes.insert(SCOPE_HOSTS.to_string(), env);
        scope_names.push(SCOPE_HOSTS.to_string());
    }

    if let Some(kb_payload) = input.keybindings {
        kb_payload
            .validate()
            .map_err(|_| CryptoError::EncryptionFailed)?;
        let plain = Zeroizing::new(
            serde_json::to_vec(kb_payload).map_err(|_| CryptoError::EncryptionFailed)?,
        );
        let ctx = VaultAadContext {
            vault_id: meta.vault_id.clone(),
            namespace: meta.namespace.clone(),
            scope: SCOPE_KEYBINDINGS.to_string(),
            schema_version: PERSONAL_KEYBINDINGS_SCHEMA_VERSION,
            revision_id: meta.revision_id.clone(),
            revision: meta.revision,
            device_id: meta.device_id.clone(),
            device_name: meta.device_name.clone(),
            updated_at: meta.updated_at.clone(),
        };
        let env = encrypt_vault_envelope_with_kek(
            &plain,
            &master_kek,
            &salt,
            meta.kdf_params,
            ctx,
            meta.cipher,
        )?;
        encrypted_scopes.insert(SCOPE_KEYBINDINGS.to_string(), env);
        scope_names.push(SCOPE_KEYBINDINGS.to_string());
    }

    if let Some(lc_payload) = input.launch_configs {
        lc_payload
            .validate()
            .map_err(|_| CryptoError::EncryptionFailed)?;
        let plain = Zeroizing::new(
            serde_json::to_vec(lc_payload).map_err(|_| CryptoError::EncryptionFailed)?,
        );
        let ctx = VaultAadContext {
            vault_id: meta.vault_id.clone(),
            namespace: meta.namespace.clone(),
            scope: SCOPE_LAUNCH_CONFIGS.to_string(),
            schema_version: PERSONAL_LAUNCH_CONFIGS_SCHEMA_VERSION,
            revision_id: meta.revision_id.clone(),
            revision: meta.revision,
            device_id: meta.device_id.clone(),
            device_name: meta.device_name.clone(),
            updated_at: meta.updated_at.clone(),
        };
        let env = encrypt_vault_envelope_with_kek(
            &plain,
            &master_kek,
            &salt,
            meta.kdf_params,
            ctx,
            meta.cipher,
        )?;
        encrypted_scopes.insert(SCOPE_LAUNCH_CONFIGS.to_string(), env);
        scope_names.push(SCOPE_LAUNCH_CONFIGS.to_string());
    }

    if let Some(rb_payload) = input.runbooks {
        rb_payload
            .validate()
            .map_err(|_| CryptoError::EncryptionFailed)?;
        let plain = Zeroizing::new(
            serde_json::to_vec(rb_payload).map_err(|_| CryptoError::EncryptionFailed)?,
        );
        let ctx = VaultAadContext {
            vault_id: meta.vault_id.clone(),
            namespace: meta.namespace.clone(),
            scope: SCOPE_RUNBOOKS.to_string(),
            schema_version: PERSONAL_RUNBOOKS_SCHEMA_VERSION,
            revision_id: meta.revision_id.clone(),
            revision: meta.revision,
            device_id: meta.device_id.clone(),
            device_name: meta.device_name.clone(),
            updated_at: meta.updated_at.clone(),
        };
        let env = encrypt_vault_envelope_with_kek(
            &plain,
            &master_kek,
            &salt,
            meta.kdf_params,
            ctx,
            meta.cipher,
        )?;
        encrypted_scopes.insert(SCOPE_RUNBOOKS.to_string(), env);
        scope_names.push(SCOPE_RUNBOOKS.to_string());
    }

    if let Some(history_snapshot) = input.history {
        // Defense-in-depth: re-run mandatory P1.5 secret redaction & size capping before encryption.
        let sanitized = prepare_history_snapshot_for_export(history_snapshot.clone())
            .map_err(|_| CryptoError::EncryptionFailed)?;
        let history_payload = HistoryScopePayload {
            schema_version: VAULT_HISTORY_SCHEMA_VERSION,
            snapshot: sanitized,
        };
        let plain = Zeroizing::new(
            serde_json::to_vec(&history_payload).map_err(|_| CryptoError::EncryptionFailed)?,
        );
        let ctx = VaultAadContext {
            vault_id: meta.vault_id.clone(),
            namespace: meta.namespace.clone(),
            scope: SCOPE_HISTORY.to_string(),
            schema_version: VAULT_HISTORY_SCHEMA_VERSION,
            revision_id: meta.revision_id.clone(),
            revision: meta.revision,
            device_id: meta.device_id.clone(),
            device_name: meta.device_name.clone(),
            updated_at: meta.updated_at.clone(),
        };
        let env = encrypt_vault_envelope_with_kek(
            &plain,
            &master_kek,
            &salt,
            meta.kdf_params,
            ctx,
            meta.cipher,
        )?;
        encrypted_scopes.insert(SCOPE_HISTORY.to_string(), env);
        scope_names.push(SCOPE_HISTORY.to_string());
    }

    if !input.credentials.is_empty() {
        let creds_payload = CredentialsScopePayload {
            schema_version: VAULT_CREDENTIALS_SCHEMA_VERSION,
            items: input.credentials.to_vec(),
        };
        let plain = Zeroizing::new(
            serde_json::to_vec(&creds_payload).map_err(|_| CryptoError::EncryptionFailed)?,
        );
        let ctx = VaultAadContext {
            vault_id: meta.vault_id.clone(),
            namespace: meta.namespace.clone(),
            scope: SCOPE_SSH_CREDENTIALS.to_string(),
            schema_version: VAULT_CREDENTIALS_SCHEMA_VERSION,
            revision_id: meta.revision_id.clone(),
            revision: meta.revision,
            device_id: meta.device_id.clone(),
            device_name: meta.device_name.clone(),
            updated_at: meta.updated_at.clone(),
        };
        let env = encrypt_vault_envelope_with_kek(
            &plain,
            &master_kek,
            &salt,
            meta.kdf_params,
            ctx,
            meta.cipher,
        )?;
        encrypted_scopes.insert(SCOPE_SSH_CREDENTIALS.to_string(), env);
        scope_names.push(SCOPE_SSH_CREDENTIALS.to_string());
    }

    if !input.ssh_keys.is_empty() {
        let keys_payload = SshKeysScopePayload {
            schema_version: VAULT_SSH_KEYS_SCHEMA_VERSION,
            keys: input.ssh_keys.to_vec(),
        };
        let plain = Zeroizing::new(
            serde_json::to_vec(&keys_payload).map_err(|_| CryptoError::EncryptionFailed)?,
        );
        let ctx = VaultAadContext {
            vault_id: meta.vault_id.clone(),
            namespace: meta.namespace.clone(),
            scope: SCOPE_SSH_KEYS.to_string(),
            schema_version: VAULT_SSH_KEYS_SCHEMA_VERSION,
            revision_id: meta.revision_id.clone(),
            revision: meta.revision,
            device_id: meta.device_id.clone(),
            device_name: meta.device_name.clone(),
            updated_at: meta.updated_at.clone(),
        };
        let env = encrypt_vault_envelope_with_kek(
            &plain,
            &master_kek,
            &salt,
            meta.kdf_params,
            ctx,
            meta.cipher,
        )?;
        encrypted_scopes.insert(SCOPE_SSH_KEYS.to_string(), env);
        scope_names.push(SCOPE_SSH_KEYS.to_string());
    }

    for (scope_id, contrib) in input.contributors {
        let full_scope = format!("{CONTRIBUTOR_SCOPE_PREFIX}{scope_id}");
        let plain =
            Zeroizing::new(serde_json::to_vec(contrib).map_err(|_| CryptoError::EncryptionFailed)?);
        let ctx = VaultAadContext {
            vault_id: meta.vault_id.clone(),
            namespace: meta.namespace.clone(),
            scope: full_scope.clone(),
            schema_version: contrib.schema_version,
            revision_id: meta.revision_id.clone(),
            revision: meta.revision,
            device_id: meta.device_id.clone(),
            device_name: meta.device_name.clone(),
            updated_at: meta.updated_at.clone(),
        };
        let env = encrypt_vault_envelope_with_kek(
            &plain,
            &master_kek,
            &salt,
            meta.kdf_params,
            ctx,
            meta.cipher,
        )?;
        encrypted_scopes.insert(full_scope.clone(), env);
        scope_names.push(full_scope);
    }

    Ok(EncryptedVaultBundle {
        format: VAULT_BUNDLE_FORMAT.to_string(),
        version: VAULT_BUNDLE_VERSION,
        vault_id: meta.vault_id,
        namespace: meta.namespace,
        revision: meta.revision,
        revision_id: meta.revision_id,
        kdf: KDF_ARGON2ID.to_string(),
        kdf_params: meta.kdf_params,
        salt_b64: BASE64.encode(salt),
        cipher: meta.cipher,
        device_id: meta.device_id,
        device_name: meta.device_name,
        updated_at: meta.updated_at,
        scopes: scope_names,
        encrypted_scopes,
    })
}

/// Atomically authenticates and decrypts EVERY scope inside an [`EncryptedVaultBundle`].
///
/// If the passphrase is wrong or ANY scope envelope or header field is tampered, returns
/// `Err(CryptoError::AuthenticationFailed(_))` without returning partial plaintext.
pub fn open_vault_bundle(
    bundle: &EncryptedVaultBundle,
    passphrase: &str,
    expected_vault_id: Option<&str>,
    expected_namespace: Option<&str>,
    enforce_production_kdf: bool,
) -> Result<DecryptedVaultBundle, CryptoError> {
    if bundle.format != VAULT_BUNDLE_FORMAT {
        return Err(CryptoError::UnsupportedFormat(bundle.format.clone()));
    }
    if bundle.version != VAULT_BUNDLE_VERSION {
        return Err(CryptoError::UnsupportedVersion(bundle.version));
    }
    if bundle.kdf != KDF_ARGON2ID {
        return Err(CryptoError::UnsupportedKdf(bundle.kdf.clone()));
    }
    if enforce_production_kdf {
        bundle.kdf_params.validate()?;
    }
    if let Some(exp) = expected_vault_id
        && bundle.vault_id != exp
    {
        return Err(CryptoError::AuthenticationFailed(format!(
            "vault_id mismatch (expected '{exp}', got '{}')",
            bundle.vault_id
        )));
    }
    if let Some(exp) = expected_namespace
        && bundle.namespace != exp
    {
        return Err(CryptoError::AuthenticationFailed(format!(
            "namespace mismatch (expected '{exp}', got '{}')",
            bundle.namespace
        )));
    }

    let salt_vec = BASE64
        .decode(&bundle.salt_b64)
        .map_err(|_| CryptoError::InvalidEncoding)?;
    let salt: [u8; 16] = salt_vec
        .try_into()
        .map_err(|_| CryptoError::InvalidEncoding)?;

    let master_kek = derive_vault_master_kek(passphrase, &salt, bundle.kdf_params)?;

    let mut out = DecryptedVaultBundle {
        vault_id: bundle.vault_id.clone(),
        namespace: bundle.namespace.clone(),
        revision: bundle.revision,
        revision_id: bundle.revision_id.clone(),
        device_id: bundle.device_id.clone(),
        device_name: bundle.device_name.clone(),
        updated_at: bundle.updated_at.clone(),
        settings: None,
        hosts: None,
        keybindings: None,
        launch_configs: None,
        runbooks: None,
        history: None,
        credentials: Vec::new(),
        ssh_keys: Vec::new(),
        contributors: BTreeMap::new(),
    };

    for (scope_key, env) in &bundle.encrypted_scopes {
        if env.envelope_version != VAULT_ENVELOPE_VERSION {
            return Err(CryptoError::UnsupportedVersion(env.envelope_version));
        }
        if env.revision_id != bundle.revision_id {
            return Err(CryptoError::AuthenticationFailed(
                "scope revision_id mismatch with bundle header".to_string(),
            ));
        }
        let plain = decrypt_vault_envelope_with_kek(
            env,
            &master_kek,
            &salt,
            Some(&bundle.vault_id),
            Some(&bundle.namespace),
            Some(scope_key),
            enforce_production_kdf,
        )?;

        if scope_key == SCOPE_SETTINGS {
            let parsed: SyncPayload = serde_json::from_slice(&plain).map_err(|_| {
                CryptoError::AuthenticationFailed("corrupted settings payload".to_string())
            })?;
            out.settings = Some(parsed);
        } else if scope_key == SCOPE_HOSTS {
            let parsed: HostsScopePayload = serde_json::from_slice(&plain).map_err(|_| {
                CryptoError::AuthenticationFailed("corrupted hosts payload".to_string())
            })?;
            parsed.validate().map_err(|err| {
                CryptoError::AuthenticationFailed(format!("corrupted hosts payload: {err}"))
            })?;
            out.hosts = Some(parsed);
        } else if scope_key == SCOPE_KEYBINDINGS {
            let parsed: KeybindingsScopePayload = serde_json::from_slice(&plain).map_err(|_| {
                CryptoError::AuthenticationFailed("corrupted keybindings payload".to_string())
            })?;
            parsed.validate().map_err(|err| {
                CryptoError::AuthenticationFailed(format!("corrupted keybindings payload: {err}"))
            })?;
            out.keybindings = Some(parsed);
        } else if scope_key == SCOPE_LAUNCH_CONFIGS {
            let parsed: LaunchConfigsScopePayload =
                serde_json::from_slice(&plain).map_err(|_| {
                    CryptoError::AuthenticationFailed(
                        "corrupted launch_configs payload".to_string(),
                    )
                })?;
            parsed.validate().map_err(|err| {
                CryptoError::AuthenticationFailed(format!(
                    "corrupted launch_configs payload: {err}"
                ))
            })?;
            out.launch_configs = Some(parsed);
        } else if scope_key == SCOPE_RUNBOOKS {
            let parsed: RunbooksScopePayload = serde_json::from_slice(&plain).map_err(|_| {
                CryptoError::AuthenticationFailed("corrupted runbooks payload".to_string())
            })?;
            parsed.validate().map_err(|err| {
                CryptoError::AuthenticationFailed(format!("corrupted runbooks payload: {err}"))
            })?;
            out.runbooks = Some(parsed);
        } else if scope_key == SCOPE_HISTORY {
            let parsed: HistoryScopePayload = serde_json::from_slice(&plain).map_err(|_| {
                CryptoError::AuthenticationFailed("corrupted history payload".to_string())
            })?;
            if parsed.schema_version != VAULT_HISTORY_SCHEMA_VERSION {
                return Err(CryptoError::UnsupportedVersion(parsed.schema_version));
            }
            let validated = validate_and_redact_incoming_history(parsed.snapshot, plain.len())
                .map_err(CryptoError::AuthenticationFailed)?;
            out.history = Some(validated);
        } else if scope_key == SCOPE_SSH_CREDENTIALS {
            let parsed: CredentialsScopePayload = serde_json::from_slice(&plain).map_err(|_| {
                CryptoError::AuthenticationFailed("corrupted credentials payload".to_string())
            })?;
            if parsed.schema_version != VAULT_CREDENTIALS_SCHEMA_VERSION {
                return Err(CryptoError::UnsupportedVersion(parsed.schema_version));
            }
            out.credentials = parsed.items;
        } else if scope_key == SCOPE_SSH_KEYS {
            let parsed: SshKeysScopePayload = serde_json::from_slice(&plain).map_err(|_| {
                CryptoError::AuthenticationFailed("corrupted SSH keys payload".to_string())
            })?;
            if parsed.schema_version != VAULT_SSH_KEYS_SCHEMA_VERSION {
                return Err(CryptoError::UnsupportedVersion(parsed.schema_version));
            }
            out.ssh_keys = parsed.keys;
        } else if let Some(contrib_id) = scope_key.strip_prefix(CONTRIBUTOR_SCOPE_PREFIX) {
            let parsed: VaultContributorScopeData =
                serde_json::from_slice(&plain).map_err(|_| {
                    CryptoError::AuthenticationFailed(format!(
                        "corrupted contributor '{contrib_id}' payload"
                    ))
                })?;
            out.contributors.insert(contrib_id.to_string(), parsed);
        }
    }

    Ok(out)
}

/// Extracts all candidate [`CredentialKey`]s (host passwords, key passphrases, proxy passwords)
/// referenced by `[plugins.settings."pawsh.ssh".hosts]` in `config_table`.
pub fn collect_ssh_credential_keys_from_config(config_table: &toml::Table) -> Vec<CredentialKey> {
    let mut keys = Vec::new();
    let Some(hosts_val) = config_table
        .get("plugins")
        .and_then(toml::Value::as_table)
        .and_then(|p| p.get("settings"))
        .and_then(toml::Value::as_table)
        .and_then(|s| s.get("pawsh.ssh"))
        .and_then(toml::Value::as_table)
        .and_then(|ssh| ssh.get("hosts"))
        .and_then(toml::Value::as_array)
    else {
        return keys;
    };

    for host_val in hosts_val {
        let Ok(profile) = host_val.clone().try_into::<SshProfile>() else {
            continue;
        };
        if !profile.host.trim().is_empty() && !profile.username.trim().is_empty() {
            keys.push(CredentialKey::password(
                &profile.host,
                profile.port,
                &profile.username,
            ));
        }
        if let Some(ref id_file) = profile.identity_file {
            keys.push(CredentialKey::key_passphrase(id_file));
        }
        for extra_id in &profile.identity_files {
            keys.push(CredentialKey::key_passphrase(extra_id));
        }
        if let pawsh_ssh::types::SshAuthMethod::PrivateKey { ref path, .. } = profile.auth {
            keys.push(CredentialKey::key_passphrase(path));
        }
        if let Some(ref proxy) = profile.proxy
            && proxy.auth_required
            && let Some(ref proxy_user) = proxy.username
            && !proxy.host.trim().is_empty()
            && !proxy_user.trim().is_empty()
        {
            keys.push(CredentialKey::proxy_password(
                &proxy.host,
                proxy.port,
                proxy_user,
            ));
        }
    }

    keys
}

/// Exports SSH passwords, key passphrases, and proxy passwords from `store` strictly into
/// zeroizing memory buffers (never touching disk).
pub async fn export_ssh_credentials_in_memory(
    store: &dyn CredentialStore,
    config_table: &toml::Table,
    extra_keys: &[CredentialKey],
    require_user_verification: bool,
) -> Result<Vec<VaultCredentialItem>, String> {
    let mut keys = collect_ssh_credential_keys_from_config(config_table);
    keys.extend_from_slice(extra_keys);
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let opts = VaultExportOptions {
        require_user_verification,
        skip_missing: true,
    };
    let records = export_vault_credentials(store, &keys, &opts)
        .await
        .map_err(|e| format!("failed to export SSH credentials from OS vault: {e}"))?;
    let now = Timestamp::now().to_string();
    Ok(records
        .into_iter()
        .map(|rec| VaultCredentialItem::from_record(rec, now.clone()))
        .collect())
}

/// Imports decrypted [`VaultCredentialItem`]s directly into `store` in memory without staging
/// any plaintext files on disk.
pub async fn import_ssh_credentials_in_memory(
    store: &dyn CredentialStore,
    items: &[VaultCredentialItem],
    overwrite_existing: bool,
) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }
    let records: Vec<VaultCredentialRecord> =
        items.iter().map(VaultCredentialItem::to_record).collect();
    let report = import_vault_credentials(store, &records, overwrite_existing)
        .await
        .map_err(|e| format!("failed to import SSH credentials into OS vault: {e}"))?;
    if !report.failed.is_empty() {
        let details = report
            .failed
            .iter()
            .map(|(k, err)| format!("{k}: {err}"))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!("some credentials failed to import: {details}"));
    }
    Ok(report.imported)
}

/// Validates that an SSH key filename is safe for writing under `~/.ssh/` (no traversal,
/// subdirectories, hidden dot-files, or control characters).
#[must_use]
pub fn is_safe_ssh_key_filename(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 128
        || name.starts_with('.')
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pub"))
    {
        return false;
    }
    name.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Returns the default user `~/.ssh` directory if resolvable.
pub fn default_ssh_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".ssh"))
}

/// Exports opted-in SSH private/public key pairs from `ssh_dir` strictly into zeroizing buffers.
pub fn export_ssh_key_pairs(ssh_dir: &Path, config_table: &toml::Table) -> Vec<VaultSshKeyPair> {
    if !ssh_dir.is_dir() {
        return Vec::new();
    }

    // Collect filenames referenced by saved SSH profiles plus conventional key files in `ssh_dir`.
    let mut candidate_names = HashSet::new();
    for key in collect_ssh_credential_keys_from_config(config_table) {
        if let CredentialKey::KeyPassphrase { key_path } = key
            && let Some(fname) = key_path.file_name().and_then(|n| n.to_str())
            && is_safe_ssh_key_filename(fname)
        {
            candidate_names.insert(fname.to_string());
        }
    }
    if let Ok(entries) = std::fs::read_dir(ssh_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if let Some(fname) = path.file_name().and_then(|n| n.to_str())
                && is_safe_ssh_key_filename(fname)
                && fname.starts_with("id_")
            {
                candidate_names.insert(fname.to_string());
            }
        }
    }

    let mut sorted_names: Vec<String> = candidate_names.into_iter().collect();
    sorted_names.sort();

    let now = Timestamp::now().to_string();
    let mut out = Vec::new();
    for fname in sorted_names.into_iter().take(MAX_SSH_KEY_PAIRS) {
        let priv_path = ssh_dir.join(&fname);
        let Ok(meta) = std::fs::metadata(&priv_path) else {
            continue;
        };
        if !meta.is_file()
            || usize::try_from(meta.len()).unwrap_or(usize::MAX) > MAX_SSH_KEY_FILE_BYTES
        {
            continue;
        }
        let Ok(priv_text) = std::fs::read_to_string(&priv_path) else {
            continue;
        };
        if !priv_text.contains("PRIVATE KEY-----") {
            continue;
        }
        let inspected = SshKeyManager::inspect_private_key_file(&priv_path).ok();
        let pub_path = public_key_path_for(&priv_path);
        let pub_text = std::fs::read_to_string(&pub_path)
            .ok()
            .filter(|s| s.len() <= MAX_SSH_KEY_FILE_BYTES)
            .or_else(|| {
                inspected
                    .as_ref()
                    .map(|i| i.public_key.openssh_public_key.clone())
            })
            .unwrap_or_default();

        let (algorithm, fingerprint_sha256, is_encrypted) = match inspected {
            Some(info) => (
                info.public_key.algorithm,
                info.public_key.fingerprint_sha256,
                info.is_encrypted,
            ),
            None => (
                "openssh-private-key".to_string(),
                String::new(),
                priv_text.contains("ENCRYPTED") || priv_text.contains("bcrypt"),
            ),
        };

        out.push(VaultSshKeyPair {
            id: fname.clone(),
            filename: fname,
            algorithm,
            fingerprint_sha256,
            public_key_openssh: pub_text.trim().to_string(),
            private_key_pem: priv_text,
            is_passphrase_encrypted: is_encrypted,
            updated_at: now.clone(),
        });
    }

    out
}

/// Atomically writes decrypted SSH private (`0600` on Unix) and public key files into `ssh_dir`,
/// strictly validating filenames against directory traversal.
pub fn import_ssh_key_pairs(
    ssh_dir: &Path,
    keys: &[VaultSshKeyPair],
    overwrite_existing: bool,
) -> Result<usize, String> {
    if keys.is_empty() {
        return Ok(0);
    }
    std::fs::create_dir_all(ssh_dir)
        .map_err(|e| format!("failed to create SSH key directory: {e}"))?;
    let mut imported = 0usize;
    for key in keys.iter().take(MAX_SSH_KEY_PAIRS) {
        if !is_safe_ssh_key_filename(&key.filename) {
            return Err(format!(
                "rejected unsafe SSH key filename '{}'",
                key.filename
            ));
        }
        if key.private_key_pem.len() > MAX_SSH_KEY_FILE_BYTES
            || !key.private_key_pem.contains("PRIVATE KEY-----")
        {
            return Err(format!(
                "invalid SSH private key content for '{}'",
                key.filename
            ));
        }
        let priv_path = ssh_dir.join(&key.filename);
        if !overwrite_existing && priv_path.exists() {
            continue;
        }
        write_private_file_atomic(&priv_path, key.private_key_pem.as_bytes())
            .map_err(|e| format!("failed to write SSH private key '{}': {e}", key.filename))?;
        if !key.public_key_openssh.trim().is_empty() {
            let pub_path = public_key_path_for(&priv_path);
            let mut pub_bytes = key.public_key_openssh.trim().as_bytes().to_vec();
            pub_bytes.push(b'\n');
            write_private_file_atomic(&pub_path, &pub_bytes)
                .map_err(|e| format!("failed to write SSH public key '{}': {e}", key.filename))?;
        }
        imported += 1;
    }
    Ok(imported)
}

/// Exports enabled plugin scopes registered in Wave-1 [`SyncContributorRegistry`] (e.g.
/// `"snippets"`, `"triggers"`).
pub fn export_contributor_scopes(
    registry: &SyncContributorRegistry,
    cfg: &CloudSyncConfig,
) -> Result<BTreeMap<String, VaultContributorScopeData>, String> {
    let mut out = BTreeMap::new();
    for contributor in registry.all() {
        let desc = contributor.descriptor();
        // `"runbooks"` is owned by the dedicated first-class `scopes.runbooks` personal scope.
        if desc.scope_id == SCOPE_RUNBOOKS || !cfg.is_contributor_scope_enabled(&desc.scope_id) {
            continue;
        }
        let raw_bytes = Zeroizing::new(
            contributor
                .export_sync_payload()
                .map_err(|e| format!("sync contributor '{}' export failed: {e}", desc.scope_id))?,
        );
        let payload_utf8 = String::from_utf8(raw_bytes.to_vec()).map_err(|_| {
            format!(
                "sync contributor '{}' exported non-UTF-8 payload",
                desc.scope_id
            )
        })?;
        out.insert(
            desc.scope_id.clone(),
            VaultContributorScopeData {
                scope_id: desc.scope_id,
                owner_plugin_id: desc.owner.as_str().to_string(),
                label: desc.label,
                sensitive: desc.sensitive,
                schema_version: desc.schema_version,
                payload_utf8,
            },
        );
    }
    Ok(out)
}

/// Live-applies decrypted [`VaultContributorScopeData`] payloads to active [`SyncContributor`]s
/// registered in [`SyncContributorRegistry`], collecting any resulting [`HostAction`]s.
pub fn import_contributor_scopes(
    registry: &SyncContributorRegistry,
    scopes: &BTreeMap<String, VaultContributorScopeData>,
    cfg: &CloudSyncConfig,
) -> Result<Vec<HostAction>, String> {
    let mut actions = Vec::new();
    for (scope_id, data) in scopes {
        if scope_id == SCOPE_RUNBOOKS || !cfg.is_contributor_scope_enabled(scope_id) {
            continue;
        }
        let Some(contributor) = registry.get(scope_id) else {
            continue;
        };
        let emitted = contributor
            .import_sync_payload(data.payload_utf8.as_bytes())
            .map_err(|e| format!("sync contributor '{scope_id}' import failed: {e}"))?;
        actions.extend(emitted);
    }
    Ok(actions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use pawsh_core::PluginId;
    use pawsh_plugin_api::{SyncContributor, SyncScopeDescriptor};
    use pawsh_ssh::credentials::InMemoryCredentialStore;
    use std::sync::Arc;

    struct MockSnippetsContributor {
        data: Arc<Mutex<String>>,
    }

    impl SyncContributor for MockSnippetsContributor {
        fn descriptor(&self) -> SyncScopeDescriptor {
            SyncScopeDescriptor {
                scope_id: "snippets".to_string(),
                owner: PluginId::new("pawsh.snippets"),
                label: "Command Snippets".to_string(),
                sensitive: false,
                schema_version: 1,
            }
        }

        fn export_sync_payload(&self) -> Result<Vec<u8>, String> {
            Ok(self.data.lock().as_bytes().to_vec())
        }

        fn import_sync_payload(&self, payload: &[u8]) -> Result<Vec<HostAction>, String> {
            let s = String::from_utf8(payload.to_vec()).map_err(|e| e.to_string())?;
            *self.data.lock() = s;
            Ok(vec![HostAction::NotifyPluginUi])
        }
    }

    #[tokio::test]
    async fn encrypted_vault_bundle_roundtrips_credentials_and_contributors_with_zero_plaintext_leakage()
     {
        let src_store = InMemoryCredentialStore::new();
        let cred_key = CredentialKey::password("db-prod.internal", 22, "admin");
        src_store
            .store(&cred_key, &SecretString::new("ultra-secret-ssh-pw-9988"))
            .await
            .unwrap();

        let cfg_table: toml::Table = toml::from_str(
            r#"
[[plugins.settings."pawsh.ssh".hosts]]
id = "host-1"
name = "Prod DB"
host = "db-prod.internal"
port = 22
username = "admin"
"#,
        )
        .unwrap();

        let exported_creds = export_ssh_credentials_in_memory(&src_store, &cfg_table, &[], false)
            .await
            .expect("export ssh creds");
        assert_eq!(exported_creds.len(), 1);

        // Register a mock "snippets" SyncContributor
        let snip_src_state = Arc::new(Mutex::new(
            r#"{"schema_version":1,"snippets":[{"id":"s1","title":"Restart API","command":"systemctl restart api"}]}"#
                .to_string(),
        ));
        let reg_src = SyncContributorRegistry::new();
        reg_src.register(
            PluginId::new("pawsh.snippets"),
            Arc::new(MockSnippetsContributor {
                data: Arc::clone(&snip_src_state),
            }),
        );

        let mut sync_cfg = CloudSyncConfig::default();
        sync_cfg.scopes.encrypted_vault = true;
        let contribs = export_contributor_scopes(&reg_src, &sync_cfg).expect("export contributors");
        assert!(contribs.contains_key("snippets"));

        let meta = VaultBundleSealMeta::personal(
            "dev-a".to_string(),
            "macbook".to_string(),
            1,
            VaultCipher::ChaCha20Poly1305,
            KdfParams::TEST_FAST,
        );
        let bundle = seal_vault_bundle(
            &VaultBundleInput {
                settings: None,
                hosts: None,
                keybindings: None,
                launch_configs: None,
                runbooks: None,
                history: None,
                credentials: &exported_creds,
                ssh_keys: &[],
                contributors: &contribs,
            },
            "vault-passphrase-strong-1",
            meta,
        )
        .expect("seal vault bundle");

        // Serialized bundle MUST NOT leak any plaintext secrets or snippet commands!
        let wire_json = serde_json::to_string(&bundle).unwrap();
        assert!(!wire_json.contains("ultra-secret-ssh-pw-9988"));
        assert!(!wire_json.contains("db-prod.internal"));
        assert!(!wire_json.contains("systemctl restart api"));

        // Distinct nonces across scopes
        let cred_nonce = &bundle.encrypted_scopes[SCOPE_SSH_CREDENTIALS].nonce_b64;
        let snip_nonce = &bundle.encrypted_scopes["contributor:snippets"].nonce_b64;
        assert_ne!(cred_nonce, snip_nonce);

        // Wrong passphrase MUST fail cleanly without touching destination CredentialStore!
        let dst_store = InMemoryCredentialStore::new();
        dst_store
            .store(&cred_key, &SecretString::new("untouched-local-pw"))
            .await
            .unwrap();
        assert!(matches!(
            open_vault_bundle(
                &bundle,
                "wrong-passphrase-123",
                Some("personal"),
                Some("personal"),
                false
            ),
            Err(CryptoError::AuthenticationFailed(_))
        ));
        assert_eq!(
            dst_store.peek_sync(&cred_key).unwrap().expose(),
            "untouched-local-pw"
        );

        // Valid decryption recovers exact credentials & snippets and applies them cleanly!
        let decrypted = open_vault_bundle(
            &bundle,
            "vault-passphrase-strong-1",
            Some("personal"),
            Some("personal"),
            false,
        )
        .expect("open vault bundle");
        assert_eq!(decrypted.credentials.len(), 1);
        assert_eq!(decrypted.credentials[0].secret, "ultra-secret-ssh-pw-9988");

        let imported_count =
            import_ssh_credentials_in_memory(&dst_store, &decrypted.credentials, true)
                .await
                .expect("import creds");
        assert_eq!(imported_count, 1);
        assert_eq!(
            dst_store.peek_sync(&cred_key).unwrap().expose(),
            "ultra-secret-ssh-pw-9988"
        );

        // Apply contributor payload to destination registry
        let snip_dst_state = Arc::new(Mutex::new(String::new()));
        let reg_dst = SyncContributorRegistry::new();
        reg_dst.register(
            PluginId::new("pawsh.snippets"),
            Arc::new(MockSnippetsContributor {
                data: Arc::clone(&snip_dst_state),
            }),
        );
        let actions = import_contributor_scopes(&reg_dst, &decrypted.contributors, &sync_cfg)
            .expect("import contributors");
        assert_eq!(actions.len(), 1);
        assert!(snip_dst_state.lock().contains("Restart API"));
    }

    #[test]
    fn ssh_key_pair_export_import_validates_filenames_and_blocks_traversal() {
        let dir = std::env::temp_dir().join(format!("pawsh-ssh-keys-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let kp = SshKeyManager::generate(
            pawsh_ssh::KeyAlgorithmSpec::Ed25519,
            "vault-test@pawsh",
            None,
        )
        .expect("generate ed25519 keypair");
        std::fs::write(dir.join("id_ed25519"), kp.private_key_openssh.as_str()).unwrap();
        std::fs::write(dir.join("id_ed25519.pub"), &kp.public_key_openssh).unwrap();

        let exported = export_ssh_key_pairs(&dir, &toml::Table::new());
        assert_eq!(exported.len(), 1);
        assert_eq!(exported[0].filename, "id_ed25519");
        assert!(!format!("{:?}", exported[0]).contains("BEGIN OPENSSH PRIVATE KEY"));

        let dst = std::env::temp_dir().join(format!("pawsh-ssh-keys-dst-{}", Uuid::new_v4()));
        assert_eq!(import_ssh_key_pairs(&dst, &exported, true).unwrap(), 1);
        assert!(dst.join("id_ed25519").is_file());
        assert!(dst.join("id_ed25519.pub").is_file());

        // Path traversal filename MUST be rejected!
        let mut evil = exported[0].clone();
        evil.filename = "../evil_key".to_string();
        import_ssh_key_pairs(&dst, &[evil], true).unwrap_err();
        assert!(!is_safe_ssh_key_filename(".hidden"));
        assert!(!is_safe_ssh_key_filename("sub/id_ed25519"));
        assert!(!is_safe_ssh_key_filename("id_ed25519.pub"));

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dst);
    }
}
