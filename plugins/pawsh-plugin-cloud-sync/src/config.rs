//! Persisted non-secret configuration (`CloudSyncConfig`) and RAM/encrypted-vault provider
//! credentials (`ProviderSecrets`) for `pawsh.cloud_sync`.
//!
//! **Security invariant**: Plaintext master passphrases and third-party provider tokens/passwords
//! are NEVER stored in `CloudSyncConfig` or written to `config.toml`.

use crate::crypto::{KdfProfile, VaultCipher};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use uuid::Uuid;
use zeroize::Zeroize;

/// Default remote filename for encrypted Pawsh settings envelopes.
pub const DEFAULT_SYNC_FILENAME: &str = "pawsh-sync-v1.json";

/// Minimum configurable debounced auto-sync interval in seconds.
pub const MIN_AUTO_SYNC_DEBOUNCE_SECS: u64 = 15;
/// Maximum configurable debounced auto-sync interval in seconds (1 hour).
pub const MAX_AUTO_SYNC_DEBOUNCE_SECS: u64 = 3_600;
/// Default debounced auto-sync interval in seconds (opt-in auto-sync is `false` by default).
pub const DEFAULT_AUTO_SYNC_DEBOUNCE_SECS: u64 = 60;
/// Curated debounced auto-sync presets surfaced in Preferences and OOBE onboarding.
pub const AUTO_SYNC_DEBOUNCE_PRESETS: [u64; 5] = [15, 30, 60, 300, 900];

/// Supported third-party encrypted cloud sync providers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    #[default]
    GitHubGist,
    WebDav,
    S3,
    LocalFolder,
}

impl ProviderKind {
    pub const ALL: [Self; 4] = [Self::GitHubGist, Self::WebDav, Self::S3, Self::LocalFolder];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::GitHubGist => 0,
            Self::WebDav => 1,
            Self::S3 => 2,
            Self::LocalFolder => 3,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::WebDav,
            2 => Self::S3,
            3 => Self::LocalFolder,
            _ => Self::GitHubGist,
        }
    }
}

/// Authentication scheme used by WebDAV endpoints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebDavAuthMode {
    #[default]
    Basic,
    Bearer,
}

/// Selectable configuration scopes included in encrypted push/pull snapshots.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncScopes {
    /// Core `[terminal]` and `[ui]` preferences (fonts, copy/paste, locale, window close behavior).
    pub core_terminal: bool,
    /// Appearance plugin settings (`themes`, `window_effects`, `motion`, `minimap`, `status_bar`)
    /// plus custom `<config_root>/themes/*.toml` files.
    pub appearance: bool,
    /// Plugin enable/disable map and non-host plugin settings (tab groups, highlighter rules,
    /// command blocks, notifications, search defaults, etc.).
    pub plugins: bool,
    /// End-to-end encrypted SSH host profile list (non-secret metadata ONLY, including P4.6
    /// nested slash-separated folders and non-secret TOTP/SSH-config metadata).
    pub hosts: bool,
    /// End-to-end encrypted custom user keybinding overrides (`[keybindings]`).
    pub keybindings: bool,
    /// End-to-end encrypted named user launch configurations (`launch_configs.toml`, strictly
    /// excluding repo-local `.pawsh/workspace.toml` and `workspace_trust.json`).
    pub launch_configs: bool,
    /// End-to-end encrypted Markdown runbooks library via `RunbooksSyncProvider` / `SyncContributor`.
    pub runbooks: bool,
    /// Explicit opt-in end-to-end encrypted Pawsh command history sync scope (`false` by default).
    pub history: bool,
    /// Explicit opt-in zero-knowledge Encrypted Vault scope (SSH credentials, opt-in SSH key
    /// pairs, and external plugin `SyncContributor` scopes such as snippets & triggers).
    pub encrypted_vault: bool,
    /// Sub-toggle inside `encrypted_vault`: sync SSH passwords, key passphrases, and proxy
    /// credentials via `pawsh_ssh::credentials::CredentialStore` strictly in memory.
    pub vault_ssh_credentials: bool,
    /// Explicit opt-in sub-toggle inside `encrypted_vault`: sync SSH private/public key pairs.
    pub vault_ssh_keys: bool,
    /// Sub-toggle inside `encrypted_vault`: sync registered Wave-1 `SyncContributorRegistry`
    /// plugin scopes (e.g. `"snippets"`, `"triggers"`).
    pub vault_plugin_scopes: bool,
}

