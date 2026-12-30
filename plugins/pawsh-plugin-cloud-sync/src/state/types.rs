//! State data models, input focus/masking buffers, sync notices, and UI messages for `pawsh.cloud_sync`.

use crate::PLUGIN_ID;
use crate::config::CloudSyncConfig;
use crate::config::ProviderKind;
use crate::config::ProviderSecrets;
use crate::config::TeamSyncCategories;
use crate::config::TeamVaultRole;
use crate::config::WebDavAuthMode;
use crate::conflict::ConflictCategory;
use crate::conflict::FieldChoice;
use crate::conflict::SyncDocumentSnapshot;
use crate::crypto::KdfProfile;
use crate::crypto::VaultCipher;
use crate::history::SnapshotItemSummary;
use crate::providers::SyncError;
use crate::team_audit::TeamAuditFilterCategory;
use pawsh_core::PluginId;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::OverlayId;
use pawsh_ui::TextEditState;
use std::collections::BTreeSet;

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
    TeamAuditSearch,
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

    /// Returns the Preferences sub-section slug owning this input when it lives inside the
    /// Cloud Sync settings tab, or `None` when it belongs to a modal overlay.
    #[inline]
    pub const fn settings_sub_section(self) -> Option<&'static str> {
        match self {
            Self::Passphrase => Some(crate::settings::SUB_ENCRYPTION),
            Self::GistId
            | Self::GistFilename
            | Self::GithubPat
            | Self::WebDavUrl
            | Self::WebDavPath
            | Self::WebDavUsername
            | Self::WebDavPassword
            | Self::S3Endpoint
            | Self::S3Region
            | Self::S3Bucket
            | Self::S3ObjectKey
            | Self::S3AccessKeyId
            | Self::S3SecretKey
            | Self::FolderPath
            | Self::FolderFilename => Some(crate::settings::SUB_PROVIDER),
            Self::TeamUnlockPassphrase => Some(crate::settings::SUB_HISTORY_TEAMS),
            Self::TeamName
            | Self::TeamVaultId
            | Self::TeamPassphrase
            | Self::TeamFolderOverride
            | Self::TeamGistOverride
            | Self::TeamAuditSearch => None,
        }
    }

    #[inline]
    pub const fn is_settings_field(self) -> bool {
        self.settings_sub_section().is_some()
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
    SetInputText {
        focus: CloudSyncInputFocus,
        text: String,
    },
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
    ToggleScopeHosts,
    ToggleScopeKeybindings,
    ToggleScopeLaunchConfigs,
    ToggleScopeRunbooks,
    ToggleScopeHistory,
    ToggleScopeEncryptedVault,
    ToggleVaultSshCredentials,
    ToggleVaultSshKeys,
    ToggleVaultPluginScopes,
    ToggleContributorScope(String),
    SetVaultCipher(VaultCipher),
    SetVaultKdfProfile(KdfProfile),
    ToggleAutoSync,
    SetAutoSyncDebounceSecs(u64),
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
    // --- Team Vault Ed25519 Security, Key Rotation/Revocation & Tamper-Evident Audit Trail ---
    OpenTeamSecurity(String),
    CloseTeamSecurity,
    TeamBootstrapIdentity(String),
    TeamRotateSigningKey {
        vault_id: String,
        revoke_old_immediately: bool,
    },
    TeamRevokeKey {
        vault_id: String,
        member_id: String,
        key_id: Option<String>,
        reason: String,
    },
    TeamAcknowledgeKeyRotation(String),
    TeamAuditSetFilter(TeamAuditFilterCategory),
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

    pub(super) fn into_host_action(self) -> HostAction {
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
    pub team_audit_search: TextEditState,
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
            CloudSyncInputFocus::TeamAuditSearch => &self.team_audit_search,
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
            CloudSyncInputFocus::TeamAuditSearch => &mut self.team_audit_search,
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
