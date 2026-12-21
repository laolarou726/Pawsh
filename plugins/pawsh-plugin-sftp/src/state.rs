//! Thread-safe state management and non-blocking async Tokio operations for `pawsh.sftp`.
//!
//! Supports independent simultaneous instances:
//! - [`SftpInstanceKey::BoundDrawer`]: right-docked drawer attached to the active/locked SSH session
//! - [`SftpInstanceKey::BoundTab`]: full dual-pane workspace tab bound to a specific SSH session
//! - [`SftpInstanceKey::Standalone`]: independent dual-pane tab or standalone OS window

use crate::transfers::{
    TransferDirection, TransferId, TransferQueue, format_permissions_octal, normalize_remote_path,
    parse_octal_mode, parse_quick_connect_target, remote_parent_path, system_time_to_unix_secs,
};
use gpui::{App, Keystroke};
use parking_lot::RwLock;
use pawsh_core::SessionId;
use pawsh_plugin_api::{AsyncRuntimeService, ServiceRegistry};
use pawsh_ssh::{
    LiveSshSession, SftpBinding, SftpClient, SftpDirEntry, SftpError, SftpFileKind,
    SshConfigLoader, SshConnectOptions, SshProfile, SshSessionRegistry, TransferCancelToken,
    TransferProgress, join_remote_path, validate_sftp_entry_name,
};
use pawsh_ui::{TextEditOutcome, TextEditState};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::task::JoinHandle;

/// Sort column for Local & Remote SFTP file tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortColumn {
    #[default]
    Name,
    Size,
    Permissions,
    Modified,
}

/// Persistent user configuration for `pawsh.sftp`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SftpConfig {
    pub show_hidden: bool,
    pub follow_active_ssh: bool,
    pub drawer_width_px: u32,
    pub default_local_dir: Option<PathBuf>,
    pub sort_column: SortColumn,
    pub sort_ascending: bool,
}

impl Default for SftpConfig {
    fn default() -> Self {
        Self {
            show_hidden: false,
            follow_active_ssh: true,
            drawer_width_px: 380,
            default_local_dir: None,
            sort_column: SortColumn::Name,
            sort_ascending: true,
        }
    }
}

impl SftpConfig {
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }

    pub fn clamped(mut self) -> Self {
        self.drawer_width_px = self.drawer_width_px.clamp(280, 640);
        self
    }

    pub fn initial_local_dir(&self) -> PathBuf {
        self.default_local_dir
            .clone()
            .filter(|p| p.is_dir())
            .or_else(dirs::home_dir)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

/// Identifies an SFTP browser surface so bound drawers, bound tabs, and standalone windows
/// maintain cleanly isolated navigation and connections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SftpInstanceKey {
    BoundDrawer,
    BoundTab(SessionId),
    Standalone,
}

impl SftpInstanceKey {
    pub fn is_drawer(self) -> bool {
        matches!(self, Self::BoundDrawer)
    }

    pub fn is_standalone(self) -> bool {
        matches!(self, Self::Standalone)
    }

    pub fn bound_session(self) -> Option<SessionId> {
        match self {
            Self::BoundTab(sid) => Some(sid),
            Self::BoundDrawer | Self::Standalone => None,
        }
    }

    pub fn id_slug(self) -> String {
        match self {
            Self::BoundDrawer => "drawer".to_string(),
            Self::BoundTab(sid) => format!("tab-{}", sid.as_u64()),
            Self::Standalone => "standalone".to_string(),
        }
    }
}

/// Entry displayed in the Local Filesystem pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified_secs: Option<u64>,
}

/// Connection status of an [`SftpInstanceKey`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SftpConnectionState {
    Disconnected,
    Connecting {
        label: String,
    },
    Connected {
        label: String,
        binding: SftpBinding,
        epoch: u64,
    },
    Reconnecting {
        label: String,
    },
    Error(String),
}

impl SftpConnectionState {
    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            Self::Connecting { label }
            | Self::Connected { label, .. }
            | Self::Reconnecting { label } => Some(label.as_str()),
            Self::Disconnected | Self::Error(_) => None,
        }
    }
}

/// Active inline text input mode for an SFTP browser pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SftpActiveInput {
    #[default]
    None,
    QuickConnect,
    LocalPath,
    RemotePath,
    SearchFilter,
    NewFolder,
    Rename {
        original_path: String,
        original_name: String,
    },
    Chmod {
        target_path: String,
        target_name: String,
    },
    UploadLocalPath,
}