impl Default for SyncScopes {
    fn default() -> Self {
        Self {
            core_terminal: true,
            appearance: true,
            plugins: true,
            hosts: true,
            keybindings: true,
            launch_configs: true,
            runbooks: true,
            history: false,
            encrypted_vault: false,
            vault_ssh_credentials: true,
            vault_ssh_keys: false,
            vault_plugin_scopes: true,
        }
    }
}

impl SyncScopes {
    #[must_use]
    pub fn as_labels(self) -> Vec<String> {
        let mut out = Vec::with_capacity(11);
        if self.core_terminal {
            out.push("core_terminal".to_string());
        }
        if self.appearance {
            out.push("appearance".to_string());
        }
        if self.plugins {
            out.push("plugins".to_string());
        }
        if self.hosts {
            out.push("hosts".to_string());
        }
        if self.keybindings {
            out.push("keybindings".to_string());
        }
        if self.launch_configs {
            out.push("launch_configs".to_string());
        }
        if self.runbooks {
            out.push("runbooks".to_string());
        }
        if self.history {
            out.push("history".to_string());
        }
        if self.encrypted_vault {
            out.push("encrypted_vault".to_string());
            if self.vault_ssh_credentials {
                out.push("vault_ssh_credentials".to_string());
            }
            if self.vault_ssh_keys {
                out.push("vault_ssh_keys".to_string());
            }
            if self.vault_plugin_scopes {
                out.push("vault_plugin_scopes".to_string());
            }
        }
        out
    }

    #[inline]
    pub const fn any_selected(self) -> bool {
        self.core_terminal
            || self.appearance
            || self.plugins
            || self.hosts
            || self.keybindings
            || self.launch_configs
            || self.runbooks
            || self.history
            || self.encrypted_vault
    }

    #[inline]
    pub const fn any_personal_v2_scope(self) -> bool {
        self.hosts || self.keybindings || self.launch_configs || self.runbooks || self.history
    }

    #[inline]
    pub const fn uses_v2_bundle(self) -> bool {
        self.encrypted_vault || self.any_personal_v2_scope()
    }

    #[inline]
    pub const fn vault_any_subscope(self) -> bool {
        self.encrypted_vault
            && (self.vault_ssh_credentials || self.vault_ssh_keys || self.vault_plugin_scopes)
    }
}

/// Cryptographically verified role declared inside a Team Vault's `SignedMemberManifest`.
///
/// Unlike the legacy client-side [`TeamVaultRole`] preference flag, [`TeamMemberRole`] is
/// verified via Ed25519 manifest signatures on every pull/apply so a spoofed client flag can
/// NEVER escalate a `Viewer` to push or allow a non-`Owner`/`Admin` to alter membership.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TeamMemberRole {
    /// Full cryptographic authority: push, edit manifest, add/remove any member, rotate/revoke keys.
    Owner,
    /// Administrative authority: push, edit manifest for `Editor`/`Viewer` members, revoke non-Owner keys.
    Admin,
    /// Write authority: sign and push encrypted team vault updates; cannot edit member manifest.
    Editor,
    /// Strictly read-only: can pull and verify team vault updates; pushes are cryptographically rejected!
    #[default]
    Viewer,
}

impl TeamMemberRole {
    pub const ALL: [Self; 4] = [Self::Owner, Self::Admin, Self::Editor, Self::Viewer];

