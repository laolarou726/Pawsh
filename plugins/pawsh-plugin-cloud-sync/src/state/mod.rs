//! Synchronized domain/UI state, async background task coordinator, encrypted vault sync,
//! field-level conflict diff & merge, bounded snapshot revision history/rollback, shared Team
//! Vaults, and zero-polling foreground wakeup bridge for `pawsh.cloud_sync`.

mod execution;
mod snapshots;
mod sync_flow;
mod team_state;
mod types;
mod vault_ops;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use self::execution::{
    PullOutcome, PushOutcome, execute_pull, execute_pull_full, execute_push, execute_push_full,
};
pub use self::types::{
    CloudSyncInputFocus, CloudSyncInputs, CloudSyncMessage, PendingSyncAction, SavedSecretHints,
    SnapshotInspectionView, SyncNotice, SyncOp, SyncStatus, TeamCategoryKind, TeamVaultEditorState,
};

use crate::OVERLAY_CONFLICT_DIFF;
use crate::OVERLAY_REVISION_HISTORY;
use crate::PLUGIN_ID;
use crate::config::CloudSyncConfig;
use crate::config::ProviderKind;
use crate::config::ProviderSecrets;
use crate::config::WebDavAuthMode;
use crate::conflict::ConflictSession;
use crate::conflict::SyncDocumentSnapshot;
use crate::crypto::PERSONAL_VAULT_ID;
use crate::history::RevisionHistoryStore;
use crate::history::history_file_path_for;
use crate::personal_scopes::PersonalScopeStatusMap;
use crate::providers::SyncError;
use crate::team::TeamSyncedItemRecord;
use crate::team_audit::TeamAuditFilter;
use crate::team_audit::TeamAuditStore;
use crate::team_crypto::TrustedManifestState;
use crate::vault::default_ssh_dir;
use parking_lot::Mutex;
use parking_lot::RwLock;
use pawsh_plugin_api::AsyncRuntimeService;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::OverlayId;
use pawsh_plugin_api::RunbooksSyncProvider;
use pawsh_plugin_api::ServiceRegistry;
use pawsh_plugin_api::SettingsSnapshotProvider;
use pawsh_plugin_api::SyncContributorRegistry;
use pawsh_plugin_api::SyncScopeDescriptor;
use pawsh_ssh::credentials::CredentialStore;
use pawsh_ssh::credentials::SystemCredentialStore;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use tokio::sync::Notify;
use zeroize::Zeroizing;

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
    /// Decoupled `RunbooksSyncProvider` published by `pawsh.runbooks` (cleared on deactivate).
    pub runbooks_provider: Option<Arc<dyn RunbooksSyncProvider>>,
    /// Core Pawsh command history service synced from `ServiceRegistry` (cleared on deactivate).
    pub history_service: Option<Arc<pawsh_core::HistoryService>>,
    /// Explicit per-scope sync status for the 5 personal scopes.
    pub personal_scope_statuses: PersonalScopeStatusMap,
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
    /// Verified per-team Ed25519 manifest states keyed by `vault_id` (zero private keys!).
    pub team_manifests: BTreeMap<String, TrustedManifestState>,
    /// Tamper-evident hash-chained per-team audit trails keyed by `vault_id`.
    pub team_audit_stores: BTreeMap<String, TeamAuditStore>,
    /// Team vault IDs currently hydrating manifest/audit files off the UI thread.
    pub team_security_loading: BTreeSet<String>,
    /// Team vault IDs whose manifest/audit hydration already completed (prevents spin loops).
    pub team_security_loaded: BTreeSet<String>,
    /// Cached existence flag for `credentials.enc` (avoids per-frame `Path::is_file()` on UI thread).
    pub has_disk_credentials_vault: bool,
    /// Currently inspected team vault ID inside `OVERLAY_TEAM_SECURITY`.
    pub active_team_security_vault_id: Option<String>,
    /// Live search & action filter for the Team Audit Trail viewer.
    pub team_audit_filter: TeamAuditFilter,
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
            runbooks_provider: None,
            history_service: None,
            personal_scope_statuses: PersonalScopeStatusMap::new(),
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
            team_manifests: BTreeMap::new(),
            team_audit_stores: BTreeMap::new(),
            team_security_loading: BTreeSet::new(),
            team_security_loaded: BTreeSet::new(),
            has_disk_credentials_vault: false,
            active_team_security_vault_id: None,
            team_audit_filter: TeamAuditFilter::default(),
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

    /// Non-blocking cached flag for UI render frames (avoids per-frame `stat()` syscalls).
    #[inline]
    #[must_use]
    pub fn has_encrypted_vault_on_disk_cached(&self) -> bool {
        !self.config_root.as_os_str().is_empty() && self.has_disk_credentials_vault
    }

    pub fn has_saved_credentials(&self) -> bool {
        self.has_encrypted_vault_on_disk() || self.sealed_session_secrets.is_some()
    }

    /// Non-blocking cached check for UI render frames.
    #[inline]
    #[must_use]
    pub fn has_saved_credentials_cached(&self) -> bool {
        self.has_encrypted_vault_on_disk_cached() || self.sealed_session_secrets.is_some()
    }

    /// Non-blocking cached unsaved-secrets check for UI render frames.
    #[inline]
    #[must_use]
    pub fn has_unsaved_secrets_cached(&self) -> bool {
        !self.secrets.is_empty()
            && (self.secrets_gen != self.persisted_secrets_gen
                || !self.has_encrypted_vault_on_disk_cached())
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
    auto_sync_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Default for CloudSyncCoordinator {
    fn default() -> Self {
        Self {
            inner: RwLock::new(CloudSyncSharedState::default()),
            pending_actions: Mutex::new(Vec::new()),
            result_notify: Arc::new(Notify::new()),
            auto_sync_seq: Arc::new(AtomicU64::new(0)),
            auto_sync_handle: Mutex::new(None),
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

    /// Injects an explicit [`RunbooksSyncProvider`] (useful for deterministic testing).
    pub fn set_runbooks_provider(&self, provider: Option<Arc<dyn RunbooksSyncProvider>>) {
        self.inner.write().runbooks_provider = provider;
    }

    /// Aborts any pending debounced auto-sync timer immediately (zero idle wakeups).
    pub fn cancel_auto_sync(&self) {
        self.auto_sync_seq.fetch_add(1, Ordering::AcqRel);
        let handle = self.auto_sync_handle.lock().take();
        if let Some(handle) = handle {
            handle.abort();
        }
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
        st.runbooks_provider = services
            .get::<Arc<dyn RunbooksSyncProvider>>()
            .map(|p| Arc::clone(p.as_ref()));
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
}

/// Helper locating `<config_root>/plugins/pawsh.cloud_sync/credentials.enc`.
pub fn credentials_vault_path_for(config_root: &Path) -> PathBuf {
    config_root
        .join("plugins")
        .join(PLUGIN_ID)
        .join("credentials.enc")
}

/// Removes a file off the UI thread via `spawn_blocking` when a Tokio runtime is mounted,
/// logging unexpected I/O errors instead of silently discarding them.
pub(crate) fn spawn_remove_file_if_present(runtime: Option<tokio::runtime::Handle>, path: PathBuf) {
    let run = move || {
        if let Err(err) = std::fs::remove_file(&path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), %err, "failed to remove cloud-sync file");
        }
    };
    if let Some(rt) = runtime {
        rt.spawn_blocking(run);
    } else {
        run();
    }
}

/// Refreshes `has_disk_credentials_vault` off the UI thread once on activation/config-root change.
pub(crate) fn refresh_disk_vault_flag_async(coord: &Arc<CloudSyncCoordinator>) {
    let (path, runtime) = {
        let st = coord.inner.read();
        if st.config_root.as_os_str().is_empty() {
            return;
        }
        (st.credentials_vault_path(), st.runtime.clone())
    };
    let coord_c = Arc::clone(coord);
    let run = move || {
        let exists = path.is_file();
        let mut st = coord_c.inner.write();
        let changed = st.has_disk_credentials_vault != exists;
        st.has_disk_credentials_vault = exists;
        drop(st);
        if changed {
            coord_c.push_async_actions(vec![PendingSyncAction::NotifyPluginUi]);
        }
    };
    if let Some(rt) = runtime {
        rt.spawn_blocking(run);
    } else {
        run();
    }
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