impl SftpActiveInput {
    pub fn is_active(&self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Immutable snapshot of an SFTP instance rendered by GPUI with zero lock holding.
#[derive(Clone, Debug)]
pub struct SftpInstanceSnapshot {
    pub key: SftpInstanceKey,
    pub connection: SftpConnectionState,
    pub bound_session_id: Option<SessionId>,
    pub follow_active_ssh: bool,
    pub local_dir: PathBuf,
    pub local_entries: Vec<LocalEntry>,
    pub local_loading: bool,
    pub local_error: Option<String>,
    pub selected_local: Option<PathBuf>,
    pub remote_dir: String,
    pub remote_home: String,
    pub remote_entries: Vec<SftpDirEntry>,
    pub remote_loading: bool,
    pub remote_error: Option<String>,
    pub selected_remote: Option<String>,
    pub search_query: String,
    pub sort_column: SortColumn,
    pub sort_ascending: bool,
    pub show_hidden: bool,
    pub quick_connect_draft: String,
    pub active_input: SftpActiveInput,
    pub input_buffer: String,
    pub input_edit: TextEditState,
    pub pending_delete: Option<SftpDirEntry>,
    pub status_banner: Option<(bool, String)>,
}

impl SftpInstanceSnapshot {
    /// Returns filtered and sorted remote entries respecting `show_hidden`, `search_query`,
    /// `sort_column`, and `sort_ascending` (directories always grouped first).
    pub fn visible_remote_entries(&self) -> Vec<&SftpDirEntry> {
        let q = self.search_query.trim().to_ascii_lowercase();
        let mut list: Vec<&SftpDirEntry> = self
            .remote_entries
            .iter()
            .filter(|e| self.show_hidden || !e.name.starts_with('.'))
            .filter(|e| q.is_empty() || e.name.to_ascii_lowercase().contains(&q))
            .collect();

        let col = self.sort_column;
        let asc = self.sort_ascending;
        list.sort_by(|a, b| {
            let a_dir = a.metadata.kind == SftpFileKind::Directory;
            let b_dir = b.metadata.kind == SftpFileKind::Directory;
            let dir_ord = b_dir.cmp(&a_dir);
            if dir_ord != std::cmp::Ordering::Equal {
                return dir_ord;
            }
            let ord = match col {
                SortColumn::Name => a
                    .name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
                    .then_with(|| a.name.cmp(&b.name)),
                SortColumn::Size => a.metadata.size.cmp(&b.metadata.size),
                SortColumn::Permissions => a.metadata.permissions.cmp(&b.metadata.permissions),
                SortColumn::Modified => a.metadata.mtime.cmp(&b.metadata.mtime),
            };
            if asc { ord } else { ord.reverse() }
        });
        list
    }

    /// Returns filtered and sorted local entries respecting `show_hidden`, `search_query`,
    /// `sort_column`, and `sort_ascending` (directories always grouped first).
    pub fn visible_local_entries(&self) -> Vec<&LocalEntry> {
        let q = self.search_query.trim().to_ascii_lowercase();
        let mut list: Vec<&LocalEntry> = self
            .local_entries
            .iter()
            .filter(|e| self.show_hidden || !e.name.starts_with('.'))
            .filter(|e| q.is_empty() || e.name.to_ascii_lowercase().contains(&q))
            .collect();

        let col = self.sort_column;
        let asc = self.sort_ascending;
        list.sort_by(|a, b| {
            let dir_ord = b.is_dir.cmp(&a.is_dir);
            if dir_ord != std::cmp::Ordering::Equal {
                return dir_ord;
            }
            let ord = match col {
                SortColumn::Name | SortColumn::Permissions => a
                    .name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
                    .then_with(|| a.name.cmp(&b.name)),
                SortColumn::Size => a.size.cmp(&b.size),
                SortColumn::Modified => a.modified_secs.cmp(&b.modified_secs),
            };
            if asc { ord } else { ord.reverse() }
        });
        list
    }

    pub fn selected_remote_entry(&self) -> Option<&SftpDirEntry> {
        let sel = self.selected_remote.as_deref()?;
        self.remote_entries.iter().find(|e| e.path == sel)
    }
}

struct SftpSessionPane {
    snap: SftpInstanceSnapshot,
    client: Option<Arc<tokio::sync::Mutex<SftpClient>>>,
    epoch_watcher: Option<JoinHandle<()>>,
    local_loaded_once: bool,
    /// Suppresses automatic re-attachment for this SSH session after an explicit Disconnect
    /// or an attach failure, until the user manually reconnects or switches to another session.
    auto_attach_suppressed_for: Option<SessionId>,
}

impl SftpSessionPane {
    fn new(key: SftpInstanceKey, cfg: &SftpConfig) -> Self {
        Self {
            snap: SftpInstanceSnapshot {
                key,
                connection: SftpConnectionState::Disconnected,
                bound_session_id: key.bound_session(),
                follow_active_ssh: cfg.follow_active_ssh,
                local_dir: cfg.initial_local_dir(),
                local_entries: Vec::new(),
                local_loading: false,
                local_error: None,
                selected_local: None,
                remote_dir: "/".to_string(),
                remote_home: "/".to_string(),
                remote_entries: Vec::new(),
                remote_loading: false,
                remote_error: None,
                selected_remote: None,
                search_query: String::new(),
                sort_column: cfg.sort_column,
                sort_ascending: cfg.sort_ascending,
                show_hidden: cfg.show_hidden,
                quick_connect_draft: String::new(),
                active_input: SftpActiveInput::None,
                input_buffer: String::new(),
                input_edit: TextEditState::default(),
                pending_delete: None,
                status_banner: None,
            },
            client: None,
            epoch_watcher: None,
            local_loaded_once: false,
            auto_attach_suppressed_for: None,
        }
    }

    fn abort_watcher(&mut self) {
        if let Some(h) = self.epoch_watcher.take() {
            h.abort();
        }
    }

    fn sync_input_buffer(&mut self) {
        self.snap.input_buffer = self.snap.input_edit.text().to_string();
        match self.snap.active_input {
            SftpActiveInput::SearchFilter => {
                self.snap.search_query = self.snap.input_buffer.clone();
            }
            SftpActiveInput::QuickConnect => {
                self.snap.quick_connect_draft = self.snap.input_buffer.clone();
            }
            _ => {}
        }
    }
}

/// UI mutation messages routed to `pawsh.sftp` via `HostAction::PluginMessage`.
#[derive(Clone, Debug)]
pub enum SftpUiMsg {
    ToggleDrawer,
    SetDrawerOpen(bool),
    ToggleQueueExpanded,
    ToggleFollowActiveSsh(SftpInstanceKey),
    ToggleShowHidden(SftpInstanceKey),
    SetSort(SftpInstanceKey, SortColumn),
    FocusInput {
        key: SftpInstanceKey,
        input: SftpActiveInput,
        initial: String,
    },
    SetInputSelection {
        key: SftpInstanceKey,
        anchor: Option<usize>,
        cursor: usize,
    },
    CancelInput(SftpInstanceKey),
    SubmitInput(SftpInstanceKey),
    AttachBoundSession {
        key: SftpInstanceKey,
        session_id: SessionId,
    },
    ConnectStandaloneProfile {
        key: SftpInstanceKey,
        profile: Box<SshProfile>,
    },
    ConnectQuickTarget {
        key: SftpInstanceKey,
        raw: String,
    },
    Disconnect(SftpInstanceKey),
    RefreshRemote(SftpInstanceKey),
    NavigateRemote {
        key: SftpInstanceKey,
        path: String,
    },
    RemoteUp(SftpInstanceKey),
    RemoteHome(SftpInstanceKey),
    SelectRemote {
        key: SftpInstanceKey,
        path: String,
    },
    RefreshLocal(SftpInstanceKey),
    NavigateLocal {
        key: SftpInstanceKey,
        path: PathBuf,
    },
    LocalUp(SftpInstanceKey),
    LocalHome(SftpInstanceKey),
    SelectLocal {
        key: SftpInstanceKey,
        path: PathBuf,
    },
    UploadSelected(SftpInstanceKey),
    UploadPath {
        key: SftpInstanceKey,
        local_path: PathBuf,
    },
    DownloadSelected(SftpInstanceKey),
    DownloadEntry {
        key: SftpInstanceKey,
        entry: SftpDirEntry,
    },
    RequestDelete {
        key: SftpInstanceKey,
        entry: SftpDirEntry,
    },
    CancelDelete(SftpInstanceKey),
    ConfirmDelete(SftpInstanceKey),
    CancelTransfer(TransferId),
    ClearFinishedTransfers,
    ClearBanner(SftpInstanceKey),
    OpenStandaloneTab,
    OpenStandaloneWindow,
    OpenBoundTab(Option<SessionId>),
    DockBoundSession(Option<SessionId>),
}

/// Thread-safe shared state powering `SftpPlugin` and `SftpUiPlugin`.
pub struct SftpSharedState {
    active: AtomicBool,
    drawer_open: AtomicBool,
    queue_expanded: AtomicBool,
    revision: AtomicU64,
    config: RwLock<SftpConfig>,
    instances: RwLock<HashMap<SftpInstanceKey, SftpSessionPane>>,
    focused_instance: RwLock<Option<SftpInstanceKey>>,
    last_active_ssh_session: RwLock<Option<SessionId>>,
    saved_profiles: RwLock<Vec<SshProfile>>,
    profiles_loaded: AtomicBool,
    pub transfers: Arc<TransferQueue>,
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
        Self {
            active: AtomicBool::new(false),
            drawer_open: AtomicBool::new(false),
            queue_expanded: AtomicBool::new(false),
            revision: AtomicU64::new(1),
            config: RwLock::new(SftpConfig::default()),
            instances: RwLock::new(HashMap::new()),
            focused_instance: RwLock::new(None),
            last_active_ssh_session: RwLock::new(None),
            saved_profiles: RwLock::new(Vec::new()),
            profiles_loaded: AtomicBool::new(false),
            transfers: Arc::new(TransferQueue::new()),
            session_registry,
            runtime_handle: RwLock::new(None),
            fallback_runtime: OnceLock::new(),
        }
    }

    pub fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::Release);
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
        self.drawer_open.store(open, Ordering::Release);
        if !open && *self.focused_instance.read() == Some(SftpInstanceKey::BoundDrawer) {
            self.cancel_input(SftpInstanceKey::BoundDrawer);
            return;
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
        *self.config.write() = cfg;
        self.bump_revision();
    }