    #[inline]
    pub const fn can_push(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Editor)
    }

    #[inline]
    pub const fn can_manage_manifest(self) -> bool {
        matches!(self, Self::Owner | Self::Admin)
    }

    /// Returns `true` if a signer with role `self` is authorized to modify or revoke a member
    /// holding `target_role`. Admins cannot promote to `Owner` or modify/revoke an `Owner`.
    #[inline]
    pub const fn can_manage_target_role(self, target_role: Self) -> bool {
        match self {
            Self::Owner => true,
            Self::Admin => matches!(target_role, Self::Editor | Self::Viewer),
            Self::Editor | Self::Viewer => false,
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Editor => "editor",
            Self::Viewer => "viewer",
        }
    }

    #[inline]
    pub const fn to_legacy_role(self) -> TeamVaultRole {
        if self.can_push() {
            TeamVaultRole::ReadWrite
        } else {
            TeamVaultRole::ReadOnly
        }
    }

    #[inline]
    pub const fn from_legacy_role(role: TeamVaultRole) -> Self {
        match role {
            TeamVaultRole::ReadOnly => Self::Viewer,
            TeamVaultRole::ReadWrite => Self::Editor,
        }
    }
}

/// Access role enforced on a configured Shared Team Vault.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamVaultRole {
    /// Pull-only access: blocks all remote pushes and marks synced team items read-only in UI.
    #[default]
    ReadOnly,
    /// Full pull + push with field-level conflict merge and revision history tracking.
    ReadWrite,
}

impl TeamVaultRole {
    #[inline]
    pub const fn can_push(self) -> bool {
        matches!(self, Self::ReadWrite)
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::ReadOnly => 0,
            Self::ReadWrite => 1,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::ReadWrite,
            _ => Self::ReadOnly,
        }
    }
}

/// Selectable resource categories synchronized by a Shared Team Vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TeamSyncCategories {
    /// Shared team SSH host inventory entries.
    pub shared_hosts: bool,
    /// Shared environment visual isolation tags (`PROD`, `STAGING`, `DEV`, etc.).
    pub environment_tags: bool,
    /// Shared SSH port-forwarding tunnel definitions (`-L`/`-R`/`-D`).
    pub ssh_tunnels: bool,
    /// Shared team command snippets.
    pub snippets: bool,
    /// Explicit opt-in for shared team vault credentials (e.g. shared staging bastions).
    pub shared_credentials: bool,
}

impl Default for TeamSyncCategories {
    fn default() -> Self {
        Self {
            shared_hosts: true,
            environment_tags: true,
            ssh_tunnels: true,
            snippets: true,
            shared_credentials: false,
        }
    }
}

impl TeamSyncCategories {
    #[inline]
    pub const fn any_selected(self) -> bool {
        self.shared_hosts
            || self.environment_tags
            || self.ssh_tunnels
            || self.snippets
            || self.shared_credentials
    }

    #[must_use]
    pub fn as_labels(self) -> Vec<String> {
        let mut out = Vec::with_capacity(5);
        if self.shared_hosts {
            out.push("shared_hosts".to_string());
        }
        if self.environment_tags {
            out.push("environment_tags".to_string());
        }
        if self.ssh_tunnels {
            out.push("ssh_tunnels".to_string());
        }
        if self.snippets {
            out.push("snippets".to_string());
        }
        if self.shared_credentials {
            out.push("shared_credentials".to_string());
        }
        out
    }
}

