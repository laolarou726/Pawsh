//! Synchronized domain/UI state, async background task coordinator, encrypted vault sync,
//! field-level conflict diff & merge, bounded snapshot revision history/rollback, shared Team
//! Vaults, and zero-polling foreground wakeup bridge for `pawsh.cloud_sync`.

use crate::config::{
    CloudSyncConfig, ProviderKind, ProviderSecrets, TeamSyncCategories, TeamVaultConfig,
    TeamVaultRole, WebDavAuthMode, sanitize_vault_id,
};
use crate::conflict::{
    ConflictCategory, ConflictMeta, ConflictSession, FieldChoice, SyncDocumentSnapshot,
};
use crate::crypto::{
    CryptoError, EncryptedEnvelope, EnvelopeMetadata, KdfParams, KdfProfile, PERSONAL_NAMESPACE,
    PERSONAL_VAULT_ID, VaultCipher, decrypt_envelope, encrypt_envelope, load_encrypted_credentials,
    open_encrypted_credentials_bytes, save_encrypted_credentials, seal_encrypted_credentials_bytes,
    validate_passphrase,
};
use crate::history::{
    RecordSnapshotParams, RevisionHistoryStore, SnapshotItemSummary, SnapshotReason,
    history_file_path_for,
};
use crate::payload::{SyncPayload, export_payload, merge_payload_into_config, write_custom_themes};
use crate::providers::{SyncError, SyncProvider, build_provider, build_team_provider};
use crate::team::{
    TeamPullOutcome, TeamPushOutcome, TeamSyncedItemRecord, execute_team_pull, execute_team_push,
    export_team_payload,
};
use crate::vault::{
    EncryptedVaultBundle, VAULT_BUNDLE_FORMAT, VaultBundleInput, VaultBundleSealMeta,
    VaultContributorScopeData, VaultCredentialItem, VaultSshKeyPair, default_ssh_dir,
    export_contributor_scopes, export_ssh_credentials_in_memory, export_ssh_key_pairs,
    import_contributor_scopes, import_ssh_credentials_in_memory, import_ssh_key_pairs,
    open_vault_bundle, seal_vault_bundle,
};
use crate::{OVERLAY_CONFLICT_DIFF, OVERLAY_REVISION_HISTORY, PLUGIN_ID};
use jiff::Timestamp;
use parking_lot::{Mutex, RwLock};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    AsyncRuntimeService, HostAction, OverlayId, ServiceRegistry, SettingsSnapshotProvider,
    SyncContributorRegistry, SyncScopeDescriptor,
};
use pawsh_ssh::credentials::{CredentialStore, SystemCredentialStore};
use pawsh_ui::TextEditState;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::Notify;
use zeroize::Zeroizing;

/// Identifies which text or secret field in the Cloud Sync settings tab or modals has keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CloudSyncInputFocus {
    Passphrase,
    GistId,
    GistFilename,
    GithubPat,
    WebDavUrl,
    WebDavPath,
    WebDavUsername,
    WebDavPassword,
    S3Endpoint,
    S3Region,
    S3Bucket,
    S3ObjectKey,
    S3AccessKeyId,
    S3SecretKey,
    FolderPath,
    FolderFilename,
    TeamName,
    TeamVaultId,
    TeamPassphrase,
    TeamFolderOverride,
    TeamGistOverride,
    TeamUnlockPassphrase,
}

impl CloudSyncInputFocus {
    #[inline]
    pub const fn is_secret(self) -> bool {
        matches!(
            self,
            Self::Passphrase
                | Self::GithubPat
                | Self::WebDavPassword
                | Self::S3SecretKey
                | Self::TeamPassphrase
                | Self::TeamUnlockPassphrase
        )
    }

    #[inline]
    pub const fn is_team_editor_field(self) -> bool {
        matches!(
            self,
            Self::TeamName
                | Self::TeamVaultId
                | Self::TeamPassphrase
                | Self::TeamFolderOverride
                | Self::TeamGistOverride
        )
    }

    #[inline]
    pub const fn idx(self) -> usize {
        self as usize
    }
}

/// Active background operation currently running on `"pawsh-io"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncOp {
    Unlocking,
    Locking,
    Testing,
    Pushing,
    Pulling,
    Merging,
    RollingBack,
    TeamSyncing,
}

/// Non-secret boolean summary of which credentials are encrypted inside the local vault file
/// (`credentials.enc`) or the in-memory sealed session blob.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedSecretHints {
    /// `true` once exact per-field presence has been observed in this session; `false` when only
    /// an unopened `credentials.enc` file from a prior run exists on disk.
    pub known: bool,
    pub github_pat: bool,
    pub webdav_password: bool,
    pub s3_secret_access_key: bool,
    pub team_vault_ids: BTreeSet<String>,
}

impl SavedSecretHints {
    pub fn from_secrets(secrets: &ProviderSecrets) -> Self {
        Self {
            known: true,
            github_pat: !secrets.github_pat.trim().is_empty(),
            webdav_password: !secrets.webdav_password.is_empty(),
            s3_secret_access_key: !secrets.s3_secret_access_key.trim().is_empty(),
            team_vault_ids: secrets
                .team_passphrases
                .iter()
                .filter_map(|(k, v)| (!v.is_empty()).then_some(k.clone()))
                .collect(),
        }
    }

    /// Returns `true` if a saved/sealed encrypted credential is available for `focus`.
    #[must_use]
    pub fn has_secret_for(&self, focus: CloudSyncInputFocus, has_vault_on_disk: bool) -> bool {
        if self.known {
            match focus {
                CloudSyncInputFocus::GithubPat => self.github_pat,
                CloudSyncInputFocus::WebDavPassword => self.webdav_password,
                CloudSyncInputFocus::S3SecretKey => self.s3_secret_access_key,
                _ => false,
            }
        } else {
            has_vault_on_disk
                && matches!(
                    focus,
                    CloudSyncInputFocus::GithubPat
                        | CloudSyncInputFocus::WebDavPassword
                        | CloudSyncInputFocus::S3SecretKey
                )
        }
    }
}

/// Structured localized notice backing [`SyncStatus`] banners in the Cloud Sync settings UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncNotice {
    VaultUnlockedInMemory,
    VaultUnlockedRestoredDisk,
    VaultUnlockedRestoredSession,
    CredentialsSaved,
    CredentialsMemoryOnly,
    NoRemoteVaultYet,
    Pushed {
        revision: u64,
    },
    Pulled {
        remote_device: String,
        revision: u64,
    },
    ConflictMergeApplied,
    CheckpointSaved,
    RolledBack {
        revision: u64,
    },
    WeakPassphrase,
    WrongPassphrase,
    VaultLockedForSync,
    VaultLockedForTest,
    VaultLockedForSave,
    VaultLockedForAction,
    MissingS3Credentials,
    MissingS3AccessKey,
    MissingS3SecretKey,
    MissingGithubPat,
    MissingEndpointUrl,
    InvalidS3Bucket,
    MissingFolderPath,
    HttpsRequired,
}

impl SyncNotice {
    /// Maps well-known provider configuration errors into localized UI notices.
    #[must_use]
    pub fn from_sync_error(err: &SyncError) -> Option<Self> {
        let SyncError::InvalidConfig(msg) = err else {
            return None;
        };
        match msg.as_str() {
            "S3 Access Key ID and Secret Access Key are required" => {
                Some(Self::MissingS3Credentials)
            }
            "S3 Access Key ID is required" => Some(Self::MissingS3AccessKey),
            "S3 Secret Access Key is required" => Some(Self::MissingS3SecretKey),
            "GitHub Personal Access Token (gist scope) is required" => Some(Self::MissingGithubPat),
            "endpoint URL must not be empty" => Some(Self::MissingEndpointUrl),
            "invalid S3 bucket name" => Some(Self::InvalidS3Bucket),
            "sync folder path must not be empty" => Some(Self::MissingFolderPath),
            s if s.starts_with("HTTPS is required") => Some(Self::HttpsRequired),
            _ => None,
        }
    }
}

/// Visible status state machine for the Cloud Sync Preferences tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncStatus {
    #[default]
    Locked,
    Ready(String),
    Busy(SyncOp),
    Synced {
        at: String,
        revision: u64,
        message: String,
    },
    Conflict {
        remote_device: String,
        remote_updated_at: String,
        remote_revision: u64,
        remote_hash: String,
    },
    Error(String),
}

/// Team sync category toggle identifier for [`CloudSyncMessage::TeamEditorToggleCategory`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TeamCategoryKind {
    SharedHosts,
    EnvironmentTags,
    SshTunnels,
    Snippets,
    SharedCredentials,
}

/// Private UI messages dispatched via `HostAction::PluginMessage` to `CloudSyncUiPlugin`.
#[derive(Clone, Debug)]
pub enum CloudSyncMessage {
    FocusInput(Option<CloudSyncInputFocus>),
    SetSelection {
        focus: CloudSyncInputFocus,
        anchor: Option<usize>,
        cursor: usize,
    },
    ToggleReveal(CloudSyncInputFocus),
    SetProvider(ProviderKind),
    SetWebDavAuthMode(WebDavAuthMode),
    ToggleWebDavAllowHttp,
    ToggleS3ForcePathStyle,
    ToggleS3AllowHttp,
    ToggleScopeCore,
    ToggleScopeAppearance,
    ToggleScopePlugins,
    ToggleScopeHistory,
    ToggleScopeEncryptedVault,
    ToggleVaultSshCredentials,
    ToggleVaultSshKeys,
    ToggleVaultPluginScopes,
    ToggleContributorScope(String),
    SetVaultCipher(VaultCipher),
    SetVaultKdfProfile(KdfProfile),
    ToggleAutoSync,
    ToggleRememberCreds,
    UnlockVault,
    LockVault,
    SaveCredentials,
    TestConnection,
    PushNow {
        force: bool,
    },
    PullNow,
    DismissConflict,
    // --- Interactive Field-Level Conflict Diff UI ---
    OpenConflictDiff,
    CloseConflictDiff,
    ConflictSetChoice {
        conflict_id: String,
        choice: FieldChoice,
    },
    ConflictAcceptAllLocal,
    ConflictAcceptAllRemote,
    ConflictToggleReveal(String),
    ConflictSetFilter(Option<ConflictCategory>),
    ConflictApplyMerged,
    // --- Snapshot Revision History & Safe Rollback Viewer ---
    OpenRevisionHistory {
        vault_id: String,
    },
    CloseRevisionHistory,
    CreateManualSnapshot,
    InspectSnapshot(String),
    RequestRollback(String),
    CancelRollbackRequest,
    ConfirmRollback(String),
    // --- Shared Team Vaults Management ---
    OpenNewTeamVaultEditor,
    OpenEditTeamVaultEditor(String),
    CloseTeamVaultEditor,
    TeamEditorSetRole(TeamVaultRole),
    TeamEditorToggleCategory(TeamCategoryKind),
    TeamEditorSetCipher(VaultCipher),
    TeamEditorSave,
    TeamSelectUnlock(Option<String>),
    TeamUnlock(String),
    TeamLock(String),
    TeamSwitchRole {
        vault_id: String,
        role: TeamVaultRole,
    },
    TeamPull(String),
    TeamPush {
        vault_id: String,
        force: bool,
    },
    TeamRemove(String),
}

/// Thread-safe subset of host actions forwarded from `SyncContributor::import_sync_payload`
/// or background Tokio tasks.
#[derive(Clone, Debug)]
pub enum PendingSyncAction {
    SavePluginConfig(toml::Value),
    SaveExternalPluginConfig {
        plugin_id: PluginId,
        config: toml::Value,
    },
    ApplySyncedConfig {
        config: toml::Table,
        reload_custom_themes: bool,
    },
    OpenOverlay(OverlayId),
    CloseOverlay,
    RefreshEnvironment,
    NotifyAppearanceChanged,
    NotifyPluginUi,
}