    pub fn activate(&self, raw_cfg: Option<&toml::Value>, services: Option<&ServiceRegistry>) {
        self.active.store(true, Ordering::Release);
        self.set_config(SftpConfig::from_toml(raw_cfg));
        if let Some(svc) = services {
            self.sync_services(svc);
        }
        self.bump_revision();
    }

    pub fn deactivate(&self) {
        self.active.store(false, Ordering::Release);
        self.drawer_open.store(false, Ordering::Release);
        self.transfers.cancel_all();
        let mut guard = self.instances.write();
        for pane in guard.values_mut() {
            pane.abort_watcher();
            pane.client = None;
            pane.snap.connection = SftpConnectionState::Disconnected;
            pane.snap.active_input = SftpActiveInput::None;
            pane.snap.input_edit.clear();
            pane.snap.input_buffer.clear();
        }
        *self.focused_instance.write() = None;
        self.bump_revision();
    }

    pub fn sync_services(&self, services: &ServiceRegistry) {
        if let Some(async_svc) = services.get::<AsyncRuntimeService>() {
            *self.runtime_handle.write() = Some(async_svc.handle().clone());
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

    /// Returns cached `~/.ssh/config` profiles, loading lazily on background Tokio thread once.
    pub fn saved_profiles(self: &Arc<Self>) -> Vec<SshProfile> {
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
        pane.snap.clone()
    }

    pub fn snapshot_instance(self: &Arc<Self>, key: SftpInstanceKey) -> SftpInstanceSnapshot {
        let should_load_local = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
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
        self.instances.read().get(&key).map_or_else(
            || SftpSessionPane::new(key, &self.config.read()).snap,
            |p| p.snap.clone(),
        )
    }

    /// Synchronizes the bound right-drawer or bound workspace tab with the active SSH session.
    pub fn sync_bound_session_from_view(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        active_session_id: Option<SessionId>,
    ) {
        if let Some(sid) = active_session_id
            && self.session_registry.get(sid).is_some()
        {
            *self.last_active_ssh_session.write() = Some(sid);
        }

        let target_sid = match key {
            SftpInstanceKey::Standalone => return,
            SftpInstanceKey::BoundTab(fixed_sid) => Some(fixed_sid),
            SftpInstanceKey::BoundDrawer => {
                let (follow, locked_sid) = {
                    let mut guard = self.instances.write();
                    let cfg = self.config.read().clone();
                    let pane = guard
                        .entry(key)
                        .or_insert_with(|| SftpSessionPane::new(key, &cfg));
                    (pane.snap.follow_active_ssh, pane.snap.bound_session_id)
                };
                if follow {
                    active_session_id
                        .filter(|sid| self.session_registry.get(*sid).is_some())
                        .or_else(|| {
                            locked_sid.filter(|sid| self.session_registry.get(*sid).is_some())
                        })
                } else {
                    locked_sid
                }
            }
        };

        let Some(sid) = target_sid else {
            return;
        };

        if self.needs_bound_attach(key, sid)
            && self
                .session_registry
                .get(sid)
                .is_some_and(|l| l.is_connected())
        {
            self.spawn_attach_bound(key, sid);
        }
    }

    /// Returns `true` when `key` should automatically attach to `sid`, returning `false` if the
    /// instance is already connected/connecting/errored on `sid` or was explicitly disconnected.
    pub fn needs_bound_attach(&self, key: SftpInstanceKey, sid: SessionId) -> bool {
        let guard = self.instances.read();
        match guard.get(&key) {
            Some(pane) => {
                let already_same = pane.snap.bound_session_id == Some(sid);
                let settled_for_same = already_same
                    && (matches!(
                        pane.snap.connection,
                        SftpConnectionState::Connected { .. }
                            | SftpConnectionState::Connecting { .. }
                            | SftpConnectionState::Reconnecting { .. }
                            | SftpConnectionState::Error(_)
                    ) || pane.auto_attach_suppressed_for == Some(sid));
                !settled_for_same
            }
            None => true,
        }
    }

    #[cfg(test)]
    pub(crate) fn set_bound_error_for_test(&self, key: SftpInstanceKey, sid: SessionId, err: &str) {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.snap.bound_session_id = Some(sid);
        pane.auto_attach_suppressed_for = Some(sid);
        pane.snap.connection = SftpConnectionState::Error(err.to_string());
    }

    pub fn last_active_ssh_session(&self) -> Option<SessionId> {
        self.last_active_ssh_session
            .read()
            .filter(|sid| self.session_registry.get(*sid).is_some())
            .or_else(|| {
                self.session_registry
                    .list()
                    .into_iter()
                    .find(LiveSshSession::is_connected)
                    .map(|s| s.session_id())
            })
    }

    pub fn handle_session_closed(&self, closed_id: SessionId) {
        if *self.last_active_ssh_session.read() == Some(closed_id) {
            *self.last_active_ssh_session.write() = None;
        }
        let mut changed = false;
        let mut guard = self.instances.write();
        for pane in guard.values_mut() {
            if pane.auto_attach_suppressed_for == Some(closed_id) {
                pane.auto_attach_suppressed_for = None;
            }
            if pane.snap.bound_session_id == Some(closed_id)
                && matches!(
                    pane.snap.connection,
                    SftpConnectionState::Connected {
                        binding: SftpBinding::BoundToSession(_),
                        ..
                    } | SftpConnectionState::Connecting { .. }
                        | SftpConnectionState::Reconnecting { .. }
                )
            {
                pane.abort_watcher();
                pane.client = None;
                pane.snap.connection = SftpConnectionState::Disconnected;
                pane.snap.remote_entries.clear();
                changed = true;
            }
        }
        if changed {
            self.bump_revision();
        }
    }

    pub fn focused_input(&self) -> Option<(SftpInstanceKey, SftpActiveInput)> {
        let key = (*self.focused_instance.read())?;
        let guard = self.instances.read();
        let pane = guard.get(&key)?;
        if pane.snap.active_input.is_active() {
            Some((key, pane.snap.active_input.clone()))
        } else {
            None
        }
    }

    pub fn focus_input(&self, key: SftpInstanceKey, input: &SftpActiveInput, initial: String) {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.snap.active_input = input.clone();
        pane.snap.input_edit = TextEditState::new(initial);
        pane.snap.input_buffer = pane.snap.input_edit.text().to_string();
        if matches!(input, SftpActiveInput::None) {
            *self.focused_instance.write() = None;
        } else {
            *self.focused_instance.write() = Some(key);
        }
        self.bump_revision();
    }

    pub fn set_input_selection(&self, key: SftpInstanceKey, anchor: Option<usize>, cursor: usize) {
        let mut guard = self.instances.write();
        let Some(pane) = guard.get_mut(&key) else {
            return;
        };
        if !pane.snap.active_input.is_active() {
            return;
        }
        pane.snap.input_edit.set_selection(anchor, cursor);
        *self.focused_instance.write() = Some(key);
        self.bump_revision();
    }

    pub fn handle_focused_keystroke(&self, keystroke: &Keystroke, cx: &mut App) -> TextEditOutcome {
        let Some(key) = *self.focused_instance.read() else {
            return TextEditOutcome::Ignored;
        };
        let mut guard = self.instances.write();
        let Some(pane) = guard.get_mut(&key) else {
            return TextEditOutcome::Ignored;
        };
        if !pane.snap.active_input.is_active() {
            return TextEditOutcome::Ignored;
        }
        let outcome = pane.snap.input_edit.handle_keystroke(keystroke, cx, false);
        match outcome {
            TextEditOutcome::TextChanged => {
                pane.sync_input_buffer();
                drop(guard);
                self.bump_revision();
            }
            TextEditOutcome::SelectionChanged => {
                drop(guard);
                self.bump_revision();
            }
            TextEditOutcome::Ignored => {}
        }
        outcome
    }

    pub fn copy_focused_selection(&self) -> Option<String> {
        let key = (*self.focused_instance.read())?;
        let guard = self.instances.read();
        let pane = guard.get(&key)?;
        if !pane.snap.active_input.is_active() {
            return None;
        }
        Some(pane.snap.input_edit.copy_text(false).unwrap_or_default())
    }

    pub fn cancel_input(&self, key: SftpInstanceKey) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            if matches!(pane.snap.active_input, SftpActiveInput::QuickConnect) {
                pane.snap.quick_connect_draft = pane.snap.input_edit.text().to_string();
            }
            pane.snap.active_input = SftpActiveInput::None;
            pane.snap.input_edit.clear();
            pane.snap.input_buffer.clear();
        }
        if *self.focused_instance.read() == Some(key) {
            *self.focused_instance.write() = None;
        }
        self.bump_revision();
    }

