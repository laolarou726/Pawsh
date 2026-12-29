//! Thread-safe state management and non-blocking async Tokio operations for `pawsh.sftp`.
//!
//! Supports independent simultaneous instances:
//! - [`SftpInstanceKey::BoundDrawer`]: right-docked drawer attached to the active/locked SSH session
//! - [`SftpInstanceKey::BoundTab`]: full dual-pane workspace tab bound to a specific SSH session
//! - [`SftpInstanceKey::Standalone`]: independent dual-pane tab or standalone OS window

mod browser;
mod navigation;
mod operations;
mod session_binding;
mod types;
mod watchers;

pub(crate) use self::types::SftpSessionPane;
pub use self::types::{
    ActiveRemoteEditSnapshot, DragOutState, InputEditOp, LocalEntry, RemoteDragPayload,
    RemoteEditId, RemoteEditSyncStatus, RemoteSearchState, SearchPatternMode, SftpActiveInput,
    SftpConfig, SftpConnectionState, SftpContextMenuState, SftpInstanceKey, SftpInstanceSnapshot,
    SftpUiMsg, SortColumn,
};
#[cfg(test)]
pub(crate) use self::watchers::resolve_remote_cwd_path;

use crate::conflict::ConflictBroker;
use crate::history::TransferHistoryStore;
use crate::transfers::DEFAULT_MAX_PARALLEL_TRANSFERS;
use crate::transfers::MAX_MAX_PARALLEL_TRANSFERS;
use crate::transfers::MIN_MAX_PARALLEL_TRANSFERS;
use crate::transfers::TransferConcurrencyGate;
use crate::transfers::TransferQueue;
use parking_lot::RwLock;
use pawsh_core::SessionId;
use pawsh_plugin_api::AsyncRuntimeService;
use pawsh_plugin_api::ServiceRegistry;
use pawsh_ssh::LiveSshSession;
use pawsh_ssh::RemoteFileEditSession;
use pawsh_ssh::SftpClient;
use pawsh_ssh::SshConfigLoader;
use pawsh_ssh::SshProfile;
use pawsh_ssh::SshSessionRegistry;
use pawsh_ssh::TransferConflictPolicy;
use pawsh_ssh::sftp::MAX_SFTP_REQUEST_TIMEOUT_SECS;
use pawsh_ssh::sftp::MIN_SFTP_REQUEST_TIMEOUT_SECS;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

/// Thread-safe shared state powering `SftpPlugin` and `SftpUiPlugin`.
pub struct SftpSharedState {
    active: AtomicBool,
    drawer_open: AtomicBool,
    pub(crate) queue_expanded: AtomicBool,
    queue_tab_history: AtomicBool,
    has_focused_input: AtomicBool,
    pub(crate) has_focused_browser: AtomicBool,
    has_open_preview: AtomicBool,
    pub(crate) has_open_modal: AtomicBool,
    pub(crate) has_open_context_menu: AtomicBool,
    history_loaded: AtomicBool,
    revision: AtomicU64,
    notify: Arc<tokio::sync::Notify>,
    next_edit_id: AtomicU64,
    pub(crate) config: RwLock<SftpConfig>,
    pub(crate) instances: RwLock<HashMap<SftpInstanceKey, SftpSessionPane>>,
    focused_instance: RwLock<Option<SftpInstanceKey>>,
    pub(crate) focused_browser: RwLock<Option<SftpInstanceKey>>,
    last_active_ssh_session: RwLock<Option<SessionId>>,
    session_cwds: RwLock<HashMap<SessionId, String>>,
    /// Sessions that have reported authoritative OSC 7 / 9;9 / 1337 CWD updates.
    osc7_authoritative_sessions: RwLock<HashSet<SessionId>>,
    /// Sessions where live SSH exec CWD probing has succeeded for the active connection.
    exec_cwd_active_sessions: RwLock<HashSet<SessionId>>,
    /// Last prompt-derived CWD hint seen per session to avoid redundant work across renders.
    last_prompt_hints: RwLock<HashMap<SessionId, String>>,
    ssh_profiles_service: RwLock<Option<Arc<RwLock<Vec<SshProfile>>>>>,
    saved_profiles: RwLock<Vec<SshProfile>>,
    profiles_loaded: AtomicBool,
    pub transfers: Arc<TransferQueue>,
    pub transfer_gate: Arc<TransferConcurrencyGate>,
    pub transfer_history: Arc<TransferHistoryStore>,
    pub conflicts: Arc<ConflictBroker>,
    session_registry: Arc<SshSessionRegistry>,
    runtime_handle: RwLock<Option<tokio::runtime::Handle>>,
    fallback_runtime: OnceLock<tokio::runtime::Runtime>,
}