impl PendingSyncAction {
    pub fn from_contributor_action(action: HostAction) -> Option<Self> {
        match action {
            HostAction::SavePluginConfig { plugin_id, config } => {
                Some(Self::SaveExternalPluginConfig { plugin_id, config })
            }
            HostAction::RefreshEnvironment => Some(Self::RefreshEnvironment),
            HostAction::NotifyAppearanceChanged => Some(Self::NotifyAppearanceChanged),
            HostAction::NotifyPluginUi => Some(Self::NotifyPluginUi),
            _ => None,
        }
    }

    fn into_host_action(self) -> HostAction {
        match self {
            Self::SavePluginConfig(config) => HostAction::SavePluginConfig {
                plugin_id: PluginId::from(PLUGIN_ID),
                config,
            },
            Self::SaveExternalPluginConfig { plugin_id, config } => {
                HostAction::SavePluginConfig { plugin_id, config }
            }
            Self::ApplySyncedConfig {
                config,
                reload_custom_themes,
            } => HostAction::ApplySyncedConfig {
                config,
                reload_custom_themes,
            },
            Self::OpenOverlay(id) => HostAction::OpenOverlay(id),
            Self::CloseOverlay => HostAction::CloseOverlay,
            Self::RefreshEnvironment => HostAction::RefreshEnvironment,
            Self::NotifyAppearanceChanged => HostAction::NotifyAppearanceChanged,
            Self::NotifyPluginUi => HostAction::NotifyPluginUi,
        }
    }
}

/// Draft state backing the Create / Join / Edit Team Vault modal (`OVERLAY_TEAM_VAULT_EDITOR`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamVaultEditorState {
    pub editing_vault_id: Option<String>,
    pub role: TeamVaultRole,
    pub categories: TeamSyncCategories,
    pub cipher: VaultCipher,
    pub validation_error: Option<String>,
}

impl Default for TeamVaultEditorState {
    fn default() -> Self {
        Self {
            editing_vault_id: None,
            role: TeamVaultRole::ReadOnly,
            categories: TeamSyncCategories::default(),
            cipher: VaultCipher::Aes256Gcm,
            validation_error: None,
        }
    }
}

/// Non-secret summary of a decrypted snapshot shown inside the Revision History viewer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotInspectionView {
    pub snapshot_id: String,
    pub revision: u64,
    pub timestamp: String,
    pub author_label: String,
    pub content_hash: String,
    pub item_summary: SnapshotItemSummary,
    pub sections: Vec<String>,
    pub ssh_host_labels: Vec<String>,
    pub credential_labels: Vec<String>,
    pub contributor_scopes: Vec<String>,
}

impl SnapshotInspectionView {
    pub fn from_decrypted(
        snapshot_id: String,
        revision: u64,
        timestamp: String,
        author_label: String,
        content_hash: String,
        snap: &SyncDocumentSnapshot,
    ) -> Self {
        let sections: Vec<String> = snap.config_json.keys().cloned().collect();
        let ssh_host_labels = snap
            .config_json
            .get("plugins")
            .and_then(|p| p.get("settings"))
            .and_then(|s| s.get("pawsh.ssh"))
            .and_then(|ssh| ssh.get("hosts"))
            .and_then(serde_json::Value::as_array)
            .map_or_default(|arr| {
                arr.iter()
                    .filter_map(|h| {
                        let name = h.get("name").and_then(serde_json::Value::as_str)?;
                        let host = h
                            .get("host")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("");
                        Some(if host.is_empty() {
                            name.to_string()
                        } else {
                            format!("{name} ({host})")
                        })
                    })
                    .collect()
            });
        // NEVER include credential secret text — labels only!
        let credential_labels = snap.credentials.iter().map(|c| c.label.clone()).collect();
        let contributor_scopes = snap.contributors.keys().cloned().collect();
        Self {
            snapshot_id,
            revision,
            timestamp,
            author_label,
            content_hash,
            item_summary: SnapshotItemSummary::from_snapshot(snap),
            sections,
            ssh_host_labels,
            credential_labels,
            contributor_scopes,
        }
    }
}

/// Editable UI text buffers synchronized with [`CloudSyncConfig`] and RAM [`ProviderSecrets`].
#[derive(Clone, Default)]
pub struct CloudSyncInputs {
    pub focused: Option<CloudSyncInputFocus>,
    pub passphrase: TextEditState,
    pub reveal_passphrase: bool,
    pub gist_id: TextEditState,
    pub gist_filename: TextEditState,
    pub github_pat: TextEditState,
    pub reveal_github_pat: bool,
    pub webdav_url: TextEditState,
    pub webdav_path: TextEditState,
    pub webdav_username: TextEditState,
    pub webdav_password: TextEditState,
    pub reveal_webdav_password: bool,
    pub s3_endpoint: TextEditState,
    pub s3_region: TextEditState,
    pub s3_bucket: TextEditState,
    pub s3_object_key: TextEditState,
    pub s3_access_key_id: TextEditState,
    pub s3_secret_key: TextEditState,
    pub reveal_s3_secret_key: bool,
    pub folder_path: TextEditState,
    pub folder_filename: TextEditState,
    // Team vault editor + unlock inputs
    pub team_name: TextEditState,
    pub team_vault_id: TextEditState,
    pub team_passphrase: TextEditState,
    pub reveal_team_passphrase: bool,
    pub team_folder_override: TextEditState,
    pub team_gist_override: TextEditState,
    pub team_unlock_passphrase: TextEditState,
    pub reveal_team_unlock_passphrase: bool,
}

impl CloudSyncInputs {
    pub fn sync_from_config(&mut self, cfg: &CloudSyncConfig) {
        self.gist_id.set_text(cfg.gist_id.clone());
        self.gist_filename.set_text(cfg.gist_filename.clone());
        self.webdav_url.set_text(cfg.webdav_url.clone());
        self.webdav_path.set_text(cfg.webdav_path.clone());
        self.webdav_username.set_text(cfg.webdav_username.clone());
        self.s3_endpoint.set_text(cfg.s3_endpoint.clone());
        self.s3_region.set_text(cfg.s3_region.clone());
        self.s3_bucket.set_text(cfg.s3_bucket.clone());
        self.s3_object_key.set_text(cfg.s3_object_key.clone());
        self.s3_access_key_id.set_text(cfg.s3_access_key_id.clone());
        self.folder_path.set_text(cfg.folder_path.clone());
        self.folder_filename.set_text(cfg.folder_filename.clone());
    }

    pub fn sync_from_secrets(&mut self, secrets: &ProviderSecrets) {
        self.github_pat.set_text(secrets.github_pat.clone());
        self.webdav_password
            .set_text(secrets.webdav_password.clone());
        self.s3_secret_key
            .set_text(secrets.s3_secret_access_key.clone());
    }

    pub fn clear_secrets(&mut self) {
        self.passphrase.zeroize_and_clear();
        self.github_pat.zeroize_and_clear();
        self.webdav_password.zeroize_and_clear();
        self.s3_secret_key.zeroize_and_clear();
        self.team_passphrase.zeroize_and_clear();
        self.team_unlock_passphrase.zeroize_and_clear();
        self.reveal_passphrase = false;
        self.reveal_github_pat = false;
        self.reveal_webdav_password = false;
        self.reveal_s3_secret_key = false;
        self.reveal_team_passphrase = false;
        self.reveal_team_unlock_passphrase = false;
    }

    pub fn field_ref(&self, f: CloudSyncInputFocus) -> &TextEditState {
        match f {
            CloudSyncInputFocus::Passphrase => &self.passphrase,
            CloudSyncInputFocus::GistId => &self.gist_id,
            CloudSyncInputFocus::GistFilename => &self.gist_filename,
            CloudSyncInputFocus::GithubPat => &self.github_pat,
            CloudSyncInputFocus::WebDavUrl => &self.webdav_url,
            CloudSyncInputFocus::WebDavPath => &self.webdav_path,
            CloudSyncInputFocus::WebDavUsername => &self.webdav_username,
            CloudSyncInputFocus::WebDavPassword => &self.webdav_password,
            CloudSyncInputFocus::S3Endpoint => &self.s3_endpoint,
            CloudSyncInputFocus::S3Region => &self.s3_region,
            CloudSyncInputFocus::S3Bucket => &self.s3_bucket,
            CloudSyncInputFocus::S3ObjectKey => &self.s3_object_key,
            CloudSyncInputFocus::S3AccessKeyId => &self.s3_access_key_id,
            CloudSyncInputFocus::S3SecretKey => &self.s3_secret_key,
            CloudSyncInputFocus::FolderPath => &self.folder_path,
            CloudSyncInputFocus::FolderFilename => &self.folder_filename,
            CloudSyncInputFocus::TeamName => &self.team_name,
            CloudSyncInputFocus::TeamVaultId => &self.team_vault_id,
            CloudSyncInputFocus::TeamPassphrase => &self.team_passphrase,
            CloudSyncInputFocus::TeamFolderOverride => &self.team_folder_override,
            CloudSyncInputFocus::TeamGistOverride => &self.team_gist_override,
            CloudSyncInputFocus::TeamUnlockPassphrase => &self.team_unlock_passphrase,
        }
    }

    pub fn field_mut(&mut self, f: CloudSyncInputFocus) -> &mut TextEditState {
        match f {
            CloudSyncInputFocus::Passphrase => &mut self.passphrase,
            CloudSyncInputFocus::GistId => &mut self.gist_id,
            CloudSyncInputFocus::GistFilename => &mut self.gist_filename,
            CloudSyncInputFocus::GithubPat => &mut self.github_pat,
            CloudSyncInputFocus::WebDavUrl => &mut self.webdav_url,
            CloudSyncInputFocus::WebDavPath => &mut self.webdav_path,
            CloudSyncInputFocus::WebDavUsername => &mut self.webdav_username,
            CloudSyncInputFocus::WebDavPassword => &mut self.webdav_password,
            CloudSyncInputFocus::S3Endpoint => &mut self.s3_endpoint,
            CloudSyncInputFocus::S3Region => &mut self.s3_region,
            CloudSyncInputFocus::S3Bucket => &mut self.s3_bucket,
            CloudSyncInputFocus::S3ObjectKey => &mut self.s3_object_key,
            CloudSyncInputFocus::S3AccessKeyId => &mut self.s3_access_key_id,
            CloudSyncInputFocus::S3SecretKey => &mut self.s3_secret_key,
            CloudSyncInputFocus::FolderPath => &mut self.folder_path,
            CloudSyncInputFocus::FolderFilename => &mut self.folder_filename,
            CloudSyncInputFocus::TeamName => &mut self.team_name,
            CloudSyncInputFocus::TeamVaultId => &mut self.team_vault_id,
            CloudSyncInputFocus::TeamPassphrase => &mut self.team_passphrase,
            CloudSyncInputFocus::TeamFolderOverride => &mut self.team_folder_override,
            CloudSyncInputFocus::TeamGistOverride => &mut self.team_gist_override,
            CloudSyncInputFocus::TeamUnlockPassphrase => &mut self.team_unlock_passphrase,
        }
    }

    pub fn is_masked(&self, f: CloudSyncInputFocus) -> bool {
        match f {
            CloudSyncInputFocus::Passphrase => !self.reveal_passphrase,
            CloudSyncInputFocus::GithubPat => !self.reveal_github_pat,
            CloudSyncInputFocus::WebDavPassword => !self.reveal_webdav_password,
            CloudSyncInputFocus::S3SecretKey => !self.reveal_s3_secret_key,
            CloudSyncInputFocus::TeamPassphrase => !self.reveal_team_passphrase,
            CloudSyncInputFocus::TeamUnlockPassphrase => !self.reveal_team_unlock_passphrase,
            _ => false,
        }
    }