    /// Handles text insertion / backspace inside the currently focused SFTP input field.
    pub fn edit_focused_input(&self, op: InputEditOp) -> Option<SftpInstanceKey> {
        let key = (*self.focused_instance.read())?;
        let mut guard = self.instances.write();
        let pane = guard.get_mut(&key)?;
        if !pane.snap.active_input.is_active() {
            return None;
        }
        match op {
            InputEditOp::Insert(text) => {
                pane.snap.input_edit.insert_single_line(&text);
            }
            InputEditOp::Backspace => {
                pane.snap.input_edit.backspace();
            }
            InputEditOp::Clear => {
                pane.snap.input_edit.clear();
            }
        }
        pane.sync_input_buffer();
        self.bump_revision();
        Some(key)
    }

    /// Commits the focused inline input (QuickConnect, Navigate, Search, NewFolder, Rename, Chmod, Upload).
    pub fn submit_input(self: &Arc<Self>, key: SftpInstanceKey) {
        let (mode, text, remote_dir) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            let mode = std::mem::take(&mut pane.snap.active_input);
            let text = pane.snap.input_edit.text().to_string();
            pane.snap.input_edit.clear();
            pane.snap.input_buffer.clear();
            if matches!(mode, SftpActiveInput::QuickConnect) {
                pane.snap.quick_connect_draft.clone_from(&text);
            }
            (mode, text, pane.snap.remote_dir.clone())
        };
        if *self.focused_instance.read() == Some(key) {
            *self.focused_instance.write() = None;
        }