/// Non-secret configuration for a single Shared Team Vault stored under
/// `[plugins.settings."pawsh.cloud_sync".team_vaults]`.
///
/// Independent team passphrases / shared keys are NEVER persisted in `config.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TeamVaultConfig {
    /// Stable team vault identifier used in remote namespace `team/<vault_id>/...`.
    pub vault_id: String,
    /// Display name of the team vault (e.g. `"SRE Platform Team"`).
    pub name: String,
    pub enabled: bool,
    pub role: TeamVaultRole,
    pub categories: TeamSyncCategories,
    pub cipher: VaultCipher,
    pub kdf_profile: KdfProfile,
    /// Optional dedicated folder override when using `LocalFolder` provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_override: Option<String>,
    /// Optional dedicated Gist ID when sharing a team vault via GitHub Gist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gist_id_override: Option<String>,
    pub last_synced_hash: Option<String>,
    pub last_synced_revision: u64,
    pub last_synced_at: Option<String>,
    pub last_remote_etag: Option<String>,
    /// IDs of SSH hosts most recently pulled from this team vault (marked read-only when
    /// `role == TeamVaultRole::ReadOnly`).
    #[serde(default)]
    pub synced_host_ids: Vec<String>,
    /// IDs of SSH tunnels most recently pulled from this team vault.
    #[serde(default)]
    pub synced_tunnel_ids: Vec<String>,
    /// IDs of snippets most recently pulled from this team vault.
    #[serde(default)]
    pub synced_snippet_ids: Vec<String>,
    /// Local member identifier used inside the team vault's `SignedMemberManifest`.
    #[serde(default)]
    pub local_member_id: String,
    /// Human-readable display name for this local member in signed manifests & audit entries.
    #[serde(default)]
    pub local_display_name: String,
    /// Public key ID (`k-...`) of this member's active Ed25519 signing key stored in OS keychain.
    /// NEVER stores private key material!
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_signing_key_id: Option<String>,
    /// Pinned Base64-encoded 32-byte Ed25519 public key of the epoch-1 root Owner (TOFU anchor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_root_owner_pubkey_b64: Option<String>,
    /// Highest verified `SignedMemberManifest` epoch observed for anti-rollback protection.
    #[serde(default)]
    pub trusted_manifest_epoch: u64,
    /// Canonical SHA-256 hash of the highest verified `SignedMemberManifest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted_manifest_hash: Option<String>,
    /// Latest verified cryptographic role for `local_member_id` from the signed member manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_role: Option<TeamMemberRole>,
    /// Last acknowledged team encryption-key epoch (incremented on member/key revocation).
    #[serde(default = "default_encryption_key_epoch")]
    pub acknowledged_encryption_key_epoch: u64,
    /// `true` after a member/key revocation until the Owner/Admin rotates the team encryption key.
    #[serde(default)]
    pub encryption_key_rotation_required: bool,
}

const fn default_encryption_key_epoch() -> u64 {
    1
}

impl Default for TeamVaultConfig {
    fn default() -> Self {
        Self {
            vault_id: format!("team-{}", &Uuid::new_v4().simple().to_string()[..8]),
            name: "Shared Team".to_string(),
            enabled: true,
            role: TeamVaultRole::ReadOnly,
            categories: TeamSyncCategories::default(),
            cipher: VaultCipher::Aes256Gcm,
            kdf_profile: KdfProfile::Interactive,
            folder_override: None,
            gist_id_override: None,
            last_synced_hash: None,
            last_synced_revision: 0,
            last_synced_at: None,
            last_remote_etag: None,
            synced_host_ids: Vec::new(),
            synced_tunnel_ids: Vec::new(),
            synced_snippet_ids: Vec::new(),
            local_member_id: String::new(),
            local_display_name: String::new(),
            local_signing_key_id: None,
            pinned_root_owner_pubkey_b64: None,
            trusted_manifest_epoch: 0,
            trusted_manifest_hash: None,
            verified_role: None,
            acknowledged_encryption_key_epoch: 1,
            encryption_key_rotation_required: false,
        }
    }
}

impl TeamVaultConfig {
    /// Canonical isolated remote namespace (`team/<vault_id>`).
    #[must_use]
    pub fn namespace(&self) -> String {
        format!("team/{}", self.vault_id)
    }

    /// Returns the effective cryptographic role, preferring the verified manifest role when present.
    #[inline]
    #[must_use]
    pub fn effective_member_role(&self) -> TeamMemberRole {
        self.verified_role
            .unwrap_or_else(|| TeamMemberRole::from_legacy_role(self.role))
    }