impl Default for SftpSharedState {
    fn default() -> Self {
        Self::new()
    }
}

impl SftpSharedState {
    pub fn new() -> Self {
        Self::with_session_registry(Arc::clone(SshSessionRegistry::global()))
    }

    /// Creates state wired to an injectable [`SshSessionRegistry`] (ideal for unit tests).
    pub fn with_session_registry(session_registry: Arc<SshSessionRegistry>) -> Self {
        Self::with_session_registry_and_history(
            session_registry,
            Arc::new(TransferHistoryStore::new()),
        )
    }

    /// Creates state wired to injectable [`SshSessionRegistry`] and [`TransferHistoryStore`].
    pub fn with_session_registry_and_history(
        session_registry: Arc<SshSessionRegistry>,
        transfer_history: Arc<TransferHistoryStore>,
    ) -> Self {
        Self {
            active: AtomicBool::new(false),
            drawer_open: AtomicBool::new(false),
            queue_expanded: AtomicBool::new(false),
            queue_tab_history: AtomicBool::new(false),
            has_focused_input: AtomicBool::new(false),
            has_focused_browser: AtomicBool::new(false),
            has_open_preview: AtomicBool::new(false),
            has_open_modal: AtomicBool::new(false),
            has_open_context_menu: AtomicBool::new(false),
            history_loaded: AtomicBool::new(false),
            revision: AtomicU64::new(1),
            notify: Arc::new(tokio::sync::Notify::new()),
            next_edit_id: AtomicU64::new(1),
            config: RwLock::new(SftpConfig::default()),
            instances: RwLock::new(HashMap::new()),
            focused_instance: RwLock::new(None),
            focused_browser: RwLock::new(None),
            last_active_ssh_session: RwLock::new(None),
            session_cwds: RwLock::new(HashMap::new()),
            osc7_authoritative_sessions: RwLock::new(HashSet::new()),
            exec_cwd_active_sessions: RwLock::new(HashSet::new()),
            last_prompt_hints: RwLock::new(HashMap::new()),
            ssh_profiles_service: RwLock::new(None),
            saved_profiles: RwLock::new(Vec::new()),
            profiles_loaded: AtomicBool::new(false),
            transfers: Arc::new(TransferQueue::new()),
            transfer_gate: Arc::new(TransferConcurrencyGate::new(DEFAULT_MAX_PARALLEL_TRANSFERS)),
            transfer_history,
            conflicts: Arc::new(ConflictBroker::new()),
            session_registry,
            runtime_handle: RwLock::new(None),
            fallback_runtime: OnceLock::new(),
        }
    }