        let trimmed = text.trim();
        match mode {
            SftpActiveInput::None => {}
            SftpActiveInput::SearchFilter => {
                if let Some(pane) = self.instances.write().get_mut(&key) {
                    pane.snap.search_query = trimmed.to_string();
                }
            }
            SftpActiveInput::QuickConnect => {
                if !trimmed.is_empty() {
                    self.connect_quick_target(key, trimmed);
                }
            }
            SftpActiveInput::LocalPath => {
                if !trimmed.is_empty() {
                    let expanded = expand_local_tilde(trimmed);
                    self.navigate_local(key, expanded);
                }
            }
            SftpActiveInput::RemotePath => {
                if !trimmed.is_empty() {
                    let norm = normalize_remote_path(trimmed);
                    self.spawn_navigate_remote(key, &norm);
                }
            }
            SftpActiveInput::NewFolder => {
                if !trimmed.is_empty() && !trimmed.contains('/') {
                    let target = join_remote_path(&remote_dir, trimmed);
                    self.spawn_mkdir(key, target, trimmed.to_string());
                } else if !trimmed.is_empty() {
                    self.set_banner(key, true, "Folder name cannot contain '/'".to_string());
                }
            }
            SftpActiveInput::Rename { original_path, .. } => {
                if !trimmed.is_empty() && !trimmed.contains('/') {
                    let parent = remote_parent_path(&original_path);
                    let new_path = join_remote_path(&parent, trimmed);
                    self.spawn_rename(key, original_path, new_path, trimmed.to_string());
                } else if !trimmed.is_empty() {
                    self.set_banner(key, true, "New name cannot contain '/'".to_string());
                }
            }
            SftpActiveInput::Chmod { target_path, .. } => {
                if let Some(mode_val) = parse_octal_mode(trimmed) {
                    self.spawn_chmod(key, target_path, mode_val);
                } else {
                    self.set_banner(
                        key,
                        true,
                        format!("Invalid octal mode '{trimmed}' (example: 0755)"),
                    );
                }
            }
            SftpActiveInput::UploadLocalPath => {
                if !trimmed.is_empty() {
                    let path = expand_local_tilde(trimmed);
                    self.spawn_upload(key, path);
                }
            }
        }
        self.bump_revision();
    }

    pub fn set_banner(&self, key: SftpInstanceKey, is_error: bool, msg: String) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.status_banner = Some((is_error, msg));
        }
        self.bump_revision();
    }

    pub fn clear_banner(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.status_banner = None;
        }
        self.bump_revision();
    }

    pub fn toggle_follow_active_ssh(&self, key: SftpInstanceKey) -> SftpConfig {
        let next_follow = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.follow_active_ssh = !pane.snap.follow_active_ssh;
            pane.snap.follow_active_ssh
        };
        let mut cfg = self.config.write();
        cfg.follow_active_ssh = next_follow;
        let out = cfg.clone();
        drop(cfg);
        self.bump_revision();
        out
    }

    pub fn toggle_show_hidden(&self, key: SftpInstanceKey) -> SftpConfig {
        let next_hidden = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.show_hidden = !pane.snap.show_hidden;
            pane.snap.show_hidden
        };
        let mut cfg = self.config.write();
        cfg.show_hidden = next_hidden;
        let out = cfg.clone();
        drop(cfg);
        self.bump_revision();
        out
    }

    pub fn set_sort(&self, key: SftpInstanceKey, column: SortColumn) -> SftpConfig {
        let (col, asc) = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            if pane.snap.sort_column == column {
                pane.snap.sort_ascending = !pane.snap.sort_ascending;
            } else {
                pane.snap.sort_column = column;
                pane.snap.sort_ascending = true;
            }
            (pane.snap.sort_column, pane.snap.sort_ascending)
        };
        let mut cfg = self.config.write();
        cfg.sort_column = col;
        cfg.sort_ascending = asc;
        let out = cfg.clone();
        drop(cfg);
        self.bump_revision();
        out
    }

    pub fn select_remote(&self, key: SftpInstanceKey, path: String) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.selected_remote = Some(path);
            pane.snap.pending_delete = None;
        }
        self.bump_revision();
    }

    pub fn select_local(&self, key: SftpInstanceKey, path: PathBuf) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.selected_local = Some(path);
        }
        self.bump_revision();
    }

    pub fn request_delete(&self, key: SftpInstanceKey, entry: SftpDirEntry) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.pending_delete = Some(entry);
        }
        self.bump_revision();
    }

    pub fn cancel_delete(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.pending_delete = None;
        }
        self.bump_revision();
    }

    pub fn navigate_local(self: &Arc<Self>, key: SftpInstanceKey, path: PathBuf) {
        {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.local_dir = path;
            pane.snap.selected_local = None;
            pane.snap.local_error = None;
        }
        self.spawn_refresh_local(key);
    }

    /// Asynchronously reads the local directory on Tokio (never blocks GPUI UI thread).
    pub fn spawn_refresh_local(self: &Arc<Self>, key: SftpInstanceKey) {
        let dir = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.local_loading = true;
            pane.snap.local_error = None;
            pane.snap.local_dir.clone()
        };
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let result = read_local_dir_async(&dir).await;
            let mut guard = shared.instances.write();
            if let Some(pane) = guard.get_mut(&key)
                && pane.snap.local_dir == dir
            {
                pane.snap.local_loading = false;
                match result {
                    Ok(entries) => {
                        pane.snap.local_entries = entries;
                        pane.snap.local_error = None;
                    }
                    Err(err) => {
                        pane.snap.local_error = Some(err.to_string());
                    }
                }
            }
            drop(guard);
            shared.bump_revision();
        });
    }

    /// Attaches an SFTP instance directly to a live SSH session (zero re-authentication!)
    /// and watches `live.subscribe_epoch()` to reopen the SFTP channel across reconnects.
    pub fn spawn_attach_bound(self: &Arc<Self>, key: SftpInstanceKey, session_id: SessionId) {
        let Some(live) = self.session_registry.get(session_id) else {
            self.set_banner(
                key,
                true,
                "Selected SSH session is no longer connected".to_string(),
            );
            return;
        };
        let label = live.profile().display_address();
        {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.abort_watcher();
            pane.client = None;
            pane.auto_attach_suppressed_for = None;
            pane.snap.bound_session_id = Some(session_id);
            pane.snap.connection = SftpConnectionState::Connecting {
                label: label.clone(),
            };
            pane.snap.remote_loading = true;
            pane.snap.remote_error = None;
            pane.snap.status_banner = None;
        }
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            match SftpClient::from_live_session(live.clone()).await {
                Ok(client) => {
                    let epoch = client.session_epoch();
                    let binding = client.binding();
                    let home = client
                        .realpath(".")
                        .await
                        .unwrap_or_else(|_| "/".to_string());
                    let home_norm = normalize_remote_path(&home);
                    let initial_ls = client.ls(&home_norm).await;
                    let client_arc = Arc::new(tokio::sync::Mutex::new(client));

                    // Watch seamless reconnect epochs and automatically reopen SFTP channel!
                    let watcher = spawn_epoch_reopen_watcher(
                        Arc::clone(&shared),
                        key,
                        &live,
                        Arc::clone(&client_arc),
                        label.clone(),
                    );

                    {
                        let mut guard = shared.instances.write();
                        if let Some(pane) = guard.get_mut(&key) {
                            pane.abort_watcher();
                            pane.client = Some(client_arc);
                            pane.epoch_watcher = Some(watcher);
                            pane.snap.bound_session_id = Some(session_id);
                            pane.snap.connection = SftpConnectionState::Connected {
                                label,
                                binding,
                                epoch,
                            };
                            pane.snap.remote_home = home_norm.clone();
                            pane.snap.remote_dir = home_norm;
                            pane.snap.remote_loading = false;
                            pane.snap.selected_remote = None;
                            pane.snap.status_banner =
                                Some((false, pawsh_core::t("sftp.notice.attached").into_owned()));
                            match initial_ls {
                                Ok(entries) => {
                                    pane.snap.remote_entries = entries;
                                    pane.snap.remote_error = None;
                                }
                                Err(err) => {
                                    pane.snap.remote_error = Some(err.to_string());
                                }
                            }
                        }
                    }
                    shared.bump_revision();
                }
                Err(err) => {
                    if let Some(pane) = shared.instances.write().get_mut(&key) {
                        pane.auto_attach_suppressed_for = Some(session_id);
                        pane.snap.remote_loading = false;
                        pane.snap.connection = SftpConnectionState::Error(err.to_string());
                        pane.snap.remote_error = Some(err.to_string());
                    }
                    shared.bump_revision();
                }
            }
        });
    }

    pub fn connect_quick_target(self: &Arc<Self>, key: SftpInstanceKey, raw: &str) {
        match parse_quick_connect_target(raw) {
            Ok(profile) => self.spawn_connect_standalone(key, profile),
            Err(err) => self.set_banner(key, true, err),
        }
    }

    /// Establishes an independent standalone SFTP connection (`SftpClient::connect_standalone`).
    pub fn spawn_connect_standalone(self: &Arc<Self>, key: SftpInstanceKey, profile: SshProfile) {
        let label = profile.display_address();
        {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.abort_watcher();
            pane.client = None;
            pane.snap.bound_session_id = None;
            pane.snap.connection = SftpConnectionState::Connecting {
                label: label.clone(),
            };
            pane.snap.remote_loading = true;
            pane.snap.remote_error = None;
            pane.snap.status_banner = None;
        }
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let opts = SshConnectOptions::default();
            match SftpClient::connect_standalone(profile, opts).await {
                Ok(client) => {
                    let epoch = client.session_epoch();
                    let binding = client.binding();
                    let home = client
                        .realpath(".")
                        .await
                        .unwrap_or_else(|_| "/".to_string());
                    let home_norm = normalize_remote_path(&home);
                    let initial_ls = client.ls(&home_norm).await;
                    let client_arc = Arc::new(tokio::sync::Mutex::new(client));

                    {
                        let mut guard = shared.instances.write();
                        if let Some(pane) = guard.get_mut(&key) {
                            pane.abort_watcher();
                            pane.client = Some(client_arc);
                            pane.snap.connection = SftpConnectionState::Connected {
                                label,
                                binding,
                                epoch,
                            };
                            pane.snap.remote_home = home_norm.clone();
                            pane.snap.remote_dir = home_norm;
                            pane.snap.remote_loading = false;
                            pane.snap.selected_remote = None;
                            match initial_ls {
                                Ok(entries) => {
                                    pane.snap.remote_entries = entries;
                                    pane.snap.remote_error = None;
                                }
                                Err(err) => {
                                    pane.snap.remote_error = Some(err.to_string());
                                }
                            }
                        }
                    }
                    shared.bump_revision();
                }
                Err(err) => {
                    if let Some(pane) = shared.instances.write().get_mut(&key) {
                        pane.snap.remote_loading = false;
                        pane.snap.connection = SftpConnectionState::Error(err.to_string());
                        pane.snap.remote_error = Some(err.to_string());
                    }
                    shared.bump_revision();
                }
            }
        });
    }

    pub fn disconnect_instance(self: &Arc<Self>, key: SftpInstanceKey) {
        let client_to_close = {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key) {
                pane.abort_watcher();
                pane.auto_attach_suppressed_for = pane.snap.bound_session_id;
                pane.snap.connection = SftpConnectionState::Disconnected;
                pane.snap.remote_entries.clear();
                pane.snap.remote_loading = false;
                pane.snap.remote_error = None;
                pane.snap.selected_remote = None;
                pane.snap.pending_delete = None;
                pane.client.take()
            } else {
                None
            }
        };
        self.bump_revision();

        if let Some(client) = client_to_close {
            self.tokio_handle().spawn(async move {
                let _ = client.lock().await.close().await;
            });
        }
    }

    pub fn spawn_navigate_remote(self: &Arc<Self>, key: SftpInstanceKey, path: &str) {
        let norm = normalize_remote_path(path);
        let client = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            pane.snap.remote_dir.clone_from(&norm);
            pane.snap.selected_remote = None;
            pane.snap.pending_delete = None;
            pane.snap.remote_loading = true;
            pane.snap.remote_error = None;
            pane.client.clone()
        };
        self.bump_revision();

        let Some(client) = client else {
            return;
        };
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = {
                let guard = client.lock().await;
                guard.ls(&norm).await
            };
            let mut map = shared.instances.write();
            if let Some(pane) = map.get_mut(&key)
                && pane.snap.remote_dir == norm
            {
                pane.snap.remote_loading = false;
                match res {
                    Ok(entries) => {
                        pane.snap.remote_entries = entries;
                        pane.snap.remote_error = None;
                    }
                    Err(err) => {
                        pane.snap.remote_error = Some(err.to_string());
                    }
                }
            }
            drop(map);
            shared.bump_revision();
        });
    }

    pub fn spawn_refresh_remote(self: &Arc<Self>, key: SftpInstanceKey) {
        let dir = self
            .instances
            .read()
            .get(&key)
            .map_or_else(|| "/".to_string(), |p| p.snap.remote_dir.clone());
        self.spawn_navigate_remote(key, &dir);
    }

    pub fn spawn_mkdir(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        remote_path: String,
        display_name: String,
    ) {
        let Some(client) = self
            .instances
            .read()
            .get(&key)
            .and_then(|p| p.client.clone())
        else {
            return;
        };
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = client.lock().await.mkdir(&remote_path, Some(0o755)).await;
            match res {
                Ok(()) => {
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::t_args("sftp.notice.mkdir", &[("name", &display_name)]),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Err(err) => shared.set_banner(key, true, err.to_string()),
            }
        });
    }

    pub fn spawn_rename(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        old_path: String,
        new_path: String,
        new_name: String,
    ) {
        let Some(client) = self
            .instances
            .read()
            .get(&key)
            .and_then(|p| p.client.clone())
        else {
            return;
        };
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = client.lock().await.rename(&old_path, &new_path).await;
            match res {
                Ok(()) => {
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::t_args("sftp.notice.renamed", &[("name", &new_name)]),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Err(err) => shared.set_banner(key, true, err.to_string()),
            }
        });
    }

    pub fn spawn_chmod(self: &Arc<Self>, key: SftpInstanceKey, path: String, mode: u32) {
        let Some(client) = self
            .instances
            .read()
            .get(&key)
            .and_then(|p| p.client.clone())
        else {
            return;
        };
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = client.lock().await.set_permissions(&path, mode).await;
            match res {
                Ok(()) => {
                    let octal = format_permissions_octal(mode);
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::t_args("sftp.notice.chmod", &[("mode", &octal)]),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Err(err) => shared.set_banner(key, true, err.to_string()),
            }
        });
    }

    pub fn spawn_delete(self: &Arc<Self>, key: SftpInstanceKey, entry: SftpDirEntry) {
        let Some(client) = self
            .instances
            .read()
            .get(&key)
            .and_then(|p| p.client.clone())
        else {
            return;
        };
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.pending_delete = None;
        }
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = {
                let guard = client.lock().await;
                if entry.metadata.is_dir() {
                    guard.remove_dir_all(&entry.path).await
                } else {
                    guard.remove_file(&entry.path).await
                }
            };
            match res {
                Ok(()) => {
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::t_args("sftp.notice.deleted", &[("name", &entry.name)]),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Err(err) => shared.set_banner(key, true, err.to_string()),
            }
        });
    }

    /// Uploads a local file or directory recursively into the instance's active remote directory.
    pub fn spawn_upload(self: &Arc<Self>, key: SftpInstanceKey, local_path: PathBuf) {
        let (client, remote_dir) = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return;
            };
            (pane.client.clone(), pane.snap.remote_dir.clone())
        };
        let Some(client) = client else {
            self.set_banner(key, true, "Not connected to an SFTP server".to_string());
            return;
        };

        let name = local_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "upload".to_string());
        let remote_dest = join_remote_path(&remote_dir, &name);
        let initial_size = std::fs::metadata(&local_path).map_or(0, |m| m.len());

        let (tid, cancel_token) = self.transfers.enqueue(
            TransferDirection::Upload,
            name.clone(),
            local_path.clone(),
            remote_dest.clone(),
            initial_size,
        );
        self.queue_expanded.store(true, Ordering::Release);
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            shared.transfers.mark_running(tid);
            shared.bump_revision();

            let res = upload_path_recursive(
                &client,
                &local_path,
                &remote_dest,
                &cancel_token,
                &shared,
                tid,
            )
            .await;

            match res {
                Ok(total) => {
                    shared.transfers.mark_completed(tid, total);
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::t_args("sftp.notice.uploaded", &[("name", &name)]),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Err(SftpError::Cancelled) => {
                    shared.transfers.mark_cancelled(tid);
                }
                Err(err) => {
                    shared.transfers.mark_failed(tid, err.to_string());
                    shared.set_banner(key, true, err.to_string());
                }
            }
            shared.bump_revision();
        });
    }

    /// Downloads a remote file or directory recursively into the instance's active local directory.
    pub fn spawn_download(self: &Arc<Self>, key: SftpInstanceKey, entry: SftpDirEntry) {
        if let Err(err) = validate_sftp_entry_name(&entry.name) {
            self.set_banner(key, true, err.to_string());
            return;
        }
        let (client, local_dir) = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return;
            };
            (pane.client.clone(), pane.snap.local_dir.clone())
        };
        let Some(client) = client else {
            self.set_banner(key, true, "Not connected to an SFTP server".to_string());
            return;
        };

        let local_dest = local_dir.join(&entry.name);
        let (tid, cancel_token) = self.transfers.enqueue(
            TransferDirection::Download,
            entry.name.clone(),
            local_dest.clone(),
            entry.path.clone(),
            entry.metadata.size,
        );
        self.queue_expanded.store(true, Ordering::Release);
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            shared.transfers.mark_running(tid);
            shared.bump_revision();

            let res =
                download_entry_recursive(&client, &entry, &local_dest, &cancel_token, &shared, tid)
                    .await;

            match res {
                Ok(total) => {
                    shared.transfers.mark_completed(tid, total);
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::t_args("sftp.notice.downloaded", &[("name", &entry.name)]),
                    );
                    shared.spawn_refresh_local(key);
                }
                Err(SftpError::Cancelled) => {
                    shared.transfers.mark_cancelled(tid);
                }
                Err(err) => {
                    shared.transfers.mark_failed(tid, err.to_string());
                    shared.set_banner(key, true, err.to_string());
                }
            }
            shared.bump_revision();
        });
    }
}