    pub fn toggle_reveal(&mut self, f: CloudSyncInputFocus) {
        match f {
            CloudSyncInputFocus::Passphrase => self.reveal_passphrase = !self.reveal_passphrase,
            CloudSyncInputFocus::GithubPat => self.reveal_github_pat = !self.reveal_github_pat,
            CloudSyncInputFocus::WebDavPassword => {
                self.reveal_webdav_password = !self.reveal_webdav_password;
            }
            CloudSyncInputFocus::S3SecretKey => {
                self.reveal_s3_secret_key = !self.reveal_s3_secret_key;
            }
            CloudSyncInputFocus::TeamPassphrase => {
                self.reveal_team_passphrase = !self.reveal_team_passphrase;
            }
            CloudSyncInputFocus::TeamUnlockPassphrase => {
                self.reveal_team_unlock_passphrase = !self.reveal_team_unlock_passphrase;
            }
            _ => {}
        }
    }

    /// Commits any edited non-secret input values into `cfg` and secret input values into `secrets`.
    pub fn flush_to_state(&self, cfg: &mut CloudSyncConfig, secrets: &mut ProviderSecrets) -> bool {
        let mut cfg_changed = false;
        macro_rules! sync_field {
            ($dst:expr, $src:expr) => {
                if $dst != $src {
                    $dst = $src.to_string();
                    cfg_changed = true;
                }
            };
        }
        sync_field!(cfg.gist_id, self.gist_id.text().trim());
        sync_field!(cfg.gist_filename, self.gist_filename.text().trim());
        sync_field!(cfg.webdav_url, self.webdav_url.text().trim());
        sync_field!(cfg.webdav_path, self.webdav_path.text().trim());
        sync_field!(cfg.webdav_username, self.webdav_username.text().trim());
        sync_field!(cfg.s3_endpoint, self.s3_endpoint.text().trim());
        sync_field!(cfg.s3_region, self.s3_region.text().trim());
        sync_field!(cfg.s3_bucket, self.s3_bucket.text().trim());
        sync_field!(cfg.s3_object_key, self.s3_object_key.text().trim());
        sync_field!(cfg.s3_access_key_id, self.s3_access_key_id.text().trim());
        sync_field!(cfg.folder_path, self.folder_path.text().trim());
        sync_field!(cfg.folder_filename, self.folder_filename.text().trim());

        secrets.github_pat = self.github_pat.text().trim().to_string();
        secrets.webdav_password = self.webdav_password.text().to_string();
        secrets.s3_secret_access_key = self.s3_secret_key.text().trim().to_string();
        cfg_changed
    }
}

/// Shared synchronized state owned by [`CloudSyncCoordinator`].
pub struct CloudSyncSharedState {
    pub active: bool,
    pub config: CloudSyncConfig,
    pub config_root: PathBuf,
    /// Master encryption passphrase kept strictly in RAM (wiped on Lock / `deactivate()` / Drop).
    pub passphrase: Option<Zeroizing<String>>,
    /// Decrypted provider secrets kept strictly in RAM (wiped on Lock / `deactivate()` / Drop).
    pub secrets: ProviderSecrets,
    /// Authenticated AES-256-GCM ciphertext of session [`ProviderSecrets`] sealed under the sync
    /// passphrase when locking in memory-only mode (`remember_encrypted_credentials == false` or
    /// missing `config_root`). Never written to disk; wiped on `deactivate()`.
    pub sealed_session_secrets: Option<Vec<u8>>,
    /// Non-secret booleans indicating which credentials exist in `credentials.enc` or
    /// `sealed_session_secrets` so the UI never displays fake mask dots for empty fields.
    pub saved_secret_hints: SavedSecretHints,
    /// Monotonic counter incremented whenever in-memory secrets change.
    pub secrets_gen: u64,
    /// Generation most recently persisted to `credentials.enc`.
    pub persisted_secrets_gen: u64,
    pub inputs: CloudSyncInputs,
    pub status: SyncStatus,
    pub status_notice: Option<SyncNotice>,
    pub runtime: Option<tokio::runtime::Handle>,
    pub snapshot_provider: Option<Arc<dyn SettingsSnapshotProvider>>,
    /// Active Wave-1 `SyncContributorRegistry` synced from Core `ServiceRegistry`.
    pub sync_contributors: Option<Arc<SyncContributorRegistry>>,
    /// Core Pawsh command history service synced from `ServiceRegistry` (cleared on deactivate).
    pub history_service: Option<Arc<pawsh_core::HistoryService>>,
    /// Native OS (or injected test) [`CredentialStore`] for zero-disk SSH vault sync.
    pub credential_store: Arc<dyn CredentialStore>,
    /// Optional SSH directory override (defaults to `~/.ssh`).
    pub ssh_dir_override: Option<PathBuf>,
    /// Last synced base snapshot for true 3-way conflict resolution.
    pub last_synced_base: Option<SyncDocumentSnapshot>,
    /// Active interactive field-level conflict merge session.
    pub active_conflict: Option<ConflictSession>,
    /// Bounded encrypted revision history stores keyed by `vault_id` (`"personal"` or team ID).
    /// Populated lazily on first history/sync access rather than during UI startup.
    pub history_stores: BTreeMap<String, RevisionHistoryStore>,
    /// Vault IDs currently being loaded asynchronously off the UI thread.
    pub history_loading: BTreeSet<String>,
    pub active_history_vault_id: String,
    pub inspected_snapshot: Option<SnapshotInspectionView>,
    pub pending_rollback_id: Option<String>,
    /// Independent per-team-vault passphrases kept strictly in RAM (wiped on Lock/Drop).
    pub team_passphrases: BTreeMap<String, Zeroizing<String>>,
    pub team_statuses: BTreeMap<String, String>,
    pub team_synced_items: BTreeMap<String, Vec<TeamSyncedItemRecord>>,
    pub team_editor: Option<TeamVaultEditorState>,
    pub active_team_unlock_id: Option<String>,
    /// Monotonic counter incremented on every personal vault lock or unlock transition.
    pub vault_epoch: u64,
}

impl Default for CloudSyncSharedState {
    fn default() -> Self {
        Self {
            active: false,
            config: CloudSyncConfig::default(),
            config_root: PathBuf::new(),
            passphrase: None,
            secrets: ProviderSecrets::default(),
            sealed_session_secrets: None,
            saved_secret_hints: SavedSecretHints::default(),
            secrets_gen: 0,
            persisted_secrets_gen: 0,
            inputs: CloudSyncInputs::default(),
            status: SyncStatus::default(),
            status_notice: None,
            runtime: None,
            snapshot_provider: None,
            sync_contributors: None,
            history_service: None,
            credential_store: SystemCredentialStore::default_store(),
            ssh_dir_override: None,
            last_synced_base: None,
            active_conflict: None,
            history_stores: BTreeMap::new(),
            history_loading: BTreeSet::new(),
            active_history_vault_id: PERSONAL_VAULT_ID.to_string(),
            inspected_snapshot: None,
            pending_rollback_id: None,
            team_passphrases: BTreeMap::new(),
            team_statuses: BTreeMap::new(),
            team_synced_items: BTreeMap::new(),
            team_editor: None,
            active_team_unlock_id: None,
            vault_epoch: 0,
        }
    }
}

impl CloudSyncSharedState {
    pub fn credentials_vault_path(&self) -> PathBuf {
        self.config_root
            .join("plugins")
            .join(PLUGIN_ID)
            .join("credentials.enc")
    }

    pub fn has_encrypted_vault_on_disk(&self) -> bool {
        !self.config_root.as_os_str().is_empty() && self.credentials_vault_path().is_file()
    }

    pub fn has_saved_credentials(&self) -> bool {
        self.has_encrypted_vault_on_disk() || self.sealed_session_secrets.is_some()
    }

    pub fn has_unsaved_secrets(&self) -> bool {
        !self.secrets.is_empty()
            && (self.secrets_gen != self.persisted_secrets_gen
                || !self.has_encrypted_vault_on_disk())
    }

    pub fn mark_secrets_dirty(&mut self) {
        self.secrets_gen = self.secrets_gen.saturating_add(1);
    }

    /// Flushes UI inputs into `self.config` and `self.secrets`, merges unlocked `team_passphrases`,
    /// bumps `secrets_gen` when secrets changed, and returns `(config_changed, secrets_snapshot)`.
    pub fn collect_persistable_secrets(&mut self) -> (bool, ProviderSecrets) {
        let mut cfg = self.config.clone();
        let mut sec = self.secrets.clone();
        let cfg_changed = self.inputs.flush_to_state(&mut cfg, &mut sec);
        for (tid, tpass) in &self.team_passphrases {
            if !tpass.is_empty() {
                sec.team_passphrases.insert(tid.clone(), tpass.to_string());
            }
        }
        sec.team_passphrases
            .retain(|tid, pass| !pass.is_empty() && cfg.find_team_vault(tid).is_some());
        if sec != self.secrets {
            self.mark_secrets_dirty();
        }
        if cfg_changed {
            self.config = cfg;
        }
        self.secrets = sec.clone();
        (cfg_changed, sec)
    }