    pub fn sanitize(&mut self) {
        self.vault_id = sanitize_vault_id(&self.vault_id);
        if self.name.trim().is_empty() {
            self.name = self.vault_id.clone();
        } else {
            self.name = self.name.trim().to_string();
        }
        self.local_member_id = self
            .local_member_id
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
            .take(64)
            .collect();
        self.local_display_name = self.local_display_name.trim().chars().take(80).collect();
        if self.acknowledged_encryption_key_epoch == 0 {
            self.acknowledged_encryption_key_epoch = 1;
        }
    }
}

/// Validates that `vault_id` is a safe namespace segment (`1..=64` ASCII `[A-Za-z0-9_-]`).
#[must_use]
pub fn is_valid_vault_id(vault_id: &str) -> bool {
    !vault_id.is_empty()
        && vault_id.len() <= 64
        && vault_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Sanitizes an arbitrary input into a safe `vault_id`, falling back to a random team slug.
#[must_use]
pub fn sanitize_vault_id(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    if cleaned.is_empty() {
        format!("team-{}", &Uuid::new_v4().simple().to_string()[..8])
    } else {
        cleaned
    }
}

/// Non-secret settings persisted under `[plugins.settings."pawsh.cloud_sync"]` in `config.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudSyncConfig {
    pub provider: ProviderKind,

    // --- GitHub Gist ---
    pub gist_id: String,
    pub gist_filename: String,

    // --- WebDAV ---
    pub webdav_url: String,
    pub webdav_path: String,
    pub webdav_username: String,
    pub webdav_auth_mode: WebDavAuthMode,
    pub webdav_allow_insecure_http: bool,

    // --- S3-Compatible (AWS S3, Cloudflare R2, Backblaze B2, MinIO, Aliyun OSS) ---
    pub s3_endpoint: String,
    pub s3_region: String,
    pub s3_bucket: String,
    pub s3_object_key: String,
    pub s3_access_key_id: String,
    pub s3_force_path_style: bool,
    pub s3_allow_insecure_http: bool,

    // --- Local / Cloud-Synced Folder (OneDrive, iCloud Drive, Dropbox, Google Drive) ---
    pub folder_path: String,
    pub folder_filename: String,

    // --- Sync Behavior & Metadata ---
    pub scopes: SyncScopes,
    pub vault_cipher: VaultCipher,
    pub vault_kdf_profile: KdfProfile,
    pub max_history_snapshots: usize,
    #[serde(default)]
    pub disabled_contributor_scopes: Vec<String>,
    #[serde(default)]
    pub team_vaults: Vec<TeamVaultConfig>,
    pub auto_sync: bool,
    pub auto_sync_debounce_secs: u64,
    pub remember_encrypted_credentials: bool,
    pub device_id: String,
    pub device_name: String,
    pub last_synced_hash: Option<String>,
    pub last_synced_revision: u64,
    pub last_synced_at: Option<String>,
    pub last_remote_etag: Option<String>,
}

impl Default for CloudSyncConfig {
    fn default() -> Self {
        Self {
            provider: ProviderKind::GitHubGist,
            gist_id: String::new(),
            gist_filename: DEFAULT_SYNC_FILENAME.to_string(),
            webdav_url: String::new(),
            webdav_path: DEFAULT_SYNC_FILENAME.to_string(),
            webdav_username: String::new(),
            webdav_auth_mode: WebDavAuthMode::Basic,
            webdav_allow_insecure_http: false,
            s3_endpoint: String::new(),
            s3_region: "auto".to_string(),
            s3_bucket: String::new(),
            s3_object_key: DEFAULT_SYNC_FILENAME.to_string(),
            s3_access_key_id: String::new(),
            s3_force_path_style: true,
            s3_allow_insecure_http: false,
            folder_path: String::new(),
            folder_filename: DEFAULT_SYNC_FILENAME.to_string(),
            scopes: SyncScopes::default(),
            vault_cipher: VaultCipher::Aes256Gcm,
            vault_kdf_profile: KdfProfile::Interactive,
            max_history_snapshots: 32,
            disabled_contributor_scopes: Vec::new(),
            team_vaults: Vec::new(),
            auto_sync: false,
            auto_sync_debounce_secs: DEFAULT_AUTO_SYNC_DEBOUNCE_SECS,
            remember_encrypted_credentials: true,
            device_id: Uuid::new_v4().to_string(),
            device_name: detect_device_name(),
            last_synced_hash: None,
            last_synced_revision: 0,
            last_synced_at: None,
            last_remote_etag: None,
        }
    }
}