/// Text edit operation for an active inline input field.
#[derive(Clone, Debug)]
pub enum InputEditOp {
    Insert(String),
    Backspace,
    Clear,
}

fn spawn_epoch_reopen_watcher(
    shared: Arc<SftpSharedState>,
    key: SftpInstanceKey,
    live: &LiveSshSession,
    client: Arc<tokio::sync::Mutex<SftpClient>>,
    label: String,
) -> JoinHandle<()> {
    let mut epoch_rx = live.subscribe_epoch();
    let mut last_epoch = *epoch_rx.borrow();

    tokio::spawn(async move {
        while epoch_rx.changed().await.is_ok() {
            let new_epoch = *epoch_rx.borrow();
            if new_epoch <= last_epoch {
                continue;
            }
            last_epoch = new_epoch;
            if let Some(pane) = shared.instances.write().get_mut(&key) {
                pane.snap.connection = SftpConnectionState::Reconnecting {
                    label: label.clone(),
                };
            }
            shared.bump_revision();

            let reopen_res = client.lock().await.reopen_channel().await;
            match reopen_res {
                Ok(()) => {
                    let binding = client.lock().await.binding();
                    if let Some(pane) = shared.instances.write().get_mut(&key) {
                        pane.snap.connection = SftpConnectionState::Connected {
                            label: label.clone(),
                            binding,
                            epoch: new_epoch,
                        };
                        pane.snap.status_banner =
                            Some((false, pawsh_core::t("sftp.notice.reopened").into_owned()));
                    }
                    shared.bump_revision();
                    shared.spawn_refresh_remote(key);
                }
                Err(err) => {
                    if let Some(pane) = shared.instances.write().get_mut(&key) {
                        pane.snap.connection = SftpConnectionState::Error(err.to_string());
                    }
                    shared.bump_revision();
                }
            }
        }
    })
}

