//! Synchronized domain/UI state, async background task coordinator, conflict detection, and
//! zero-polling foreground wakeup bridge for `pawsh.cloud_sync`.

use crate::PLUGIN_ID;
use crate::config::{CloudSyncConfig, ProviderKind, ProviderSecrets, WebDavAuthMode};
use crate::crypto::{
    EncryptedEnvelope, EnvelopeMetadata, KdfParams, decrypt_envelope, encrypt_envelope,
    load_encrypted_credentials, save_encrypted_credentials, validate_passphrase,
};
use crate::payload::{SyncPayload, export_payload, merge_payload_into_config, write_custom_themes};
use crate::providers::{SyncProvider, build_provider};
use jiff::Timestamp;
use parking_lot::{Mutex, RwLock};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    AsyncRuntimeService, HostAction, ServiceRegistry, SettingsSnapshotProvider,
};
use pawsh_ui::TextEditState;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::Notify;
use zeroize::Zeroizing;

/// Identifies which text or secret field in the Cloud Sync settings tab has keyboard focus.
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
}

impl CloudSyncInputFocus {
    #[inline]
    pub const fn is_secret(self) -> bool {
        matches!(
            self,
            Self::Passphrase | Self::GithubPat | Self::WebDavPassword | Self::S3SecretKey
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
    Testing,
    Pushing,
    Pulling,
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

/// Private UI messages dispatched via `HostAction::PluginMessage` to `CloudSyncUiPlugin`.
#[derive(Clone, Copy, Debug)]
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
}

/// Thread-safe subset of host actions enqueued from background Tokio tasks.
#[derive(Clone, Debug)]
pub enum PendingSyncAction {
    SavePluginConfig(toml::Value),
    ApplySyncedConfig {
        config: toml::Table,
        reload_custom_themes: bool,
    },
    NotifyPluginUi,
}

impl PendingSyncAction {
    fn into_host_action(self) -> HostAction {
        match self {
            Self::SavePluginConfig(config) => HostAction::SavePluginConfig {
                plugin_id: PluginId::from(PLUGIN_ID),
                config,
            },
            Self::ApplySyncedConfig {
                config,
                reload_custom_themes,
            } => HostAction::ApplySyncedConfig {
                config,
                reload_custom_themes,
            },
            Self::NotifyPluginUi => HostAction::NotifyPluginUi,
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
        self.passphrase.clear();
        self.github_pat.clear();
        self.webdav_password.clear();
        self.s3_secret_key.clear();
        self.reveal_passphrase = false;
        self.reveal_github_pat = false;
        self.reveal_webdav_password = false;
        self.reveal_s3_secret_key = false;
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
        }
    }

    pub fn is_masked(&self, f: CloudSyncInputFocus) -> bool {
        match f {
            CloudSyncInputFocus::Passphrase => !self.reveal_passphrase,
            CloudSyncInputFocus::GithubPat => !self.reveal_github_pat,
            CloudSyncInputFocus::WebDavPassword => !self.reveal_webdav_password,
            CloudSyncInputFocus::S3SecretKey => !self.reveal_s3_secret_key,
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
            _ => {}
        }
    }

    /// Commits any edited non-secret input values into `cfg` and secret input values into `secrets`.
    /// Returns `true` if `cfg` changed (so caller should persist non-secret `CloudSyncConfig`).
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
#[derive(Default)]
pub struct CloudSyncSharedState {
    pub active: bool,
    pub config: CloudSyncConfig,
    pub config_root: PathBuf,
    /// Master encryption passphrase kept strictly in RAM (wiped on Lock / `deactivate()` / Drop).
    pub passphrase: Option<Zeroizing<String>>,
    /// Decrypted provider secrets kept strictly in RAM (wiped on Lock / `deactivate()` / Drop).
    pub secrets: ProviderSecrets,
    pub inputs: CloudSyncInputs,
    pub status: SyncStatus,
    pub runtime: Option<tokio::runtime::Handle>,
    pub snapshot_provider: Option<Arc<dyn SettingsSnapshotProvider>>,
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

    pub fn is_unlocked(&self) -> bool {
        self.passphrase.is_some()
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.status, SyncStatus::Busy(_))
    }

    pub fn lock(&mut self) {
        self.passphrase = None;
        self.secrets = ProviderSecrets::default();
        self.inputs.clear_secrets();
        self.status = SyncStatus::Locked;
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

    /// Unlocks the vault using the entered passphrase (decrypting `credentials.enc` if present on
    /// disk, or setting the RAM passphrase for a newly initialized vault).
    pub fn unlock_vault(self: &Arc<Self>) -> Vec<HostAction> {
        let (pass, vault_path, has_vault, runtime) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let pass = Zeroizing::new(st.inputs.passphrase.text().to_string());
            if let Err(err) = validate_passphrase(&pass) {
                st.status = SyncStatus::Error(err.to_string());
                return vec![HostAction::NotifyPluginUi];
            }
            let vault_path = st.credentials_vault_path();
            let has_vault = st.has_encrypted_vault_on_disk();
            if has_vault {
                st.status = SyncStatus::Busy(SyncOp::Unlocking);
            } else {
                // No existing credentials.enc yet — unlock immediately in RAM.
                let mut cfg = st.config.clone();
                let mut sec = st.secrets.clone();
                let _ = st.inputs.flush_to_state(&mut cfg, &mut sec);
                st.config = cfg;
                st.secrets = sec;
                st.passphrase = Some(pass);
                st.inputs.passphrase.clear();
                st.status = SyncStatus::Ready("Vault unlocked in memory".to_string());
                return vec![HostAction::NotifyPluginUi];
            }
            (pass, vault_path, has_vault, st.runtime.clone())
        };

        if !has_vault {
            return vec![HostAction::NotifyPluginUi];
        }

        let coord = Arc::clone(self);
        let run = move || {
            let res = load_encrypted_credentials(&vault_path, &pass);
            let mut st = coord.inner.write();
            match res {
                Ok(loaded_secrets) => {
                    // Keep any non-empty secrets the user just typed over loaded values.
                    let mut merged = loaded_secrets;
                    let typed_pat = st.inputs.github_pat.text().trim().to_string();
                    let typed_dav = st.inputs.webdav_password.text().to_string();
                    let typed_s3 = st.inputs.s3_secret_key.text().trim().to_string();
                    if !typed_pat.is_empty() {
                        merged.github_pat = typed_pat;
                    }
                    if !typed_dav.is_empty() {
                        merged.webdav_password = typed_dav;
                    }
                    if !typed_s3.is_empty() {
                        merged.s3_secret_access_key = typed_s3;
                    }
                    st.inputs.sync_from_secrets(&merged);
                    st.secrets = merged;
                    st.passphrase = Some(pass);
                    st.inputs.passphrase.clear();
                    st.status = SyncStatus::Ready(
                        "Unlocked vault & loaded encrypted credentials".to_string(),
                    );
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

    /// Encrypts current RAM [`ProviderSecrets`] to `credentials.enc` (if unlocked & enabled).
    pub fn save_encrypted_credentials_async(self: &Arc<Self>) -> Vec<HostAction> {
        let (pass_opt, secrets, vault_path, remember, runtime) = {
            let mut st = self.inner.write();
            let mut cfg = st.config.clone();
            let mut sec = st.secrets.clone();
            let _ = st.inputs.flush_to_state(&mut cfg, &mut sec);
            st.config = cfg;
            st.secrets = sec.clone();
            let pass = st.passphrase.clone();
            let path = st.credentials_vault_path();
            (
                pass,
                sec,
                path,
                st.config.remember_encrypted_credentials,
                st.runtime.clone(),
            )
        };

        if !remember {
            let _ = std::fs::remove_file(&vault_path);
            let mut st = self.inner.write();
            st.status = SyncStatus::Ready("Credentials kept in RAM only".to_string());
            return vec![HostAction::NotifyPluginUi];
        }

        let Some(pass) = pass_opt else {
            let mut st = self.inner.write();
            st.status = SyncStatus::Error(
                "Unlock the vault with your sync passphrase before saving encrypted credentials"
                    .to_string(),
            );
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        let run = move || {
            let res = save_encrypted_credentials(&vault_path, &secrets, &pass);
            let mut st = coord.inner.write();
            match res {
                Ok(()) => {
                    st.status = SyncStatus::Ready(
                        "Encrypted credentials saved to credentials.enc".to_string(),
                    );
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

    /// Tests connectivity & authentication against the currently selected third-party provider.
    pub fn test_connection(self: &Arc<Self>) -> Vec<HostAction> {
        let (cfg, secrets, runtime) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let mut cfg = st.config.clone();
            let mut sec = st.secrets.clone();
            let _ = st.inputs.flush_to_state(&mut cfg, &mut sec);
            cfg.sanitize();
            st.config = cfg.clone();
            st.secrets = sec.clone();
            st.status = SyncStatus::Busy(SyncOp::Testing);
            (cfg, sec, st.runtime.clone())
        };

        let Some(rt) = runtime else {
            let mut st = self.inner.write();
            st.status = SyncStatus::Error("async runtime unavailable".to_string());
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        rt.spawn(async move {
            let result = match build_provider(&cfg, &secrets) {
                Ok(provider) => provider.test_connection().await.map_err(|e| e.to_string()),
                Err(err) => Err(err.to_string()),
            };
            let mut st = coord.inner.write();
            match result {
                Ok(msg) => {
                    st.status = SyncStatus::Ready(msg);
                    drop(st);
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                }
                Err(err) => {
                    st.status = SyncStatus::Error(err);
                    drop(st);
                    coord.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
                }
            }
        });

        vec![HostAction::NotifyPluginUi]
    }

    /// Encrypts and pushes selected local Pawsh settings to the configured provider.
    ///
    /// When `force == false`, checks remote `envelope_hash` against `last_synced_hash` first so
    /// concurrent changes from another device trigger [`SyncStatus::Conflict`] instead of silent
    /// overwrites.
    pub fn push_now(self: &Arc<Self>, force: bool) -> Vec<HostAction> {
        let (cfg, secrets, pass, snap_provider, vault_path, runtime) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let Some(pass) = st.passphrase.clone() else {
                st.status = SyncStatus::Error(
                    "Unlock the sync vault with your passphrase first".to_string(),
                );
                return vec![HostAction::NotifyPluginUi];
            };
            let Some(snap_provider) = st.snapshot_provider.clone() else {
                st.status = SyncStatus::Error("settings snapshot service unavailable".to_string());
                return vec![HostAction::NotifyPluginUi];
            };
            let mut cfg = st.config.clone();
            let mut sec = st.secrets.clone();
            let _ = st.inputs.flush_to_state(&mut cfg, &mut sec);
            cfg.sanitize();
            st.config = cfg.clone();
            st.secrets = sec.clone();
            st.status = SyncStatus::Busy(SyncOp::Pushing);
            let vault_path = st.credentials_vault_path();
            (
                cfg,
                sec,
                pass,
                snap_provider,
                vault_path,
                st.runtime.clone(),
            )
        };

        let Some(rt) = runtime else {
            let mut st = self.inner.write();
            st.status = SyncStatus::Error("async runtime unavailable".to_string());
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        rt.spawn(async move {
            let provider = match build_provider(&cfg, &secrets) {
                Ok(p) => p,
                Err(err) => {
                    coord.fail_sync(err.to_string());
                    return;
                }
            };

            let outcome = execute_push(
                provider.as_ref(),
                &cfg,
                &pass,
                snap_provider.as_ref(),
                force,
                KdfParams::PRODUCTION,
            )
            .await;

            match outcome {
                PushOutcome::Pushed {
                    envelope_hash,
                    revision,
                    updated_at,
                    etag,
                    created_gist_id,
                } => {
                    // Best-effort encrypt provider credentials if enabled.
                    if cfg.remember_encrypted_credentials && !secrets.is_empty() {
                        let pass_c = pass.clone();
                        let sec_c = secrets.clone();
                        let vp = vault_path.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            let _ = save_encrypted_credentials(&vp, &sec_c, &pass_c);
                        })
                        .await;
                    }

                    let updated_toml = {
                        let mut st = coord.inner.write();
                        if let Some(gid) = created_gist_id {
                            st.config.gist_id.clone_from(&gid);
                            st.inputs.gist_id.set_text(gid);
                        }
                        st.config.last_synced_hash = Some(envelope_hash);
                        st.config.last_synced_revision = revision;
                        st.config.last_synced_at = Some(updated_at.clone());
                        st.config.last_remote_etag = etag;
                        let msg = format!("Pushed encrypted settings (rev {revision})");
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
                PushOutcome::Conflict {
                    remote_device,
                    remote_updated_at,
                    remote_revision,
                    remote_hash,
                } => {
                    {
                        let mut st = coord.inner.write();
                        st.status = SyncStatus::Conflict {
                            remote_device,
                            remote_updated_at,
                            remote_revision,
                            remote_hash,
                        };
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

    /// Downloads, decrypts, verifies, and live-applies the remote encrypted settings envelope.
    pub fn pull_now(self: &Arc<Self>) -> Vec<HostAction> {
        let (cfg, secrets, pass, snap_provider, runtime) = {
            let mut st = self.inner.write();
            if st.is_busy() {
                return Vec::new();
            }
            let Some(pass) = st.passphrase.clone() else {
                st.status = SyncStatus::Error(
                    "Unlock the sync vault with your passphrase first".to_string(),
                );
                return vec![HostAction::NotifyPluginUi];
            };
            let Some(snap_provider) = st.snapshot_provider.clone() else {
                st.status = SyncStatus::Error("settings snapshot service unavailable".to_string());
                return vec![HostAction::NotifyPluginUi];
            };
            let mut cfg = st.config.clone();
            let mut sec = st.secrets.clone();
            let _ = st.inputs.flush_to_state(&mut cfg, &mut sec);
            cfg.sanitize();
            st.config = cfg.clone();
            st.secrets = sec.clone();
            st.status = SyncStatus::Busy(SyncOp::Pulling);
            (cfg, sec, pass, snap_provider, st.runtime.clone())
        };

        let Some(rt) = runtime else {
            let mut st = self.inner.write();
            st.status = SyncStatus::Error("async runtime unavailable".to_string());
            return vec![HostAction::NotifyPluginUi];
        };

        let coord = Arc::clone(self);
        rt.spawn(async move {
            let provider = match build_provider(&cfg, &secrets) {
                Ok(p) => p,
                Err(err) => {
                    coord.fail_sync(err.to_string());
                    return;
                }
            };

            let outcome =
                execute_pull(provider.as_ref(), &cfg, &pass, snap_provider.as_ref(), true).await;

            match outcome {
                PullOutcome::Empty => {
                    let msg = "No remote encrypted vault found yet — push from this device first"
                        .to_string();
                    coord.inner.write().status = SyncStatus::Ready(msg);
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
                } => {
                    let updated_toml = {
                        let mut st = coord.inner.write();
                        st.config.last_synced_hash = Some(envelope_hash);
                        st.config.last_synced_revision = revision;
                        st.config.last_synced_at = Some(updated_at.clone());
                        st.config.last_remote_etag = etag;
                        let msg = format!(
                            "Pulled & applied settings from {remote_device} (rev {revision})"
                        );
                        st.status = SyncStatus::Synced {
                            at: updated_at,
                            revision,
                            message: msg,
                        };
                        st.config.to_toml()
                    };

                    coord.push_async_actions(vec![
                        PendingSyncAction::ApplySyncedConfig {
                            config: merged_config,
                            reload_custom_themes,
                        },
                        PendingSyncAction::SavePluginConfig(updated_toml),
                        PendingSyncAction::NotifyPluginUi,
                    ]);
                }
                PullOutcome::Error(err) => {
                    coord.fail_sync(err);
                }
            }
        });

        vec![HostAction::NotifyPluginUi]
    }

    /// Schedules a debounced automatic push when `auto_sync == true` and the vault is unlocked.
    pub fn schedule_auto_sync(self: &Arc<Self>) {
        let (debounce_secs, runtime) = {
            let st = self.inner.read();
            if !st.active || !st.config.auto_sync || !st.is_unlocked() || st.is_busy() {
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
        self.inner.write().status = SyncStatus::Error(err);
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
    },
    Conflict {
        remote_device: String,
        remote_updated_at: String,
        remote_revision: u64,
        remote_hash: String,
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
    },
    Error(String),
}

pub(crate) async fn execute_push(
    provider: &dyn SyncProvider,
    cfg: &CloudSyncConfig,
    passphrase: &Zeroizing<String>,
    snap_provider: &dyn SettingsSnapshotProvider,
    force: bool,
    kdf_params: KdfParams,
) -> PushOutcome {
    // 1. Fetch remote envelope metadata first for zero-knowledge conflict detection.
    let remote_existing = match provider.fetch_envelope().await {
        Ok(val) => val,
        Err(err) => return PushOutcome::Error(err.to_string()),
    };

    let mut base_revision = cfg.last_synced_revision;
    if let Some(remote) = remote_existing
        && let Ok(remote_env) = serde_json::from_slice::<EncryptedEnvelope>(&remote.envelope_json)
    {
        let remote_hash = remote_env.envelope_hash();
        base_revision = base_revision.max(remote_env.revision);
        if !force && cfg.last_synced_hash.as_deref() != Some(remote_hash.as_str()) {
            return PushOutcome::Conflict {
                remote_device: remote_env.device_name,
                remote_updated_at: remote_env.updated_at,
                remote_revision: remote_env.revision,
                remote_hash,
            };
        }
    }

    // 2. Export scoped config + custom themes and encrypt on blocking thread pool (Argon2id is CPU/mem bound).
    let (_, current_table) = snap_provider.current_config_table();
    let config_root = snap_provider.config_root();
    let scopes = cfg.scopes;
    let updated_at = Timestamp::now().to_string();
    let next_revision = base_revision.saturating_add(1);
    let meta = EnvelopeMetadata {
        device_id: cfg.device_id.clone(),
        device_name: cfg.device_name.clone(),
        updated_at: updated_at.clone(),
        revision: next_revision,
        scopes: scopes.as_labels(),
    };
    let pass_clone = passphrase.clone();
    let exported_at = updated_at.clone();

    let enc_res = tokio::task::spawn_blocking(move || -> Result<(String, Vec<u8>), String> {
        let payload = export_payload(&current_table, &config_root, scopes, exported_at)?;
        let plaintext = Zeroizing::new(
            serde_json::to_vec(&payload)
                .map_err(|e| format!("failed to serialize payload: {e}"))?,
        );
        let env = if kdf_params == KdfParams::PRODUCTION {
            encrypt_envelope(&plaintext, &pass_clone, meta).map_err(|e| e.to_string())?
        } else {
            crate::crypto::encrypt_envelope_with_kdf(&plaintext, &pass_clone, meta, kdf_params)
                .map_err(|e| e.to_string())?
        };
        let hash = env.envelope_hash();
        let json_bytes = serde_json::to_vec_pretty(&env)
            .map_err(|e| format!("failed to serialize envelope: {e}"))?;
        Ok((hash, json_bytes))
    })
    .await;

    let (envelope_hash, envelope_json) = match enc_res {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => return PushOutcome::Error(err),
        Err(err) => return PushOutcome::Error(err.to_string()),
    };

    // 3. Upload encrypted envelope JSON.
    match provider.put_envelope(&envelope_json).await {
        Ok(put_res) => PushOutcome::Pushed {
            envelope_hash,
            revision: next_revision,
            updated_at,
            etag: put_res.etag,
            created_gist_id: put_res.created_gist_id,
        },
        Err(err) => PushOutcome::Error(err.to_string()),
    }
}

pub(crate) async fn execute_pull(
    provider: &dyn SyncProvider,
    cfg: &CloudSyncConfig,
    passphrase: &Zeroizing<String>,
    snap_provider: &dyn SettingsSnapshotProvider,
    enforce_production_kdf: bool,
) -> PullOutcome {
    let fetched = match provider.fetch_envelope().await {
        Ok(Some(f)) => f,
        Ok(None) => return PullOutcome::Empty,
        Err(err) => return PullOutcome::Error(err.to_string()),
    };

    let (_, local_table) = snap_provider.current_config_table();
    let config_root = snap_provider.config_root();
    let scopes = cfg.scopes;
    let pass_clone = passphrase.clone();
    let etag = fetched.etag;

    let dec_res = tokio::task::spawn_blocking(
        move || -> Result<(toml::Table, bool, String, u64, String, String), String> {
            let env: EncryptedEnvelope = serde_json::from_slice(&fetched.envelope_json)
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

            if scopes.appearance
                && let Some(themes) = &payload.custom_themes
            {
                let _ = write_custom_themes(&config_root, themes)?;
            }
            let (merged, reload_themes) =
                merge_payload_into_config(&local_table, &payload, scopes)?;
            Ok((
                merged,
                reload_themes,
                envelope_hash,
                revision,
                updated_at,
                remote_device,
            ))
        },
    )
    .await;

    match dec_res {
        Ok(Ok((
            merged_config,
            reload_custom_themes,
            envelope_hash,
            revision,
            updated_at,
            remote_device,
        ))) => PullOutcome::Pulled {
            merged_config,
            reload_custom_themes,
            envelope_hash,
            revision,
            updated_at,
            etag,
            remote_device,
        },
        Ok(Err(err)) => PullOutcome::Error(err),
        Err(err) => PullOutcome::Error(err.to_string()),
    }
}

/// Helper locating `<config_root>/plugins/pawsh.cloud_sync/credentials.enc`.
pub fn credentials_vault_path_for(config_root: &Path) -> PathBuf {
    config_root
        .join("plugins")
        .join(PLUGIN_ID)
        .join("credentials.enc")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::folder::LocalFolderProvider;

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

        // Device B (which has NOT pulled yet -> last_synced_hash == None) tries to push -> MUST conflict!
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
        assert!(matches!(
            conflict,
            PushOutcome::Conflict {
                remote_revision: 1,
                ..
            }
        ));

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
}