impl CloudSyncConfig {
    /// Parses `raw` TOML into [`CloudSyncConfig`], returning an explicit error if non-empty
    /// persisted config is malformed/corrupted rather than silently defaulting.
    pub fn try_from_toml(raw: Option<&toml::Value>) -> Result<Self, String> {
        let mut cfg = match raw {
            None => Self::default(),
            Some(v) => v
                .clone()
                .try_into::<Self>()
                .map_err(|err| format!("corrupted cloud-sync configuration: {err}"))?,
        };
        cfg.sanitize();
        Ok(cfg)
    }

    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        match Self::try_from_toml(raw) {
            Ok(cfg) => cfg,
            Err(err) => {
                tracing::error!(%err, "failed to parse pawsh.cloud_sync config; using defaults");
                let mut cfg = Self::default();
                cfg.sanitize();
                cfg
            }
        }
    }

    pub fn sanitize(&mut self) {
        self.auto_sync_debounce_secs = self
            .auto_sync_debounce_secs
            .clamp(MIN_AUTO_SYNC_DEBOUNCE_SECS, MAX_AUTO_SYNC_DEBOUNCE_SECS);
        self.max_history_snapshots = self.max_history_snapshots.clamp(5, 100);
        if self.gist_filename.trim().is_empty() {
            self.gist_filename = DEFAULT_SYNC_FILENAME.to_string();
        }
        if self.webdav_path.trim().is_empty() {
            self.webdav_path = DEFAULT_SYNC_FILENAME.to_string();
        }
        if self.s3_region.trim().is_empty() {
            self.s3_region = "auto".to_string();
        }
        if self.s3_object_key.trim().is_empty() {
            self.s3_object_key = DEFAULT_SYNC_FILENAME.to_string();
        }
        if self.folder_filename.trim().is_empty() {
            self.folder_filename = DEFAULT_SYNC_FILENAME.to_string();
        }
        if self.device_id.trim().is_empty() {
            self.device_id = Uuid::new_v4().to_string();
        }
        if self.device_name.trim().is_empty() {
            self.device_name = detect_device_name();
        }
        let mut seen_teams = std::collections::HashSet::new();
        for tv in &mut self.team_vaults {
            tv.sanitize();
        }
        self.team_vaults
            .retain(|tv| seen_teams.insert(tv.vault_id.clone()));
    }

    #[inline]
    pub fn is_contributor_scope_enabled(&self, scope_id: &str) -> bool {
        self.scopes.encrypted_vault
            && self.scopes.vault_plugin_scopes
            && !self
                .disabled_contributor_scopes
                .iter()
                .any(|s| s == scope_id)
    }

    pub fn find_team_vault(&self, vault_id: &str) -> Option<&TeamVaultConfig> {
        self.team_vaults.iter().find(|t| t.vault_id == vault_id)
    }

    pub fn find_team_vault_mut(&mut self, vault_id: &str) -> Option<&mut TeamVaultConfig> {
        self.team_vaults.iter_mut().find(|t| t.vault_id == vault_id)
    }

    pub fn to_toml(&self) -> toml::Value {
        let mut copy = self.clone();
        copy.sanitize();
        toml::Value::try_from(copy).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }
}

/// Sensitive provider credentials and optional per-team vault passphrases kept ONLY in RAM or
/// AES-256-GCM encrypted in `<config_root>/plugins/pawsh.cloud_sync/credentials.enc` (NEVER in
/// `config.toml`).
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSecrets {
    #[serde(default)]
    pub github_pat: String,
    #[serde(default)]
    pub webdav_password: String,
    #[serde(default)]
    pub s3_secret_access_key: String,
    /// Independent Argon2id passphrases / shared keys keyed by `team_vault.vault_id`.
    #[serde(default)]
    pub team_passphrases: BTreeMap<String, String>,
}