async fn read_local_dir_async(dir: &Path) -> std::io::Result<Vec<LocalEntry>> {
    let mut rd = tokio::fs::read_dir(dir).await?;
    let mut entries = Vec::new();
    while let Some(de) = rd.next_entry().await? {
        let name = de.file_name().to_string_lossy().into_owned();
        let path = de.path();
        let meta = tokio::fs::metadata(&path).await.ok();
        let is_dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
        let size = meta
            .as_ref()
            .map_or(0, |m| if is_dir { 0 } else { m.len() });
        let modified_secs = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(system_time_to_unix_secs);
        entries.push(LocalEntry {
            name,
            path,
            is_dir,
            size,
            modified_secs,
        });
    }
    Ok(entries)
}

async fn upload_path_recursive(
    client: &Arc<tokio::sync::Mutex<SftpClient>>,
    local_root: &Path,
    remote_root: &str,
    cancel: &TransferCancelToken,
    shared: &Arc<SftpSharedState>,
    tid: TransferId,
) -> Result<u64, SftpError> {
    const MAX_UPLOAD_DEPTH: usize = 64;

    let root_sym_meta = tokio::fs::symlink_metadata(local_root).await?;
    let meta = if root_sym_meta.file_type().is_symlink() {
        tokio::fs::metadata(local_root).await?
    } else {
        root_sym_meta
    };
    if !meta.is_dir() {
        let guard = client.lock().await;
        return guard
            .upload_file(local_root, remote_root, cancel, |p| {
                shared.transfers.update_progress(tid, &p);
                shared.bump_revision();
            })
            .await;
    }

    // Iterative directory walk with symlink-loop and depth protection.
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    if let Ok(canon) = std::fs::canonicalize(local_root) {
        visited_dirs.insert(canon);
    }
    let mut dirs_to_visit: Vec<(PathBuf, String, usize)> =
        vec![(local_root.to_path_buf(), remote_root.to_string(), 0)];
    let mut files_to_upload: Vec<(PathBuf, String, u64)> = Vec::new();
    let mut remote_dirs: Vec<String> = Vec::new();
    let mut grand_total = 0u64;

    while let Some((ldir, rdir, depth)) = dirs_to_visit.pop() {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        remote_dirs.push(rdir.clone());
        if depth >= MAX_UPLOAD_DEPTH {
            tracing::warn!(
                path = %ldir.display(),
                depth,
                "skipping deeply nested local directory during SFTP recursive upload"
            );
            continue;
        }
        let mut rd = tokio::fs::read_dir(&ldir).await?;
        while let Some(de) = rd.next_entry().await? {
            let child_local = de.path();
            let name = de.file_name().to_string_lossy().into_owned();
            let cmeta = tokio::fs::symlink_metadata(&child_local).await?;
            // Skip nested symlinks so cyclic directory links can never cause infinite walks.
            if cmeta.file_type().is_symlink() {
                continue;
            }
            let child_remote = join_remote_path(&rdir, &name);
            if cmeta.is_dir() {
                if let Ok(canon) = std::fs::canonicalize(&child_local)
                    && !visited_dirs.insert(canon)
                {
                    continue;
                }
                dirs_to_visit.push((child_local, child_remote, depth + 1));
            } else if cmeta.is_file() {
                grand_total = grand_total.saturating_add(cmeta.len());
                files_to_upload.push((child_local, child_remote, cmeta.len()));
            }
        }
    }

    let guard = client.lock().await;
    for rdir in &remote_dirs {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        if let Err(err) = guard.mkdir(rdir, Some(0o755)).await
            && !guard.stat(rdir).await.is_ok_and(|m| m.is_dir())
        {
            return Err(err);
        }
    }

    let total_files = files_to_upload.len().max(1);
    let mut cumulative = 0u64;
    for (idx, (lpath, rpath, _size)) in files_to_upload.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let base = cumulative;
        let written = guard
            .upload_file(lpath, rpath, cancel, |p| {
                shared.transfers.update_progress(
                    tid,
                    &TransferProgress {
                        bytes_transferred: base + p.bytes_transferred,
                        total_bytes: grand_total.max(base + p.bytes_transferred),
                        current_item: p.current_item,
                        items_completed: idx,
                        items_total: total_files,
                    },
                );
                shared.bump_revision();
            })
            .await?;
        cumulative += written;
    }
    Ok(cumulative)
}

