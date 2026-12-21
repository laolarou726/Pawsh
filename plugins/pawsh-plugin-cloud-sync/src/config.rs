//! Persisted non-secret configuration (`CloudSyncConfig`) and RAM/encrypted-vault provider
//! credentials (`ProviderSecrets`) for `pawsh.cloud_sync`.
//!
//! **Security invariant**: Plaintext master passphrases and third-party provider tokens/passwords
//! are NEVER stored in `CloudSyncConfig` or written to `config.toml`.

use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Default remote filename for encrypted Pawsh settings envelopes.
pub const DEFAULT_SYNC_FILENAME: &str = "pawsh-sync-v1.json";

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
    /// Plugin enable/disable map and all other plugin settings (SSH host metadata, tab groups,
    /// highlighter rules, command blocks, notifications, search defaults, etc.).
    pub plugins: bool,
}

impl Default for SyncScopes {
    fn default() -> Self {
        Self {
            core_terminal: true,
            appearance: true,
            plugins: true,
        }
    }
}

impl SyncScopes {
    #[must_use]
    pub fn as_labels(self) -> Vec<String> {
        let mut out = Vec::with_capacity(3);
        if self.core_terminal {
            out.push("core_terminal".to_string());
        }
        if self.appearance {
            out.push("appearance".to_string());
        }
        if self.plugins {
            out.push("plugins".to_string());
        }
        out
    }

    #[inline]
    pub const fn any_selected(self) -> bool {
        self.core_terminal || self.appearance || self.plugins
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
            auto_sync: false,
            auto_sync_debounce_secs: 5,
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
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        let mut cfg = raw
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.sanitize();
        cfg
    }

    pub fn sanitize(&mut self) {
        self.auto_sync_debounce_secs = self.auto_sync_debounce_secs.clamp(2, 120);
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
    }

    pub fn to_toml(&self) -> toml::Value {
        let mut copy = self.clone();
        copy.sanitize();
        toml::Value::try_from(copy).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }
}

/// Sensitive provider credentials kept ONLY in RAM or AES-256-GCM encrypted in
/// `<config_root>/plugins/pawsh.cloud_sync/credentials.enc` (NEVER in `config.toml`).
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct ProviderSecrets {
    #[serde(default)]
    pub github_pat: String,
    #[serde(default)]
    pub webdav_password: String,
    #[serde(default)]
    pub s3_secret_access_key: String,
}

impl ProviderSecrets {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.github_pat.is_empty()
            && self.webdav_password.is_empty()
            && self.s3_secret_access_key.is_empty()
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
            auto_sync_debounce_secs: 999,
            ..CloudSyncConfig::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.auto_sync_debounce_secs, 120);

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
        let sec = ProviderSecrets {
            github_pat: "ghp_supersecret123".to_string(),
            webdav_password: "dav_password_456".to_string(),
            s3_secret_access_key: "wJalrXUtnFEMI/K7MDENG".to_string(),
        };
        let dbg = format!("{sec:?}");
        assert!(!dbg.contains("ghp_supersecret123"));
        assert!(!dbg.contains("dav_password_456"));
        assert!(!dbg.contains("wJalrXUtnFEMI"));
        assert!(dbg.contains("<redacted>"));
    }
}