    /// Returns the shared [`tokio::sync::Notify`] signaled on every state revision bump.
    pub fn notify_handle(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.notify)
    }

    /// Lock-free check for whether any SFTP inline input currently has focus.
    #[inline]
    pub fn has_focused_input(&self) -> bool {
        self.has_focused_input.load(Ordering::Acquire)
    }

    /// Lock-free check for whether any SFTP file browser pane currently holds keyboard focus.
    #[inline]
    pub fn has_focused_browser(&self) -> bool {
        self.has_focused_browser.load(Ordering::Acquire)
    }

    /// Lock-free check for whether any SFTP instance has an open preview/quick-edit modal.
    #[inline]
    pub fn has_open_preview(&self) -> bool {
        self.has_open_preview.load(Ordering::Acquire)
    }

    /// Lock-free check for whether any SFTP instance has an open Compare, Operation, or Delete modal.
    #[inline]
    pub fn has_open_modal(&self) -> bool {
        self.has_open_modal.load(Ordering::Acquire)
    }

    /// Lock-free check for whether any SFTP instance has an open right-click context menu.
    #[inline]
    pub fn has_open_context_menu(&self) -> bool {
        self.has_open_context_menu.load(Ordering::Acquire)
    }

    pub fn is_queue_tab_history(&self) -> bool {
        self.queue_tab_history.load(Ordering::Acquire)
    }

    pub fn set_queue_tab_history(&self, show_history: bool) {
        self.queue_tab_history
            .store(show_history, Ordering::Release);
        self.queue_expanded.store(true, Ordering::Release);
        self.bump_revision();
    }

    pub fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::Release);
        self.notify.notify_waiters();
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn is_drawer_open(&self) -> bool {
        self.drawer_open.load(Ordering::Acquire)
    }

    pub fn set_drawer_open(&self, open: bool) {
        let prev = self.drawer_open.swap(open, Ordering::AcqRel);
        if !open {
            self.clear_browser_focus(SftpInstanceKey::BoundDrawer);
            self.close_context_menu(SftpInstanceKey::BoundDrawer);
            self.cancel_delete(SftpInstanceKey::BoundDrawer);
            if *self.focused_instance.read() == Some(SftpInstanceKey::BoundDrawer) {
                self.cancel_input(SftpInstanceKey::BoundDrawer);
                return;
            }
        }
        if open && !prev {
            self.wake_bound_sync(SftpInstanceKey::BoundDrawer);
        }
        self.bump_revision();
    }

    pub fn is_queue_expanded(&self) -> bool {
        self.queue_expanded.load(Ordering::Acquire)
    }

    pub fn toggle_queue_expanded(&self) {
        let prev = self.queue_expanded.load(Ordering::Acquire);
        self.queue_expanded.store(!prev, Ordering::Release);
        self.bump_revision();
    }

    pub fn config(&self) -> SftpConfig {
        self.config.read().clone()
    }

    pub fn set_config(&self, cfg: SftpConfig) {
        let cfg = cfg.clamped();
        let request_timeout = cfg.request_timeout();
        self.transfer_gate
            .set_max_parallel(cfg.max_parallel_transfers);
        {
            let mut instances = self.instances.write();
            for (&key, pane) in &mut *instances {
                pane.snap.conflict_policy = cfg.conflict_policy;
                pane.snap.external_editor.clone_from(&cfg.external_editor);
                pane.snap.follow_terminal_cwd = cfg.follow_terminal_cwd;
                pane.snap.show_hidden = cfg.show_hidden;
                pane.snap.sort_column = cfg.sort_column;
                pane.snap.sort_ascending = cfg.sort_ascending;
                if key.is_drawer() {
                    pane.snap.follow_active_ssh = cfg.follow_active_ssh;
                }
                if let Some(ref client) = pane.client {
                    client.set_request_timeout(request_timeout);
                }
                pane.sync_bookmarks(&cfg);
            }
        }
        *self.config.write() = cfg;
        self.bump_revision();
    }

    /// Updates the maximum parallel SFTP transfer limit (clamped to `1..=8`) and applies it live.
    pub fn set_max_parallel_transfers(&self, count: usize) -> SftpConfig {
        let mut cfg = self.config();
        cfg.max_parallel_transfers =
            count.clamp(MIN_MAX_PARALLEL_TRANSFERS, MAX_MAX_PARALLEL_TRANSFERS);
        let out = cfg.clone();
        self.set_config(cfg);
        out
    }

    /// Updates the per-request SFTP timeout (clamped to 5–300s) and propagates it live to all
    /// connected SFTP clients.
    pub fn set_request_timeout_secs(&self, secs: u64) -> SftpConfig {
        let mut cfg = self.config();
        cfg.request_timeout_secs =
            secs.clamp(MIN_SFTP_REQUEST_TIMEOUT_SECS, MAX_SFTP_REQUEST_TIMEOUT_SECS);
        let out = cfg.clone();
        self.set_config(cfg);
        out
    }

    pub fn set_conflict_policy(&self, policy: TransferConflictPolicy) -> SftpConfig {
        let mut cfg = self.config();
        cfg.conflict_policy = policy;
        let out = cfg.clone();
        self.set_config(cfg);
        out
    }

    pub fn set_auto_upload_edited_files(&self, enabled: bool) -> SftpConfig {
        let mut cfg = self.config();
        cfg.auto_upload_edited_files = enabled;
        let out = cfg.clone();
        self.set_config(cfg);
        out
    }

    pub fn set_show_hidden_global(&self, show: bool) -> SftpConfig {
        let mut cfg = self.config();
        cfg.show_hidden = show;
        let out = cfg.clone();
        self.set_config(cfg);
        out
    }

    pub fn set_follow_active_ssh_global(&self, follow: bool) -> SftpConfig {
        let mut cfg = self.config();
        cfg.follow_active_ssh = follow;
        let out = cfg.clone();
        self.set_config(cfg);
        out
    }

    pub fn set_follow_terminal_cwd_global(&self, follow: bool) -> SftpConfig {
        let mut cfg = self.config();
        cfg.follow_terminal_cwd = follow;
        let out = cfg.clone();
        self.set_config(cfg);
        out
    }

    /// Resets preference knobs exposed in the SFTP Settings tab to defaults while preserving
    /// user bookmarks and pane layout preferences.
    pub fn reset_settings_to_defaults(&self) -> SftpConfig {
        let def = SftpConfig::default();
        let mut cfg = self.config();
        cfg.request_timeout_secs = def.request_timeout_secs;
        cfg.max_parallel_transfers = def.max_parallel_transfers;
        cfg.conflict_policy = def.conflict_policy;
        cfg.follow_active_ssh = def.follow_active_ssh;
        cfg.follow_terminal_cwd = def.follow_terminal_cwd;
        cfg.show_hidden = def.show_hidden;
        cfg.auto_upload_edited_files = def.auto_upload_edited_files;
        let out = cfg.clone();
        self.set_config(cfg);
        out
    }

    fn spawn_cleanup_edit_sessions(&self, sessions: Vec<RemoteFileEditSession>) {
        if sessions.is_empty() {
            return;
        }
        self.tokio_handle().spawn_blocking(move || {
            drop(sessions);
        });
    }

    fn spawn_cleanup_preview_files(&self, files: Vec<(PathBuf, PathBuf)>) {
        if files.is_empty() {
            return;
        }
        self.tokio_handle().spawn(async move {
            for (local_path, local_dir) in files {
                if let Err(err) = tokio::fs::remove_file(&local_path).await
                    && err.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::debug!(
                        path = %local_path.display(),
                        %err,
                        "failed to remove preview temp file"
                    );
                }
                if let Err(err) = tokio::fs::remove_dir(&local_dir).await
                    && err.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::debug!(
                        path = %local_dir.display(),
                        %err,
                        "failed to remove preview temp dir"
                    );
                }
            }
        });
    }

    pub fn activate(&self, raw_cfg: Option<&toml::Value>, services: Option<&ServiceRegistry>) {
        self.active.store(true, Ordering::Release);
        self.set_config(SftpConfig::from_toml(raw_cfg));
        if let Some(svc) = services {
            self.sync_services(svc);
        }
        if !self.history_loaded.swap(true, Ordering::AcqRel)
            && self.transfer_history.storage_path().is_some()
        {
            let handle = self.tokio_handle();
            let notify = Arc::clone(&self.notify);
            self.transfer_history.spawn_load_async(&handle, move || {
                notify.notify_waiters();
            });
        }
        self.bump_revision();
    }

    pub fn deactivate(&self) {
        self.active.store(false, Ordering::Release);
        self.drawer_open.store(false, Ordering::Release);
        self.transfers.cancel_all();
        self.transfer_gate.wake_waiters();
        self.conflicts.cancel_all();
        let mut sessions_to_cleanup = Vec::new();
        let mut preview_files_to_cleanup = Vec::new();
        let mut clients_to_close = Vec::new();
        {
            let mut guard = self.instances.write();
            for pane in guard.values_mut() {
                pane.connect_seq = pane.connect_seq.wrapping_add(1);
                pane.nav_seq = pane.nav_seq.wrapping_add(1);
                pane.abort_watcher();
                pane.cancel_search();
                pane.cancel_compare();
                pane.snap.compare = None;
                pane.snap.operation_dialog = None;
                pane.clear_pending_delete();
                pane.close_context_menu();
                pane.clear_remote_selection();
                pane.clear_local_selection();
                sessions_to_cleanup.extend(pane.cleanup_all_remote_edits());
                if let Some(paths) = pane.take_preview_temp_files() {
                    preview_files_to_cleanup.push(paths);
                }
                if let Some(client) = pane.client.take() {
                    clients_to_close.push(client);
                }
                pane.snap.connection = SftpConnectionState::Disconnected;
                pane.snap.active_input = SftpActiveInput::None;
                pane.snap.input_edit.clear();
                pane.snap.input_buffer.clear();
                pane.snap.drag_out.active_drag = None;
            }
        }
        self.session_cwds.write().clear();
        self.osc7_authoritative_sessions.write().clear();
        self.exec_cwd_active_sessions.write().clear();
        self.last_prompt_hints.write().clear();
        *self.focused_instance.write() = None;
        *self.focused_browser.write() = None;
        *self.ssh_profiles_service.write() = None;
        self.has_focused_input.store(false, Ordering::Release);
        self.has_focused_browser.store(false, Ordering::Release);
        self.has_open_preview.store(false, Ordering::Release);
        self.has_open_modal.store(false, Ordering::Release);
        self.has_open_context_menu.store(false, Ordering::Release);
        self.spawn_cleanup_edit_sessions(sessions_to_cleanup);
        self.spawn_cleanup_preview_files(preview_files_to_cleanup);
        if !clients_to_close.is_empty() {
            self.tokio_handle().spawn(async move {
                for client in clients_to_close {
                    if let Err(err) = client.close().await {
                        tracing::debug!(%err, "failed to close SFTP client on deactivate");
                    }
                }
            });
        }
        self.bump_revision();
    }

    pub fn sync_services(&self, services: &ServiceRegistry) {
        if self.runtime_handle.read().is_none()
            && let Some(async_svc) = services.get::<AsyncRuntimeService>()
        {
            *self.runtime_handle.write() = Some(async_svc.handle().clone());
        }
        let next_profiles = services.get::<RwLock<Vec<SshProfile>>>();
        let unchanged = {
            let cur = self.ssh_profiles_service.read();
            match (cur.as_ref(), next_profiles.as_ref()) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        };
        if !unchanged {
            *self.ssh_profiles_service.write() = next_profiles;
        }
    }

    pub fn tokio_handle(&self) -> tokio::runtime::Handle {
        if let Some(h) = self.runtime_handle.read().as_ref() {
            return h.clone();
        }
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            return h;
        }
        self.fallback_runtime
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .thread_name("pawsh-sftp-io")
                    .build()
                    .expect("build fallback SFTP Tokio runtime")
            })
            .handle()
            .clone()
    }

    pub fn session_registry(&self) -> &Arc<SshSessionRegistry> {
        &self.session_registry
    }

    /// Lists live SSH sessions available for one-click SFTP binding.
    pub fn live_ssh_sessions(&self) -> Vec<(SessionId, String)> {
        self.session_registry
            .list()
            .into_iter()
            .filter(LiveSshSession::is_connected)
            .map(|s| (s.session_id(), s.profile().display_address()))
            .collect()
    }

    /// Returns SSH profiles from the shared `pawsh-plugin-ssh` service when available (avoiding
    /// redundant `~/.ssh/config` disk parses), falling back to a one-time background disk load.
    pub fn saved_profiles(self: &Arc<Self>) -> Vec<SshProfile> {
        if let Some(shared_profiles) = self.ssh_profiles_service.read().as_ref() {
            return shared_profiles.read().clone();
        }
        if !self.profiles_loaded.swap(true, Ordering::AcqRel) {
            let shared = Arc::clone(self);
            let handle = self.tokio_handle();
            handle.spawn(async move {
                let profiles = tokio::task::spawn_blocking(|| {
                    SshConfigLoader::load_default().unwrap_or_default()
                })
                .await
                .unwrap_or_default();
                *shared.saved_profiles.write() = profiles;
                shared.bump_revision();
            });
        }
        self.saved_profiles.read().clone()
    }

    pub fn ensure_instance(&self, key: SftpInstanceKey) -> SftpInstanceSnapshot {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.sync_bookmarks(&cfg);
        pane.snap.clone()
    }

    pub fn snapshot_instance(self: &Arc<Self>, key: SftpInstanceKey) -> SftpInstanceSnapshot {
        self.snapshot_instance_with_revision(key).1
    }

    /// Captures `(revision, snapshot)` under the `instances` read lock so a cached snapshot can
    /// never be stamped with a post-mutation revision from a concurrent background task.
    pub fn snapshot_instance_with_revision(
        self: &Arc<Self>,
        key: SftpInstanceKey,
    ) -> (u64, SftpInstanceSnapshot) {
        let should_load_local = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.sync_bookmarks(&cfg);
            if pane.local_loaded_once {
                false
            } else {
                pane.local_loaded_once = true;
                true
            }
        };
        if should_load_local {
            self.spawn_refresh_local(key);
        }
        let guard = self.instances.read();
        let rev = self.revision();
        let snap = guard.get(&key).map_or_else(
            || SftpSessionPane::new(key, &self.config.read()).snap,
            |p| p.snap.clone(),
        );
        (rev, snap)
    }

    // -----------------------------------------------------------------------
    // Resumable, Conflict-Aware Uploads & Downloads
    // -----------------------------------------------------------------------

    pub(crate) fn active_client(&self, key: SftpInstanceKey) -> Option<Arc<SftpClient>> {
        self.instances
            .read()
            .get(&key)
            .and_then(|p| p.client.clone())
    }

    pub(crate) fn connection_label(&self, key: SftpInstanceKey) -> Option<String> {
        self.instances
            .read()
            .get(&key)
            .and_then(|p| p.snap.connection.label().map(ToString::to_string))
    }

    pub(crate) fn refresh_open_modal_flag(
        instances: &HashMap<SftpInstanceKey, SftpSessionPane>,
        flag: &AtomicBool,
    ) {
        let any = instances.values().any(|p| {
            p.snap.compare.is_some()
                || p.snap.operation_dialog.is_some()
                || !p.snap.pending_delete.is_empty()
        });
        flag.store(any, Ordering::Release);
    }

    pub(crate) fn refresh_open_context_menu_flag(
        instances: &HashMap<SftpInstanceKey, SftpSessionPane>,
        flag: &AtomicBool,
    ) {
        let any = instances.values().any(|p| p.snap.context_menu.is_some());
        flag.store(any, Ordering::Release);
    }
}