async fn download_entry_recursive(
    client: &Arc<tokio::sync::Mutex<SftpClient>>,
    entry: &SftpDirEntry,
    local_dest: &Path,
    cancel: &TransferCancelToken,
    shared: &Arc<SftpSharedState>,
    tid: TransferId,
) -> Result<u64, SftpError> {
    if !entry.metadata.is_dir() {
        let guard = client.lock().await;
        return guard
            .download_file(&entry.path, local_dest, cancel, |p| {
                shared.transfers.update_progress(tid, &p);
                shared.bump_revision();
            })
            .await;
    }

    let guard = client.lock().await;
    let mut dirs_stack: Vec<(String, PathBuf)> =
        vec![(entry.path.clone(), local_dest.to_path_buf())];
    let mut files_to_dl: Vec<(String, PathBuf, u64)> = Vec::new();
    let mut grand_total = 0u64;

    while let Some((rdir, ldir)) = dirs_stack.pop() {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        tokio::fs::create_dir_all(&ldir).await?;
        for child in guard.ls(&rdir).await? {
            validate_sftp_entry_name(&child.name)?;
            let child_local = ldir.join(&child.name);
            if child.metadata.is_dir() {
                dirs_stack.push((child.path, child_local));
            } else {
                grand_total = grand_total.saturating_add(child.metadata.size);
                files_to_dl.push((child.path, child_local, child.metadata.size));
            }
        }
    }

    let total_files = files_to_dl.len().max(1);
    let mut cumulative = 0u64;
    for (idx, (rpath, lpath, _)) in files_to_dl.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let base = cumulative;
        let received = guard
            .download_file(rpath, lpath, cancel, |p| {
                shared.transfers.update_progress(
                    tid,
                    &TransferProgress {
                        bytes_transferred: base + p.bytes_transferred,
                        total_bytes: grand_total.max(base + p.bytes_transferred),
                        current_item: p.current_item,
                        items_completed: idx,
                        items_total: total_files,
                    },
                );
                shared.bump_revision();
            })
            .await?;
        cumulative += received;
    }
    Ok(cumulative)
}

fn expand_local_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from("~"));
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}