    pub fn is_unlocked(&self) -> bool {
        self.passphrase.is_some()
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.status, SyncStatus::Busy(_))
    }

    /// Returns `true` when the currently selected provider requires a credential that is empty in
    /// RAM right now.
    #[must_use]
    pub fn active_provider_missing_secret(&self) -> bool {
        match self.config.provider {
            ProviderKind::GitHubGist => self.secrets.github_pat.trim().is_empty(),
            ProviderKind::WebDav => {
                (self.config.webdav_auth_mode == WebDavAuthMode::Bearer
                    || !self.config.webdav_username.trim().is_empty())
                    && self.secrets.webdav_password.is_empty()
            }
            ProviderKind::S3 => self.secrets.s3_secret_access_key.trim().is_empty(),
            ProviderKind::LocalFolder => false,
        }
    }

    pub fn set_error_notice(&mut self, notice: SyncNotice, fallback: impl Into<String>) {
        let msg = fallback.into();
        if matches!(
            notice,
            SyncNotice::WrongPassphrase
                | SyncNotice::WeakPassphrase
                | SyncNotice::VaultLockedForSync
                | SyncNotice::VaultLockedForTest
                | SyncNotice::VaultLockedForSave
                | SyncNotice::VaultLockedForAction
        ) {
            tracing::warn!(provider = ?self.config.provider, ?notice, error = %msg, "cloud sync notice");
        } else {
            tracing::error!(provider = ?self.config.provider, ?notice, error = %msg, "cloud sync error");
        }
        self.status = SyncStatus::Error(msg);
        self.status_notice = Some(notice);
    }

    pub fn set_ready_notice(&mut self, notice: SyncNotice, fallback: impl Into<String>) {
        let msg = fallback.into();
        tracing::info!(provider = ?self.config.provider, ?notice, "cloud sync ready");
        self.status = SyncStatus::Ready(msg);
        self.status_notice = Some(notice);
    }

    pub fn set_synced_notice(
        &mut self,
        at: String,
        revision: u64,
        notice: SyncNotice,
        fallback: impl Into<String>,
    ) {
        let msg = fallback.into();
        tracing::info!(provider = ?self.config.provider, revision, ?notice, "cloud sync completed");
        self.status = SyncStatus::Synced {
            at,
            revision,
            message: msg,
        };
        self.status_notice = Some(notice);
    }

    pub fn set_raw_error(&mut self, err: impl Into<String>) {
        let msg = err.into();
        tracing::error!(provider = ?self.config.provider, error = %msg, "cloud sync error");
        self.status = SyncStatus::Error(msg);
        self.status_notice = None;
    }

    pub fn set_sync_error(&mut self, err: &SyncError) {
        let msg = err.to_string();
        tracing::error!(provider = ?self.config.provider, error = %msg, "cloud sync operation failed");
        self.status = SyncStatus::Error(msg);
        self.status_notice = SyncNotice::from_sync_error(err);
    }

    pub fn effective_ssh_dir(&self) -> Option<PathBuf> {
        self.ssh_dir_override.clone().or_else(default_ssh_dir)
    }

    pub fn discovered_contributors(&self) -> Vec<SyncScopeDescriptor> {
        self.sync_contributors
            .as_ref()
            .map_or_default(|reg| reg.list_descriptors())
    }

    /// Returns `true` when the active storage provider has minimum required settings/credentials
    /// to execute a sync push. Used to short-circuit `ConfigSaved` auto-sync work cleanly when
    /// cloud sync is unconfigured.
    #[inline]
    pub fn is_provider_configured(&self) -> bool {
        match self.config.provider {
            ProviderKind::GitHubGist => !self.secrets.github_pat.trim().is_empty(),
            ProviderKind::WebDav => !self.config.webdav_url.trim().is_empty(),
            ProviderKind::S3 => {
                !self.config.s3_endpoint.trim().is_empty()
                    && !self.config.s3_bucket.trim().is_empty()
                    && !self.config.s3_access_key_id.trim().is_empty()
                    && !self.secrets.s3_secret_access_key.trim().is_empty()
            }
            ProviderKind::LocalFolder => !self.config.folder_path.trim().is_empty(),
        }
    }

    pub fn ensure_history_store(
        &mut self,
        vault_id: &str,
        namespace: &str,
    ) -> &mut RevisionHistoryStore {
        let max_entries = self.config.max_history_snapshots;
        let path = (!self.config_root.as_os_str().is_empty())
            .then(|| history_file_path_for(&self.config_root, vault_id));
        if !self.history_stores.contains_key(vault_id) {
            let store = match path {
                Some(p) => {
                    match RevisionHistoryStore::load_checked(&p, vault_id, namespace, max_entries) {
                        Ok(s) => s,
                        Err(err) => {
                            tracing::error!(path = %p.display(), %err, "corrupted revision history file");
                            self.set_raw_error(err.to_string());
                            RevisionHistoryStore::new(vault_id, namespace, max_entries)
                        }
                    }
                }
                None => RevisionHistoryStore::new(vault_id, namespace, max_entries),
            };
            self.history_stores.insert(vault_id.to_string(), store);
        }
        self.history_stores
            .entry(vault_id.to_string())
            .or_insert_with(|| RevisionHistoryStore::new(vault_id, namespace, max_entries))
    }

    pub fn personal_history_count(&self) -> usize {
        self.history_stores
            .get(PERSONAL_VAULT_ID)
            .map_or(0, |s| s.entries.len())
    }

    /// Locks the vault by wiping all plaintext passphrases, secrets, conflict buffers, and input
    /// buffers from RAM. Encrypted disk (`credentials.enc`) and in-memory sealed session bytes
    /// (`sealed_session_secrets`) are preserved so unlocking restores provider credentials cleanly.
    pub fn lock(&mut self) {
        self.passphrase = None;
        self.vault_epoch = self.vault_epoch.wrapping_add(1);
        self.secrets = ProviderSecrets::default();
        self.team_passphrases.clear();
        if let Some(ref mut conflict) = self.active_conflict {
            conflict.wipe_secrets();
        }
        self.active_conflict = None;
        self.last_synced_base = None;
        self.inspected_snapshot = None;
        self.pending_rollback_id = None;
        self.active_team_unlock_id = None;
        if self
            .inputs
            .focused
            .is_some_and(CloudSyncInputFocus::is_secret)
        {
            self.inputs.focused = None;
        }
        self.inputs.clear_secrets();
        self.status = SyncStatus::Locked;
        self.status_notice = None;
    }

    /// Full shutdown wipe called on plugin deactivation: wipes all plaintext RAM secrets AND
    /// discards any in-memory sealed session ciphertext.
    pub fn lock_and_wipe_session(&mut self) {
        self.lock();
        self.sealed_session_secrets = None;
        self.saved_secret_hints = SavedSecretHints::default();
        self.secrets_gen = 0;
        self.persisted_secrets_gen = 0;
    }
}

/// Thread-safe coordinator shared between `CloudSyncPlugin`, `CloudSyncUiPlugin`, and `"pawsh-io"` tasks.
pub struct CloudSyncCoordinator {
    pub inner: RwLock<CloudSyncSharedState>,
    pub pending_actions: Mutex<Vec<PendingSyncAction>>,
    pub result_notify: Arc<Notify>,
    auto_sync_seq: Arc<AtomicU64>,
}