impl Zeroize for ProviderSecrets {
    fn zeroize(&mut self) {
        self.github_pat.zeroize();
        self.webdav_password.zeroize();
        self.s3_secret_access_key.zeroize();
        for pass in self.team_passphrases.values_mut() {
            pass.zeroize();
        }
        self.team_passphrases.clear();
    }
}

impl Drop for ProviderSecrets {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ProviderSecrets {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.github_pat.is_empty()
            && self.webdav_password.is_empty()
            && self.s3_secret_access_key.is_empty()
            && self.team_passphrases.values().all(String::is_empty)
    }
}

impl fmt::Debug for ProviderSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderSecrets")
            .field(
                "github_pat",
                &if self.github_pat.is_empty() {
                    "<empty>"
                } else {
                    "<redacted>"
                },
            )
            .field(
                "webdav_password",
                &if self.webdav_password.is_empty() {
                    "<empty>"
                } else {
                    "<redacted>"
                },
            )
            .field(
                "s3_secret_access_key",
                &if self.s3_secret_access_key.is_empty() {
                    "<empty>"
                } else {
                    "<redacted>"
                },
            )
            .field("team_passphrases_count", &self.team_passphrases.len())
            .finish()
    }
}

fn detect_device_name() -> String {
    for var in ["COMPUTERNAME", "HOSTNAME", "HOST"] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    format!("pawsh-{}", std::env::consts::OS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrips_and_contains_no_secret_fields() {
        let mut cfg = CloudSyncConfig {
            provider: ProviderKind::S3,
            s3_endpoint: "https://example.r2.cloudflarestorage.com".to_string(),
            s3_bucket: "pawsh-vault".to_string(),
            s3_access_key_id: "AKIAEXAMPLE".to_string(),
            auto_sync_debounce_secs: 99_999,
            ..CloudSyncConfig::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.auto_sync_debounce_secs, MAX_AUTO_SYNC_DEBOUNCE_SECS);
        cfg.auto_sync_debounce_secs = 1;
        cfg.sanitize();
        assert_eq!(cfg.auto_sync_debounce_secs, MIN_AUTO_SYNC_DEBOUNCE_SECS);

        let val = cfg.to_toml();
        let serialized = toml::to_string(&val).expect("serialize config");
        assert!(!serialized.contains("passphrase"));
        assert!(!serialized.contains("github_pat"));
        assert!(!serialized.contains("webdav_password"));
        assert!(!serialized.contains("s3_secret_access_key"));

        let reloaded = CloudSyncConfig::from_toml(Some(&val));
        assert_eq!(reloaded, cfg);
    }

    #[test]
    fn provider_secrets_debug_redacts_all_values() {
        let mut team_passphrases = BTreeMap::new();
        team_passphrases.insert("sre-team".to_string(), "team-ultra-secret-789".to_string());
        let sec = ProviderSecrets {
            github_pat: "ghp_supersecret123".to_string(),
            webdav_password: "dav_password_456".to_string(),
            s3_secret_access_key: "wJalrXUtnFEMI/K7MDENG".to_string(),
            team_passphrases,
        };
        let dbg = format!("{sec:?}");
        assert!(!dbg.contains("ghp_supersecret123"));
        assert!(!dbg.contains("dav_password_456"));
        assert!(!dbg.contains("wJalrXUtnFEMI"));
        assert!(!dbg.contains("team-ultra-secret-789"));
        assert!(dbg.contains("<redacted>"));
    }

    #[test]
    fn try_from_toml_rejects_corrupted_config_instead_of_silent_default() {
        let corrupt: toml::Value = toml::toml! {
            provider = "not_a_real_provider"
            max_history_snapshots = "not-a-number"
        }
        .into();
        let err = CloudSyncConfig::try_from_toml(Some(&corrupt))
            .expect_err("corrupted cloud-sync TOML must error");
        assert!(err.contains("corrupted cloud-sync configuration"));
    }
}