impl Default for CloudSyncCoordinator {
    fn default() -> Self {
        Self {
            inner: RwLock::new(CloudSyncSharedState::default()),
            pending_actions: Mutex::new(Vec::new()),
            result_notify: Arc::new(Notify::new()),
            auto_sync_seq: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl CloudSyncCoordinator {
    /// Injects an explicit [`CredentialStore`] (useful for deterministic testing).
    pub fn set_credential_store(&self, store: Arc<dyn CredentialStore>) {
        self.inner.write().credential_store = store;
    }

    /// Injects an explicit [`pawsh_core::HistoryService`] (useful for deterministic testing).
    pub fn set_history_service(&self, service: Option<Arc<pawsh_core::HistoryService>>) {
        self.inner.write().history_service = service;
    }

    pub fn sync_services(&self, services: &ServiceRegistry) {
        let mut st = self.inner.write();
        if st.runtime.is_none()
            && let Some(rt) = services.get::<AsyncRuntimeService>()
        {
            st.runtime = Some(rt.handle().clone());
        }
        if let Some(provider) = services.get::<Arc<dyn SettingsSnapshotProvider>>() {
            if st.config_root.as_os_str().is_empty() {
                st.config_root = provider.config_root();
            }
            st.snapshot_provider = Some(Arc::clone(provider.as_ref()));
        }
        if let Some(reg) = services.get::<SyncContributorRegistry>() {
            st.sync_contributors = Some(reg);
        }
        if let Some(hist) = services.get::<pawsh_core::HistoryService>() {
            st.history_service = Some(hist);
        }
    }

    pub fn push_async_actions(&self, actions: Vec<PendingSyncAction>) {
        if actions.is_empty() {
            return;
        }
        self.pending_actions.lock().extend(actions);
        self.result_notify.notify_one();
    }

    pub fn drain_pending_actions(&self) -> Vec<HostAction> {
        std::mem::take(&mut *self.pending_actions.lock())
            .into_iter()
            .map(PendingSyncAction::into_host_action)
            .collect()
    }

    /// Lazily loads the revision history store for `vault_id` asynchronously off the UI thread
    /// when a Tokio runtime handle is available, or synchronously in headless unit tests.
    /// No-op if the store is already cached or currently loading.
    pub fn ensure_history_store_async(self: &Arc<Self>, vault_id: String, namespace: String) {
        let (path, max_entries, runtime) = {
            let mut st = self.inner.write();
            if st.history_stores.contains_key(&vault_id) || st.history_loading.contains(&vault_id) {
                return;
            }
            let max_entries = st.config.max_history_snapshots;
            let path = (!st.config_root.as_os_str().is_empty())
                .then(|| history_file_path_for(&st.config_root, &vault_id));
            let Some(rt) = st.runtime.clone() else {
                // Headless fallback without an async runtime: load lazily on demand.
                st.ensure_history_store(&vault_id, &namespace);
                return;
            };
            st.history_loading.insert(vault_id.clone());
            (path, max_entries, rt)
        };

        let coord = Arc::clone(self);
        runtime.spawn_blocking(move || {
            let load_res = match path {
                Some(p) => {
                    RevisionHistoryStore::load_checked(&p, &vault_id, &namespace, max_entries)
                }
                None => Ok(RevisionHistoryStore::new(&vault_id, &namespace, max_entries)),
            };
            let should_notify = {
                let mut st = coord.inner.write();
                st.history_loading.remove(&vault_id);
                match load_res {
                    Ok(loaded) => {
                        let inserted = !st.history_stores.contains_key(&vault_id);
                        if inserted {
                            let has_entries = !loaded.entries.is_empty();
                            st.history_stores.insert(vault_id, loaded);
                            has_entries
                        } else {
                            false
                        }
                    }
                    Err(err) => {
                        tracing::error!(vault_id = %vault_id, %err, "failed to load encrypted revision history");
                        st.set_raw_error(err.to_string());
                        true
                    }
                }
            };
            if should_notify {
                coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
        });
    }

    /// Returns the monotonically incremented auto-sync schedule counter (for testing).
    #[inline]
    pub fn auto_sync_schedule_count(&self) -> u64 {
        self.auto_sync_seq.load(Ordering::Acquire)
    }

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
                    let _ = std::fs::remove_file(&vault_path);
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
        let pending_disk = {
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
            st.active = false;
            st.history_service = None;
            st.lock_and_wipe_session();
            save
        };
        if let Some((path, secrets, pass)) = pending_disk
            && let Err(err) = save_encrypted_credentials(&path, &secrets, &pass)
        {
            tracing::error!(
                path = %path.display(),
                %err,
                "failed to persist encrypted cloud-sync credentials during deactivation"
            );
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
                    let _ = std::fs::remove_file(&vault_path);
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
                let _ = std::fs::remove_file(&vault_path);
            }
            let mut st = self.inner.write();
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

    // --- Shared Team Vault Actions ---

    pub fn team_pull(self: &Arc<Self>, vault_id: String) -> Vec<HostAction> {
        let (cfg, secrets, team, team_pass, snap_provider, contributors, cred_store, runtime) = {
            let mut st = self.inner.write();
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
                st.runtime.clone(),
            )
        };

        let Some(rt) = runtime else {
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        rt.spawn(async move {
            let provider = match build_team_provider(&cfg, &secrets, &team) {
                Ok(p) => p,
                Err(err) => {
                    coord.fail_sync(err.to_string());
                    return;
                }
            };
            let local_table = snap_provider
                .as_ref()
                .map_or_default(|p| p.current_config_table().1);

            let res = execute_team_pull(
                provider.as_ref(),
                &team,
                &team_pass,
                &local_table,
                contributors.as_deref(),
                Some(cred_store.as_ref()),
                true,
            )
            .await;

            match res {
                Ok(TeamPullOutcome {
                    vault_id: vid,
                    empty: true,
                    ..
                }) => {
                    let mut st = coord.inner.write();
                    let msg = format!("Team vault '{}' has no remote snapshot yet", team.name);
                    st.team_statuses.insert(vid, msg.clone());
                    st.status = SyncStatus::Ready(msg);
                    drop(st);
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                }
                Ok(outcome) => {
                    let updated_cfg_toml = {
                        let mut st = coord.inner.write();
                        if let Some(tv) = st.config.find_team_vault_mut(&outcome.vault_id) {
                            tv.last_synced_hash.clone_from(&outcome.envelope_hash);
                            tv.last_synced_revision = outcome.revision;
                            tv.last_synced_at.clone_from(&outcome.updated_at);
                            tv.last_remote_etag.clone_from(&outcome.etag);
                            tv.synced_host_ids.clone_from(&outcome.synced_host_ids);
                            tv.synced_tunnel_ids.clone_from(&outcome.synced_tunnel_ids);
                            tv.synced_snippet_ids
                                .clone_from(&outcome.synced_snippet_ids);
                        }
                        st.team_synced_items
                            .insert(outcome.vault_id.clone(), outcome.synced_items.clone());
                        let msg = format!(
                            "Pulled team vault '{}' (rev {}, {} items)",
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
                    coord.push_async_actions(actions);
                }
                Err(err) => {
                    coord
                        .inner
                        .write()
                        .team_statuses
                        .insert(vault_id, err.to_string());
                    coord.fail_sync(err.to_string());
                }
            }
        });

        vec![HostAction::NotifyPluginUi]
    }

    pub fn team_push(self: &Arc<Self>, vault_id: String, force: bool) -> Vec<HostAction> {
        let (cfg, secrets, team, team_pass, snap_provider, contributors, cred_store, runtime) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let Some(team) = st.config.find_team_vault(&vault_id).cloned() else {
                st.set_raw_error(format!("Team vault '{vault_id}' not found"));
                return vec![HostAction::NotifyPluginUi];
            };
            // Immediate UI-layer ReadOnly policy block (in addition to engine-layer enforcement!)
            if team.role == TeamVaultRole::ReadOnly {
                let err_msg = format!(
                    "Team vault '{}' is Read-Only; remote pushes are blocked by access policy",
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
                st.runtime.clone(),
            )
        };

        let Some(rt) = runtime else {
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        rt.spawn(async move {
            let provider = match build_team_provider(&cfg, &secrets, &team) {
                Ok(p) => p,
                Err(err) => {
                    coord.fail_sync(err.to_string());
                    return;
                }
            };
            let local_table = snap_provider
                .as_ref()
                .map_or_default(|p| p.current_config_table().1);

            let shared_creds = if team.categories.shared_credentials {
                match export_ssh_credentials_in_memory(
                    cred_store.as_ref(),
                    &local_table,
                    &[],
                    false,
                )
                .await
                {
                    Ok(creds) => creds,
                    Err(err) => {
                        coord
                            .inner
                            .write()
                            .team_statuses
                            .insert(vault_id, err.clone());
                        coord.fail_sync(err);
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
                    coord.fail_sync(err.to_string());
                    return;
                }
            };

            let res = execute_team_push(
                provider.as_ref(),
                &cfg,
                &team,
                &team_pass,
                &payload,
                force,
                team.kdf_profile.params(),
            )
            .await;

            match res {
                Ok(TeamPushOutcome::Pushed {
                    vault_id: vid,
                    envelope_hash,
                    revision,
                    updated_at,
                    etag,
                    ..
                }) => {
                    let updated_toml = {
                        let mut st = coord.inner.write();
                        if let Some(tv) = st.config.find_team_vault_mut(&vid) {
                            tv.last_synced_hash = Some(envelope_hash);
                            tv.last_synced_revision = revision;
                            tv.last_synced_at = Some(updated_at.clone());
                            tv.last_remote_etag = etag;
                        }
                        let msg = format!("Pushed team vault '{}' (rev {revision})", team.name);
                        st.team_statuses.insert(vid, msg.clone());
                        st.status = SyncStatus::Synced {
                            at: updated_at,
                            revision,
                            message: msg,
                        };
                        st.config.to_toml()
                    };
                    coord.push_async_actions(vec![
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
                    let mut st = coord.inner.write();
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
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                }
                Err(err) => {
                    coord
                        .inner
                        .write()
                        .team_statuses
                        .insert(vault_id, err.to_string());
                    coord.fail_sync(err.to_string());
                }
            }
        });

        vec![HostAction::NotifyPluginUi]
    }

    /// Saves the currently open Team Vault Editor modal into `config.team_vaults`.
    pub fn save_team_editor(self: &Arc<Self>) -> Vec<HostAction> {
        let (save, should_persist) = {
            let mut st = self.inner.write();
            let Some(editor) = st.team_editor.clone() else {
                return vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
            };

            let raw_name = st.inputs.team_name.text().trim().to_string();
            let raw_id = st.inputs.team_vault_id.text().trim().to_string();
            let raw_pass = st.inputs.team_passphrase.text().to_string();
            let folder_override = st.inputs.team_folder_override.text().trim().to_string();
            let gist_override = st.inputs.team_gist_override.text().trim().to_string();

            if raw_name.is_empty() {
                if let Some(ref mut ed) = st.team_editor {
                    ed.validation_error = Some("Team vault name must not be empty".to_string());
                }
                return vec![HostAction::NotifyPluginUi];
            }
            if !editor.categories.any_selected() {
                if let Some(ref mut ed) = st.team_editor {
                    ed.validation_error =
                        Some("Select at least one team sync category".to_string());
                }
                return vec![HostAction::NotifyPluginUi];
            }
            if !raw_pass.is_empty()
                && let Err(err) = validate_passphrase(&raw_pass)
            {
                if let Some(ref mut ed) = st.team_editor {
                    ed.validation_error = Some(err.to_string());
                }
                return vec![HostAction::NotifyPluginUi];
            }

            let vault_id = if let Some(ref existing) = editor.editing_vault_id {
                existing.clone()
            } else if raw_id.is_empty() {
                sanitize_vault_id(&raw_name.to_ascii_lowercase().replace(' ', "-"))
            } else {
                sanitize_vault_id(&raw_id)
            };

            let folder_opt = (!folder_override.is_empty()).then_some(folder_override);
            let gist_opt = (!gist_override.is_empty()).then_some(gist_override);

            if let Some(existing) = st.config.find_team_vault_mut(&vault_id) {
                existing.name = raw_name;
                existing.role = editor.role;
                existing.categories = editor.categories;
                existing.cipher = editor.cipher;
                existing.folder_override = folder_opt;
                existing.gist_id_override = gist_opt;
            } else {
                let mut tv = TeamVaultConfig {
                    vault_id: vault_id.clone(),
                    name: raw_name,
                    enabled: true,
                    role: editor.role,
                    categories: editor.categories,
                    cipher: editor.cipher,
                    kdf_profile: st.config.vault_kdf_profile,
                    folder_override: folder_opt,
                    gist_id_override: gist_opt,
                    ..TeamVaultConfig::default()
                };
                tv.sanitize();
                st.config.team_vaults.push(tv);
            }

            let mut pass_updated = false;
            if !raw_pass.is_empty() {
                st.team_passphrases
                    .insert(vault_id.clone(), Zeroizing::new(raw_pass.clone()));
                st.secrets.team_passphrases.insert(vault_id, raw_pass);
                st.mark_secrets_dirty();
                pass_updated = true;
            }
            st.inputs.team_passphrase.zeroize_and_clear();
            st.inputs.focused = None;
            st.team_editor = None;

            let save = HostAction::SavePluginConfig {
                plugin_id: PluginId::from(PLUGIN_ID),
                config: st.config.to_toml(),
            };
            let persist =
                pass_updated && st.is_unlocked() && st.config.remember_encrypted_credentials;
            (save, persist)
        };
        if should_persist {
            self.persist_credentials_quietly();
        }
        vec![save, HostAction::CloseOverlay, HostAction::NotifyPluginUi]
    }

    async fn record_history_entry_async(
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

    /// Schedules a debounced automatic push when `auto_sync == true`, the vault is unlocked,
    /// scopes are enabled, and the active provider is configured.
    pub fn schedule_auto_sync(self: &Arc<Self>) {
        let (debounce_secs, runtime) = {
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
            (
                st.config.auto_sync_debounce_secs.clamp(2, 120),
                st.runtime.clone(),
            )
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
        rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(debounce_secs)).await;
            if seq_ref.load(Ordering::Acquire) != seq {
                return;
            }
            let actions = coord.push_now(false);
            if !actions.is_empty() {
                coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
            }
        });
    }

    fn fail_sync(&self, err: String) {
        self.inner.write().set_raw_error(err);
        self.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
    }
}

pub(crate) enum PushOutcome {
    Pushed {
        envelope_hash: String,
        revision: u64,
        updated_at: String,
        etag: Option<String>,
        created_gist_id: Option<String>,
        pushed_snapshot: Option<SyncDocumentSnapshot>,
    },
    Conflict {
        remote_device: String,
        remote_updated_at: String,
        remote_revision: u64,
        remote_hash: String,
        conflict_session: Option<Box<ConflictSession>>,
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
    },
    Error(String),
}

async fn capture_local_snapshot(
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

fn decrypt_remote_to_snapshot(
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
        force,
        kdf_params,
        kdf_params == KdfParams::PRODUCTION,
    )
    .await
}

#[allow(
    clippy::too_many_arguments,
    reason = "push orchestration threads provider, config, passphrase, snapshot, optional vaults/contributors/history, and KDF settings"
)]
pub(crate) async fn execute_push_full(
    provider: &dyn SyncProvider,
    cfg: &CloudSyncConfig,
    passphrase: &Zeroizing<String>,
    snap_provider: &dyn SettingsSnapshotProvider,
    contributors: Option<&SyncContributorRegistry>,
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

    let history_snapshot = if cfg.scopes.history {
        let Some(svc) = history_service else {
            return PushOutcome::Error(
                "command history service is unavailable for encrypted history sync".to_string(),
            );
        };
        match svc
            .export_sync_snapshot(
                pawsh_core::MAX_SYNC_HISTORY_RECORDS,
                pawsh_core::u64_to_i64_sat(pawsh_core::unix_epoch_ms()),
            )
            .await
        {
            Ok(snap) => Some(snap),
            Err(err) => {
                return PushOutcome::Error(format!(
                    "failed to export command history for sync: {err}"
                ));
            }
        }
    } else {
        None
    };

    let scopes = cfg.scopes;
    let updated_at = Timestamp::now().to_string();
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

            if scopes.encrypted_vault || scopes.history {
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
    history: Option<pawsh_core::HistorySyncSnapshot>,
    credentials: Vec<VaultCredentialItem>,
    ssh_keys: Vec<VaultSshKeyPair>,
    contributors: BTreeMap<String, VaultContributorScopeData>,
    pulled_snapshot: SyncDocumentSnapshot,
}

#[allow(
    clippy::too_many_arguments,
    reason = "pull orchestration threads provider, config, passphrase, snapshot, optional vaults/contributors/history, and KDF policy"
)]
pub(crate) async fn execute_pull_full(
    provider: &dyn SyncProvider,
    cfg: &CloudSyncConfig,
    passphrase: &Zeroizing<String>,
    snap_provider: &dyn SettingsSnapshotProvider,
    contributors: Option<&SyncContributorRegistry>,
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

            let history = dec.history.take();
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
                history,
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
            history: None,
            credentials: Vec::new(),
            ssh_keys: Vec::new(),
            contributors: BTreeMap::new(),
            pulled_snapshot,
        })
    })
    .await;

    let decoded = match dec_res {
        Ok(Ok(d)) => d,
        Ok(Err(err)) => return PullOutcome::Error(err),
        Err(err) => return PullOutcome::Error(err.to_string()),
    };

    // Apply opted-in encrypted history scope idempotently AFTER AEAD verification succeeded!
    if scopes.history
        && let Some(history_snap) = decoded.history
    {
        let Some(svc) = history_service else {
            return PullOutcome::Error(
                "command history service is unavailable to merge synced history".to_string(),
            );
        };
        match svc.merge_sync_snapshot(history_snap).await {
            Ok(stats) => {
                tracing::info!(
                    incoming = stats.incoming,
                    inserted = stats.inserted,
                    deduplicated = stats.deduplicated,
                    pruned = stats.pruned,
                    "merged encrypted command history snapshot from cloud sync"
                );
            }
            Err(err) => {
                return PullOutcome::Error(format!(
                    "failed to merge synced command history: {err}"
                ));
            }
        }
    }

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

    let contributor_actions = if scopes.encrypted_vault
        && scopes.vault_plugin_scopes
        && !decoded.contributors.is_empty()
        && let Some(reg) = contributors
    {
        match import_contributor_scopes(reg, &decoded.contributors, cfg) {
            Ok(actions) => actions
                .into_iter()
                .filter_map(PendingSyncAction::from_contributor_action)
                .collect(),
            Err(err) => return PullOutcome::Error(err),
        }
    } else {
        Vec::new()
    };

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
    }
}

/// Helper locating `<config_root>/plugins/pawsh.cloud_sync/credentials.enc`.
pub fn credentials_vault_path_for(config_root: &Path) -> PathBuf {
    config_root
        .join("plugins")
        .join(PLUGIN_ID)
        .join("credentials.enc")
}

/// Helper building overlay IDs for conflict diff / revision history modals.
#[inline]
pub fn conflict_diff_overlay_id() -> OverlayId {
    OverlayId::from(OVERLAY_CONFLICT_DIFF)
}

#[inline]
pub fn revision_history_overlay_id() -> OverlayId {
    OverlayId::from(OVERLAY_REVISION_HISTORY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::folder::LocalFolderProvider;
    use pawsh_ssh::credentials::{CredentialKey, InMemoryCredentialStore, SecretString};

    struct MockSnapshotProvider {
        table: toml::Table,
        root: PathBuf,
    }

    impl SettingsSnapshotProvider for MockSnapshotProvider {
        fn current_config_table(&self) -> (u64, toml::Table) {
            (1, self.table.clone())
        }

        fn config_root(&self) -> PathBuf {
            self.root.clone()
        }
    }

    #[tokio::test]
    async fn end_to_end_push_conflict_detection_force_push_and_pull() {
        let sync_dir =
            std::env::temp_dir().join(format!("pawsh-e2e-sync-{}", uuid::Uuid::new_v4()));
        let dev_a_root =
            std::env::temp_dir().join(format!("pawsh-e2e-deva-{}", uuid::Uuid::new_v4()));
        let dev_b_root =
            std::env::temp_dir().join(format!("pawsh-e2e-devb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dev_a_root).unwrap();
        std::fs::create_dir_all(&dev_b_root).unwrap();

        let provider =
            LocalFolderProvider::new(&sync_dir.to_string_lossy(), "pawsh-sync-v1.json").unwrap();
        let pass = Zeroizing::new("super-secret-passphrase-42".to_string());

        // Device A pushes initial config.
        let mut cfg_a = CloudSyncConfig {
            device_name: "laptop-a".to_string(),
            ..CloudSyncConfig::default()
        };
        let snap_a = MockSnapshotProvider {
            table: toml::from_str(
                r#"
[terminal]
font_size = 15.5
[plugins.settings."pawsh.themes"]
active_theme = "nord"
"#,
            )
            .unwrap(),
            root: dev_a_root.clone(),
        };

        let PushOutcome::Pushed {
            envelope_hash: hash_1,
            revision: rev_1,
            ..
        } = execute_push(
            &provider,
            &cfg_a,
            &pass,
            &snap_a,
            false,
            KdfParams::TEST_FAST,
        )
        .await
        else {
            panic!("expected initial push to succeed");
        };
        assert_eq!(rev_1, 1);
        cfg_a.last_synced_hash = Some(hash_1.clone());
        cfg_a.last_synced_revision = rev_1;

        // Device B tries to push without pulling -> MUST conflict AND populate ConflictSession!
        let mut cfg_b = CloudSyncConfig {
            device_name: "desktop-b".to_string(),
            ..CloudSyncConfig::default()
        };
        let snap_b = MockSnapshotProvider {
            table: toml::from_str(
                r#"
[terminal]
font_size = 12.0
[plugins.settings."pawsh.themes"]
active_theme = "dracula"
"#,
            )
            .unwrap(),
            root: dev_b_root.clone(),
        };

        let conflict = execute_push(
            &provider,
            &cfg_b,
            &pass,
            &snap_b,
            false,
            KdfParams::TEST_FAST,
        )
        .await;
        match conflict {
            PushOutcome::Conflict {
                remote_revision: 1,
                conflict_session: Some(cs),
                ..
            } => {
                assert!(cs.conflicts.iter().any(|c| c.field_path == "font_size"));
            }
            _ => panic!("expected conflict with populated field-level ConflictSession"),
        }

        // Device B pulls Device A's encrypted config cleanly.
        let PullOutcome::Pulled {
            merged_config,
            envelope_hash: pulled_hash,
            revision: pulled_rev,
            remote_device,
            ..
        } = execute_pull(&provider, &cfg_b, &pass, &snap_b, false).await
        else {
            panic!("expected pull to succeed");
        };
        assert_eq!(pulled_hash, hash_1);
        assert_eq!(pulled_rev, 1);
        assert_eq!(remote_device, "laptop-a");
        assert_eq!(
            merged_config["terminal"]["font_size"].as_float(),
            Some(15.5)
        );
        assert_eq!(
            merged_config["plugins"]["settings"]["pawsh.themes"]["active_theme"].as_str(),
            Some("nord")
        );

        // Device B records synced hash and pushes revision 2 without conflict.
        cfg_b.last_synced_hash = Some(pulled_hash);
        cfg_b.last_synced_revision = pulled_rev;
        let PushOutcome::Pushed {
            revision: rev_2, ..
        } = execute_push(
            &provider,
            &cfg_b,
            &pass,
            &snap_b,
            false,
            KdfParams::TEST_FAST,
        )
        .await
        else {
            panic!("expected rev 2 push to succeed");
        };
        assert_eq!(rev_2, 2);

        // Device A (stale hash_1) pushes -> detects conflict, then force-pushes rev 3!
        assert!(matches!(
            execute_push(
                &provider,
                &cfg_a,
                &pass,
                &snap_a,
                false,
                KdfParams::TEST_FAST
            )
            .await,
            PushOutcome::Conflict {
                remote_revision: 2,
                ..
            }
        ));
        let PushOutcome::Pushed {
            revision: rev_3, ..
        } = execute_push(
            &provider,
            &cfg_a,
            &pass,
            &snap_a,
            true,
            KdfParams::TEST_FAST,
        )
        .await
        else {
            panic!("expected force push rev 3 to succeed");
        };
        assert_eq!(rev_3, 3);

        let _ = std::fs::remove_dir_all(&sync_dir);
        let _ = std::fs::remove_dir_all(&dev_a_root);
        let _ = std::fs::remove_dir_all(&dev_b_root);
    }

    #[tokio::test]
    async fn end_to_end_opt_in_encrypted_vault_syncs_ssh_credentials_and_rejects_wrong_passphrase()
    {
        let sync_dir =
            std::env::temp_dir().join(format!("pawsh-e2e-vault-{}", uuid::Uuid::new_v4()));
        let dev_a_root =
            std::env::temp_dir().join(format!("pawsh-e2e-va-{}", uuid::Uuid::new_v4()));
        let dev_b_root =
            std::env::temp_dir().join(format!("pawsh-e2e-vb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dev_a_root).unwrap();
        std::fs::create_dir_all(&dev_b_root).unwrap();

        let provider =
            LocalFolderProvider::new(&sync_dir.to_string_lossy(), "pawsh-vault-v2.json").unwrap();
        let pass = Zeroizing::new("vault-e2e-master-passphrase".to_string());

        let cred_store_a = InMemoryCredentialStore::new();
        let cred_key = CredentialKey::password("prod.cluster.local", 22, "deploy");
        cred_store_a
            .store(&cred_key, &SecretString::new("super-secret-prod-pw-777"))
            .await
            .unwrap();

        let mut cfg_a = CloudSyncConfig::default();
        cfg_a.scopes.encrypted_vault = true;
        cfg_a.scopes.vault_ssh_credentials = true;
        let snap_a = MockSnapshotProvider {
            table: toml::from_str(
                r#"
[[plugins.settings."pawsh.ssh".hosts]]
id = "prod-1"
name = "Prod Cluster"
host = "prod.cluster.local"
port = 22
username = "deploy"
"#,
            )
            .unwrap(),
            root: dev_a_root.clone(),
        };

        let pushed = execute_push_full(
            &provider,
            &cfg_a,
            &pass,
            &snap_a,
            None,
            None,
            Some(&cred_store_a),
            None,
            None,
            false,
            KdfParams::TEST_FAST,
            false,
        )
        .await;
        assert!(matches!(pushed, PushOutcome::Pushed { revision: 1, .. }));

        // Verify remote file on disk contains ZERO plaintext secret!
        let on_disk = std::fs::read_to_string(sync_dir.join("pawsh-vault-v2.json")).unwrap();
        assert!(!on_disk.contains("super-secret-prod-pw-777"));
        assert!(!on_disk.contains("prod.cluster.local"));

        // Pull with wrong passphrase MUST fail without corrupting Device B's local credential!
        let cred_store_b = InMemoryCredentialStore::new();
        cred_store_b
            .store(&cred_key, &SecretString::new("existing-device-b-secret"))
            .await
            .unwrap();
        let snap_b = MockSnapshotProvider {
            table: toml::Table::new(),
            root: dev_b_root.clone(),
        };
        let wrong_pull = execute_pull_full(
            &provider,
            &cfg_a,
            &Zeroizing::new("wrong-passphrase-abc".to_string()),
            &snap_b,
            None,
            None,
            Some(&cred_store_b),
            None,
            false,
        )
        .await;
        assert!(matches!(wrong_pull, PullOutcome::Error(_)));
        assert_eq!(
            cred_store_b.peek_sync(&cred_key).unwrap().expose(),
            "existing-device-b-secret"
        );

        // Pull with correct passphrase restores credential strictly in memory!
        let ok_pull = execute_pull_full(
            &provider,
            &cfg_a,
            &pass,
            &snap_b,
            None,
            None,
            Some(&cred_store_b),
            None,
            false,
        )
        .await;
        assert!(matches!(ok_pull, PullOutcome::Pulled { revision: 1, .. }));
        assert_eq!(
            cred_store_b.peek_sync(&cred_key).unwrap().expose(),
            "super-secret-prod-pw-777"
        );

        let _ = std::fs::remove_dir_all(&sync_dir);
        let _ = std::fs::remove_dir_all(&dev_a_root);
        let _ = std::fs::remove_dir_all(&dev_b_root);
    }

    fn sample_multi_provider_config() -> CloudSyncConfig {
        CloudSyncConfig {
            provider: ProviderKind::S3,
            s3_endpoint: "http://10.0.0.100:9001".to_string(),
            s3_region: "auto".to_string(),
            s3_bucket: "backup-desktop".to_string(),
            s3_object_key: "pawsh-sync".to_string(),
            s3_access_key_id: "S0CE2719GbTSJ3P2aYsT".to_string(),
            s3_force_path_style: true,
            s3_allow_insecure_http: true,
            webdav_url: "https://dav.example.com/remote.php/dav/files/alice".to_string(),
            webdav_path: "pawsh-sync-v1.json".to_string(),
            webdav_username: "alice".to_string(),
            webdav_auth_mode: WebDavAuthMode::Basic,
            gist_id: "gist-12345".to_string(),
            gist_filename: "pawsh-sync-v1.json".to_string(),
            team_vaults: vec![TeamVaultConfig {
                vault_id: "sre-prod".to_string(),
                name: "SRE Prod".to_string(),
                ..TeamVaultConfig::default()
            }],
            ..CloudSyncConfig::default()
        }
    }

    fn assert_all_providers_build(cfg_base: &CloudSyncConfig, secrets: &ProviderSecrets) {
        let mut s3_cfg = cfg_base.clone();
        s3_cfg.provider = ProviderKind::S3;
        assert!(
            build_provider(&s3_cfg, secrets).is_ok(),
            "S3 provider must build after unlock"
        );

        let mut dav_cfg = cfg_base.clone();
        dav_cfg.provider = ProviderKind::WebDav;
        assert!(
            build_provider(&dav_cfg, secrets).is_ok(),
            "WebDAV provider must build after unlock"
        );

        let mut gist_cfg = cfg_base.clone();
        gist_cfg.provider = ProviderKind::GitHubGist;
        assert!(
            build_provider(&gist_cfg, secrets).is_ok(),
            "GitHub Gist provider must build after unlock"
        );
    }

    #[test]
    fn disk_mode_lock_and_unlock_preserves_s3_webdav_gist_and_team_credentials() {
        let root = std::env::temp_dir().join(format!("pawsh-lock-disk-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        let coord = Arc::new(CloudSyncCoordinator::default());
        let cfg = sample_multi_provider_config();
        {
            let mut st = coord.inner.write();
            st.active = true;
            st.config_root = root.clone();
            st.config = cfg.clone();
            st.config.remember_encrypted_credentials = true;
            st.inputs.sync_from_config(&cfg);
            st.inputs.passphrase.set_text("master-pass-2026");
        }

        // 1. Unlock vault, then enter S3/WebDAV/Gist/Team secrets (without pushing first!).
        coord.unlock_vault();
        assert!(coord.inner.read().is_unlocked());
        {
            let mut st = coord.inner.write();
            st.inputs
                .s3_secret_key
                .set_text("s3-secret-key-super-secret-01");
            st.inputs.webdav_password.set_text("webdav-app-password-02");
            st.inputs.github_pat.set_text("ghp_github_gist_token_03");
            st.team_passphrases.insert(
                "sre-prod".to_string(),
                Zeroizing::new("team-sre-passphrase-04".to_string()),
            );
            st.mark_secrets_dirty();
        }

        // 2. Lock vault -> must persist credentials.enc atomically BEFORE wiping RAM!
        coord.lock_vault();
        {
            let st = coord.inner.read();
            assert!(!st.is_unlocked());
            assert!(st.passphrase.is_none());
            assert!(st.secrets.is_empty());
            assert!(st.team_passphrases.is_empty());
            assert!(st.inputs.s3_secret_key.is_empty());
            assert!(st.inputs.webdav_password.is_empty());
            assert!(st.inputs.github_pat.is_empty());
            assert!(st.has_encrypted_vault_on_disk());
            assert!(st.sealed_session_secrets.is_none());
            assert!(st.saved_secret_hints.s3_secret_access_key);
            assert!(st.saved_secret_hints.webdav_password);
            assert!(st.saved_secret_hints.github_pat);
            assert!(st.saved_secret_hints.team_vault_ids.contains("sre-prod"));
            assert_eq!(st.status, SyncStatus::Locked);
        }

        // Verify disk file has ZERO plaintext secret strings.
        let disk_raw = std::fs::read_to_string(credentials_vault_path_for(&root)).unwrap();
        assert!(!disk_raw.contains("s3-secret-key-super-secret-01"));
        assert!(!disk_raw.contains("webdav-app-password-02"));
        assert!(!disk_raw.contains("ghp_github_gist_token_03"));
        assert!(!disk_raw.contains("team-sre-passphrase-04"));

        // 3. Attempting TestConnection / PushNow / PullNow while locked gives actionable notices.
        coord.test_connection();
        assert_eq!(
            coord.inner.read().status_notice,
            Some(SyncNotice::VaultLockedForTest)
        );
        coord.push_now(false);
        assert_eq!(
            coord.inner.read().status_notice,
            Some(SyncNotice::VaultLockedForSync)
        );
        coord.pull_now();
        assert_eq!(
            coord.inner.read().status_notice,
            Some(SyncNotice::VaultLockedForSync)
        );

        // 4. Wrong passphrase fails cleanly without unlocking.
        coord
            .inner
            .write()
            .inputs
            .passphrase
            .set_text("wrong-passphrase-999");
        coord.unlock_vault();
        assert!(!coord.inner.read().is_unlocked());
        assert_eq!(
            coord.inner.read().status_notice,
            Some(SyncNotice::WrongPassphrase)
        );

        // 5. Right passphrase unlocks & restores ALL provider + team credentials!
        coord
            .inner
            .write()
            .inputs
            .passphrase
            .set_text("master-pass-2026");
        coord.unlock_vault();
        {
            let st = coord.inner.read();
            assert!(st.is_unlocked());
            assert_eq!(
                st.status_notice,
                Some(SyncNotice::VaultUnlockedRestoredDisk)
            );
            assert_eq!(
                st.secrets.s3_secret_access_key,
                "s3-secret-key-super-secret-01"
            );
            assert_eq!(
                st.inputs.s3_secret_key.text(),
                "s3-secret-key-super-secret-01"
            );
            assert_eq!(st.secrets.webdav_password, "webdav-app-password-02");
            assert_eq!(st.inputs.webdav_password.text(), "webdav-app-password-02");
            assert_eq!(st.secrets.github_pat, "ghp_github_gist_token_03");
            assert_eq!(st.inputs.github_pat.text(), "ghp_github_gist_token_03");
            assert_eq!(
                st.team_passphrases.get("sre-prod").map(|p| p.as_str()),
                Some("team-sre-passphrase-04")
            );
            assert!(st.is_provider_configured());
            assert_all_providers_build(&st.config, &st.secrets);
        }

        // 6. Simulate app restart with a brand-new coordinator pointing at the same config_root.
        let coord2 = Arc::new(CloudSyncCoordinator::default());
        {
            let mut st = coord2.inner.write();
            st.active = true;
            st.config_root = root.clone();
            st.config = cfg.clone();
            st.inputs.sync_from_config(&cfg);
            assert!(st.has_encrypted_vault_on_disk());
            assert!(
                st.saved_secret_hints
                    .has_secret_for(CloudSyncInputFocus::S3SecretKey, true)
            );
            st.inputs.passphrase.set_text("master-pass-2026");
        }
        coord2.unlock_vault();
        {
            let st = coord2.inner.read();
            assert!(st.is_unlocked());
            assert_eq!(
                st.secrets.s3_secret_access_key,
                "s3-secret-key-super-secret-01"
            );
            assert_eq!(st.secrets.webdav_password, "webdav-app-password-02");
            assert_eq!(st.secrets.github_pat, "ghp_github_gist_token_03");
            assert_all_providers_build(&st.config, &st.secrets);
        }

        // 7. Editing secret while unlocked -> lock -> unlock preserves the NEW secret.
        {
            let mut st = coord2.inner.write();
            st.inputs.s3_secret_key.set_text("s3-rotated-secret-v2");
            st.mark_secrets_dirty();
        }
        coord2.lock_vault();
        coord2
            .inner
            .write()
            .inputs
            .passphrase
            .set_text("master-pass-2026");
        coord2.unlock_vault();
        {
            let st = coord2.inner.read();
            assert_eq!(st.secrets.s3_secret_access_key, "s3-rotated-secret-v2");
            assert_eq!(st.inputs.s3_secret_key.text(), "s3-rotated-secret-v2");
            assert_all_providers_build(&st.config, &st.secrets);
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn memory_only_mode_lock_and_unlock_preserves_credentials_without_touching_disk() {
        let root = std::env::temp_dir().join(format!("pawsh-lock-ram-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        let coord = Arc::new(CloudSyncCoordinator::default());
        let mut cfg = sample_multi_provider_config();
        cfg.remember_encrypted_credentials = false;
        {
            let mut st = coord.inner.write();
            st.active = true;
            st.config_root = root.clone();
            st.config = cfg.clone();
            st.inputs.sync_from_config(&cfg);
            st.inputs.passphrase.set_text("session-master-pass-88");
        }

        // 1. Unlock in memory-only mode and configure S3 + WebDAV + GitHub Gist secrets.
        coord.unlock_vault();
        {
            let mut st = coord.inner.write();
            assert!(st.is_unlocked());
            st.inputs.s3_secret_key.set_text("ram-only-s3-secret");
            st.inputs.webdav_password.set_text("ram-only-dav-pass");
            st.inputs.github_pat.set_text("ghp_ram_only_token");
            st.mark_secrets_dirty();
        }

        // 2. Lock vault -> must NOT create credentials.enc, MUST wipe plaintext RAM, MUST seal in-memory!
        coord.lock_vault();
        assert!(!credentials_vault_path_for(&root).exists());
        {
            let st = coord.inner.read();
            assert!(!st.is_unlocked());
            assert!(st.passphrase.is_none());
            assert!(st.secrets.is_empty());
            assert!(st.inputs.s3_secret_key.is_empty());
            assert!(st.inputs.webdav_password.is_empty());
            assert!(st.inputs.github_pat.is_empty());
            let sealed = st
                .sealed_session_secrets
                .as_ref()
                .expect("session secrets must be sealed encrypted in memory");
            let sealed_str = String::from_utf8_lossy(sealed);
            assert!(!sealed_str.contains("ram-only-s3-secret"));
            assert!(!sealed_str.contains("ram-only-dav-pass"));
            assert!(!sealed_str.contains("ghp_ram_only_token"));
            assert!(st.has_saved_credentials());
            assert!(st.saved_secret_hints.s3_secret_access_key);
        }

        // 3. Wrong passphrase fails and preserves the sealed blob.
        coord
            .inner
            .write()
            .inputs
            .passphrase
            .set_text("wrong-session-pass");
        coord.unlock_vault();
        assert!(!coord.inner.read().is_unlocked());
        assert_eq!(
            coord.inner.read().status_notice,
            Some(SyncNotice::WrongPassphrase)
        );
        assert!(coord.inner.read().sealed_session_secrets.is_some());

        // 4. Correct passphrase restores all 3 provider secrets cleanly without disk persistence!
        coord
            .inner
            .write()
            .inputs
            .passphrase
            .set_text("session-master-pass-88");
        coord.unlock_vault();
        assert!(!credentials_vault_path_for(&root).exists());
        {
            let st = coord.inner.read();
            assert!(st.is_unlocked());
            assert_eq!(
                st.status_notice,
                Some(SyncNotice::VaultUnlockedRestoredSession)
            );
            assert_eq!(st.secrets.s3_secret_access_key, "ram-only-s3-secret");
            assert_eq!(st.inputs.s3_secret_key.text(), "ram-only-s3-secret");
            assert_eq!(st.secrets.webdav_password, "ram-only-dav-pass");
            assert_eq!(st.inputs.webdav_password.text(), "ram-only-dav-pass");
            assert_eq!(st.secrets.github_pat, "ghp_ram_only_token");
            assert_eq!(st.inputs.github_pat.text(), "ghp_ram_only_token");
            assert_all_providers_build(&st.config, &st.secrets);
        }

        // 5. Deactivation wipes both RAM and in-memory sealed session bytes and still writes no file.
        coord.lock_vault();
        assert!(coord.inner.read().sealed_session_secrets.is_some());
        coord.deactivate_and_lock();
        assert!(coord.inner.read().sealed_session_secrets.is_none());
        assert!(!credentials_vault_path_for(&root).exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn s3_missing_credential_errors_are_distinct_and_map_to_localized_notices() {
        let mut cfg = sample_multi_provider_config();
        let empty = ProviderSecrets::default();

        // Access Key ID present, Secret Access Key missing:
        let err = build_provider(&cfg, &empty)
            .err()
            .expect("missing secret must fail");
        assert_eq!(
            SyncNotice::from_sync_error(&err),
            Some(SyncNotice::MissingS3SecretKey)
        );

        // Access Key ID missing, Secret Access Key present:
        cfg.s3_access_key_id.clear();
        let mut with_secret = ProviderSecrets::default();
        with_secret.s3_secret_access_key = "secret-only".to_string();
        let err_ak = build_provider(&cfg, &with_secret)
            .err()
            .expect("missing access key must fail");
        assert_eq!(
            SyncNotice::from_sync_error(&err_ak),
            Some(SyncNotice::MissingS3AccessKey)
        );

        // Both missing:
        let err_both = build_provider(&cfg, &empty)
            .err()
            .expect("missing both must fail");
        assert_eq!(
            SyncNotice::from_sync_error(&err_both),
            Some(SyncNotice::MissingS3Credentials)
        );
    }

    #[tokio::test]
    async fn corrupted_remote_payload_is_rejected_on_push_and_pull_instead_of_silent_overwrite() {
        let sync_dir =
            std::env::temp_dir().join(format!("pawsh-sync-corrupt-{}", uuid::Uuid::new_v4()));
        let dev_root =
            std::env::temp_dir().join(format!("pawsh-dev-corrupt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&sync_dir).unwrap();
        std::fs::create_dir_all(&dev_root).unwrap();

        // Plant a corrupted JSON file where the remote sync envelope lives.
        let remote_file = sync_dir.join("pawsh-sync.enc.json");
        std::fs::write(&remote_file, b"{corrupted-envelope-garbage").unwrap();

        let provider =
            LocalFolderProvider::new(&sync_dir.to_string_lossy(), "pawsh-sync.enc.json").unwrap();
        let cfg = CloudSyncConfig {
            provider: ProviderKind::LocalFolder,
            folder_path: sync_dir.to_string_lossy().to_string(),
            folder_filename: "pawsh-sync.enc.json".to_string(),
            ..CloudSyncConfig::default()
        };
        let pass = Zeroizing::new("strong-sync-passphrase-123".to_string());
        let snap = MockSnapshotProvider {
            table: toml::from_str("[terminal]\nfont_size = 14.0\n").unwrap(),
            root: dev_root.clone(),
        };

        // 1. Pull MUST reject corrupted remote payload with explicit Error.
        let pull_res = execute_pull(&provider, &cfg, &pass, &snap, false).await;
        assert!(
            matches!(pull_res, PullOutcome::Error(ref msg) if msg.contains("invalid encrypted sync envelope")),
            "expected explicit error on corrupted remote pull"
        );

        // 2. Non-forced push MUST reject corrupted remote payload instead of silently overwriting it!
        let push_res =
            execute_push(&provider, &cfg, &pass, &snap, false, KdfParams::TEST_FAST).await;
        assert!(
            matches!(push_res, PushOutcome::Error(ref msg) if msg.contains("corrupted")),
            "expected explicit error on non-forced push over corrupted remote"
        );
        assert_eq!(
            std::fs::read(&remote_file).unwrap(),
            b"{corrupted-envelope-garbage",
            "corrupted remote file must not be overwritten without force"
        );

        // 3. Decrypt helper also returns explicit Err (never silent default) on corrupted bytes.
        let dec_err = decrypt_remote_to_snapshot(
            b"{bad",
            &pass,
            &snap.current_config_table().1,
            cfg.scopes,
            false,
        )
        .expect_err("decrypt_remote_to_snapshot must error on corrupted bytes");
        assert!(dec_err.contains("corrupted"));

        let _ = std::fs::remove_dir_all(&sync_dir);
        let _ = std::fs::remove_dir_all(&dev_root);
    }

    #[tokio::test]
    async fn encrypted_history_scope_roundtrip_idempotent_two_machine_merge_and_corrupted_rejection()
     {
        use crate::crypto::{VaultAadContext, encrypt_vault_envelope_with_kek};
        use crate::vault::SCOPE_HISTORY;
        use pawsh_core::{
            HistoryPrivacyPolicy, HistoryService, HistoryServiceConfig, NewHistoryEntry,
        };

        let sync_dir =
            std::env::temp_dir().join(format!("pawsh-sync-hist-{}", uuid::Uuid::new_v4()));
        let dev_a_root =
            std::env::temp_dir().join(format!("pawsh-sync-hista-{}", uuid::Uuid::new_v4()));
        let dev_b_root =
            std::env::temp_dir().join(format!("pawsh-sync-histb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dev_a_root).expect("create dev_a");
        std::fs::create_dir_all(&dev_b_root).expect("create dev_b");

        let rt = tokio::runtime::Handle::current();
        let make_svc = |root: &Path| {
            let mut cfg = HistoryServiceConfig::new(
                root.join("history.redb"),
                1_000,
                HistoryPrivacyPolicy::default(),
            );
            cfg.import_shell_history_on_first_run = false;
            HistoryService::start(cfg, &rt)
        };

        let svc_a = make_svc(&dev_a_root);
        let svc_b = make_svc(&dev_b_root);
        svc_a.wait_ready().await;
        svc_b.wait_ready().await;

        // Machine A records a normal command + a secret-bearing command (redacted via P1.5!).
        assert!(svc_a.record_async(NewHistoryEntry {
            raw_command: "cargo test --workspace".to_string(),
            started_with_space: false,
            cwd: "/repo/pawsh".to_string(),
            host: "laptop-a".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(0),
            duration_ms: Some(420),
            timestamp_ms: 1_700_000_001_000,
        }));
        assert!(svc_a.record_async(NewHistoryEntry {
            raw_command: "curl -H 'Authorization: Bearer ghp_1234567890abcdef1234567890abcdef1234' https://api.example.com".to_string(),
            started_with_space: false,
            cwd: "/repo/pawsh".to_string(),
            host: "laptop-a".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(0),
            duration_ms: Some(100),
            timestamp_ms: 1_700_000_002_000,
        }));
        svc_a.flush().await.expect("flush svc_a");

        // Machine B already has its own distinct command plus a duplicate of Machine A's command.
        assert!(svc_b.record_async(NewHistoryEntry {
            raw_command: "cargo test --workspace".to_string(),
            started_with_space: false,
            cwd: "/repo/pawsh".to_string(),
            host: "laptop-a".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(0),
            duration_ms: Some(420),
            timestamp_ms: 1_700_000_001_000,
        }));
        assert!(svc_b.record_async(NewHistoryEntry {
            raw_command: "git status -sb".to_string(),
            started_with_space: false,
            cwd: "/work/app".to_string(),
            host: "desktop-b".to_string(),
            shell: "bash".to_string(),
            exit_code: Some(0),
            duration_ms: Some(15),
            timestamp_ms: 1_700_000_003_000,
        }));
        svc_b.flush().await.expect("flush svc_b");

        let provider =
            LocalFolderProvider::new(&sync_dir.to_string_lossy(), "pawsh-hist-sync.json")
                .expect("folder provider");
        let pass = Zeroizing::new("history-sync-passphrase-2026".to_string());

        // History scope is strictly opt-in (false by default)!
        let mut cfg_a = CloudSyncConfig::default();
        assert!(!cfg_a.scopes.history);
        cfg_a.scopes.history = true;
        cfg_a.scopes.core_terminal = false;
        cfg_a.scopes.appearance = false;
        cfg_a.scopes.plugins = false;
        cfg_a.device_name = "laptop-a".to_string();

        let snap_a = MockSnapshotProvider {
            table: toml::Table::new(),
            root: dev_a_root.clone(),
        };
        let snap_b = MockSnapshotProvider {
            table: toml::Table::new(),
            root: dev_b_root.clone(),
        };

        // 1. Machine A pushes encrypted history-only bundle.
        let PushOutcome::Pushed {
            envelope_hash: hash_1,
            revision: 1,
            ..
        } = execute_push_full(
            &provider,
            &cfg_a,
            &pass,
            &snap_a,
            None,
            Some(svc_a.as_ref()),
            None,
            None,
            None,
            false,
            KdfParams::TEST_FAST,
            false,
        )
        .await
        else {
            panic!("expected history push from machine A to succeed");
        };

        // Verify remote JSON on disk is encrypted and leaks ZERO plaintext commands or tokens!
        let on_disk = std::fs::read_to_string(sync_dir.join("pawsh-hist-sync.json"))
            .expect("read encrypted sync file");
        assert!(!on_disk.contains("cargo test --workspace"));
        assert!(!on_disk.contains("ghp_1234567890abcdef1234567890abcdef1234"));
        assert!(on_disk.contains("\"history\""));

        // 2. Machine B pulls and merges idempotently (no duplicate of `cargo test --workspace`!).
        let mut cfg_b = cfg_a.clone();
        cfg_b.device_name = "desktop-b".to_string();
        let PullOutcome::Pulled { revision: 1, .. } = execute_pull_full(
            &provider,
            &cfg_b,
            &pass,
            &snap_b,
            None,
            Some(svc_b.as_ref()),
            None,
            None,
            false,
        )
        .await
        else {
            panic!("expected history pull on machine B to succeed");
        };

        assert_eq!(svc_b.cached_len(), 3);
        let b_records = svc_b.recent_records(10);
        assert!(b_records.iter().all(|r| {
            !r.command
                .contains("ghp_1234567890abcdef1234567890abcdef1234")
        }));
        assert!(b_records.iter().any(|r| {
            r.command.contains("[REDACTED_GITHUB_TOKEN]")
                || r.command.contains("[REDACTED_TOKEN]")
                || r.command.contains("[REDACTED]")
        }));

        // Repeating the exact same pull MUST produce zero duplicates!
        let PullOutcome::Pulled { revision: 1, .. } = execute_pull_full(
            &provider,
            &cfg_b,
            &pass,
            &snap_b,
            None,
            Some(svc_b.as_ref()),
            None,
            None,
            false,
        )
        .await
        else {
            panic!("expected repeated idempotent pull on machine B to succeed");
        };
        assert_eq!(svc_b.cached_len(), 3);

        // 3. Machine B pushes merged state back; Machine A pulls -> both converge to 3 records!
        cfg_b.last_synced_hash = Some(hash_1);
        cfg_b.last_synced_revision = 1;
        let PushOutcome::Pushed { revision: 2, .. } = execute_push_full(
            &provider,
            &cfg_b,
            &pass,
            &snap_b,
            None,
            Some(svc_b.as_ref()),
            None,
            None,
            None,
            false,
            KdfParams::TEST_FAST,
            false,
        )
        .await
        else {
            panic!("expected push from machine B to succeed");
        };

        let PullOutcome::Pulled { revision: 2, .. } = execute_pull_full(
            &provider,
            &cfg_a,
            &pass,
            &snap_a,
            None,
            Some(svc_a.as_ref()),
            None,
            None,
            false,
        )
        .await
        else {
            panic!("expected pull on machine A to succeed");
        };
        assert_eq!(svc_a.cached_len(), 3);

        // 4. Corrupted history payload inside a legitimately encrypted vault envelope MUST be
        //    rejected with an explicit error (NEVER silently dropped!).
        let mut bundle: EncryptedVaultBundle =
            serde_json::from_str(&on_disk).expect("parse bundle");
        let salt_bytes =
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &bundle.salt_b64)
                .expect("decode salt");
        let salt: [u8; 16] = salt_bytes.try_into().expect("salt len 16");
        let kek = crate::crypto::derive_vault_master_kek(&pass, &salt, bundle.kdf_params)
            .expect("derive kek");
        let bad_env = encrypt_vault_envelope_with_kek(
            b"{\"schema_version\":1,\"snapshot\":{\"schema_version\":1,\"exported_at_ms\":1,\"records\":[{\"id\":1,\"command\":\"   \",\"cwd\":\"/\",\"host\":\"h\",\"shell\":\"sh\",\"exit_code\":0,\"duration_ms\":1,\"timestamp_ms\":1}]}}",
            &kek,
            &salt,
            bundle.kdf_params,
            VaultAadContext {
                vault_id: bundle.vault_id.clone(),
                namespace: bundle.namespace.clone(),
                scope: SCOPE_HISTORY.to_string(),
                schema_version: crate::vault::VAULT_HISTORY_SCHEMA_VERSION,
                revision_id: bundle.revision_id.clone(),
                revision: bundle.revision,
                device_id: bundle.device_id.clone(),
                device_name: bundle.device_name.clone(),
                updated_at: bundle.updated_at.clone(),
            },
            bundle.cipher,
        )
        .expect("encrypt malformed history payload");
        bundle
            .encrypted_scopes
            .insert(SCOPE_HISTORY.to_string(), bad_env);
        let corrupted_bytes = serde_json::to_vec(&bundle).expect("serialize tampered bundle");
        std::fs::write(sync_dir.join("pawsh-hist-sync.json"), corrupted_bytes)
            .expect("write corrupted bundle");

        let corrupt_pull = execute_pull_full(
            &provider,
            &cfg_b,
            &pass,
            &snap_b,
            None,
            Some(svc_b.as_ref()),
            None,
            None,
            false,
        )
        .await;
        assert!(
            matches!(corrupt_pull, PullOutcome::Error(ref msg) if msg.contains("corrupted history payload")),
            "expected explicit error for corrupted history sync payload"
        );

        // 5. Coordinator hot-disable clears history_service cleanly.
        let coord = CloudSyncCoordinator::default();
        coord.set_history_service(Some(Arc::clone(&svc_a)));
        assert!(coord.inner.read().history_service.is_some());
        coord.deactivate_and_lock();
        assert!(coord.inner.read().history_service.is_none());

        let _ = std::fs::remove_dir_all(&sync_dir);
        let _ = std::fs::remove_dir_all(&dev_a_root);
        let _ = std::fs::remove_dir_all(&dev_b_root);
    }
}
