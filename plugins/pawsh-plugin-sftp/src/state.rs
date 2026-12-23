//! Thread-safe state management and non-blocking async Tokio operations for `pawsh.sftp`.
//!
//! Supports independent simultaneous instances:
//! - [`SftpInstanceKey::BoundDrawer`]: right-docked drawer attached to the active/locked SSH session
//! - [`SftpInstanceKey::BoundTab`]: full dual-pane workspace tab bound to a specific SSH session
//! - [`SftpInstanceKey::Standalone`]: independent dual-pane tab or standalone OS window

use crate::bookmarks::{
    HostBookmark, add_or_update_bookmark, bookmarks_for_host, default_label_for_path,
    normalize_host_key, remove_bookmark, rename_bookmark,
};
use crate::conflict::{ConflictBroker, ConflictPromptId, ConflictResolution, next_conflict_policy};
use crate::i18n::SftpKey;
use crate::preview::{
    MAX_PREVIEW_IMAGE_BYTES, MAX_PREVIEW_TEXT_BYTES, PreviewContentKind, PreviewFileHint,
    RemotePreviewState, classify_preview_extension, is_probably_binary, launch_external_editor,
};
use crate::transfers::{
    TransferDirection, TransferId, TransferQueue, format_permissions_octal, normalize_remote_path,
    parse_octal_mode, parse_quick_connect_target, remote_parent_path, system_time_to_unix_secs,
};
use gpui_kit::{App, Keystroke};
use parking_lot::RwLock;
use pawsh_core::SessionId;
use pawsh_plugin_api::{AsyncRuntimeService, ServiceRegistry, SessionCwdUpdate};
use pawsh_ssh::{
    ConflictDecision, ConflictTargetInfo, DEFAULT_REMOTE_EDIT_MAX_BYTES, LiveSshSession,
    RemoteEditUploadOutcome, RemoteFileEditSession, RemoteSearchMatch, RemoteSearchOptions,
    RemoteSearchPattern, RemoteSearchReport, SftpBinding, SftpClient, SftpDirEntry, SftpError,
    SftpFileKind, SshConfigLoader, SshConnectOptions, SshProfile, SshSessionRegistry,
    TransferCancelToken, TransferConflictPolicy, TransferProgress, join_remote_path,
    resolve_local_conflict, resolve_remote_conflict, search_remote, validate_sftp_entry_name,
};
use pawsh_ui::{TextEditOutcome, TextEditState};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::task::JoinHandle;

/// Polling cadence for automatic bound SFTP directory & CWD synchronization when open.
const DEFAULT_BOUND_SYNC_INTERVAL: Duration = Duration::from_millis(1500);

/// Relaxed polling cadence for large directories (`> 500` entries) to avoid saturating SFTP.
const LARGE_DIR_BOUND_SYNC_INTERVAL: Duration = Duration::from_millis(3500);

/// Relaxed polling cadence for very large directories (`> 2000` entries).
const HUGE_DIR_BOUND_SYNC_INTERVAL: Duration = Duration::from_millis(6000);

/// Upper bound on a single background directory listing sync RPC.
const BOUND_SYNC_LS_TIMEOUT: Duration = Duration::from_secs(5);

/// Upper bound on a single read-only remote shell CWD exec probe.
const BOUND_CWD_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Stop retrying remote exec CWD probes for the current SSH connection epoch after this many
/// consecutive unsupported/failed probes (reset automatically on reconnect).
const MAX_CONSECUTIVE_CWD_PROBE_FAILURES: u32 = 3;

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

/// Pattern matching mode for recursive remote SFTP search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchPatternMode {
    #[default]
    Substring,
    Glob,
    Regex,
}

impl SearchPatternMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Substring => Self::Glob,
            Self::Glob => Self::Regex,
            Self::Regex => Self::Substring,
        }
    }

    pub const fn message_key(self) -> SftpKey {
        match self {
            Self::Substring => SftpKey::RsearchModeSubstring,
            Self::Glob => SftpKey::RsearchModeGlob,
            Self::Regex => SftpKey::RsearchModeRegex,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }

    pub fn build_pattern(self, query: &str, case_sensitive: bool) -> RemoteSearchPattern {
        match self {
            Self::Substring => RemoteSearchPattern::Substring {
                query: query.to_string(),
                case_sensitive,
            },
            Self::Glob => RemoteSearchPattern::Glob {
                pattern: query.to_string(),
                case_sensitive,
            },
            Self::Regex => RemoteSearchPattern::Regex {
                pattern: query.to_string(),
                case_sensitive,
            },
        }
    }
}

/// Persistent user configuration for `pawsh.sftp`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SftpConfig {
    pub show_hidden: bool,
    pub follow_active_ssh: bool,
    pub follow_terminal_cwd: bool,
    pub drawer_width_px: u32,
    pub default_local_dir: Option<PathBuf>,
    pub sort_column: SortColumn,
    pub sort_ascending: bool,
    pub conflict_policy: TransferConflictPolicy,
    pub external_editor: Option<String>,
    pub auto_upload_edited_files: bool,
    pub remote_edit_poll_interval_ms: u64,
    pub bookmarks: HashMap<String, Vec<HostBookmark>>,
}

impl Default for SftpConfig {
    fn default() -> Self {
        Self {
            show_hidden: false,
            follow_active_ssh: true,
            follow_terminal_cwd: true,
            drawer_width_px: 380,
            default_local_dir: None,
            sort_column: SortColumn::Name,
            sort_ascending: true,
            conflict_policy: TransferConflictPolicy::Ask,
            external_editor: None,
            auto_upload_edited_files: true,
            remote_edit_poll_interval_ms: 1500,
            bookmarks: HashMap::new(),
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
        self.remote_edit_poll_interval_ms = self.remote_edit_poll_interval_ms.clamp(500, 10_000);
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
    ExternalEditor,
    RemoteSearchFilename,
    RemoteSearchContent,
    AddBookmark {
        path: String,
    },
    RenameBookmark {
        bookmark_id: String,
        current_label: String,
    },
    StageLocalFolder {
        entry: SftpDirEntry,
    },
}

impl SftpActiveInput {
    pub fn is_active(&self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Unique identifier for an active external remote file edit session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RemoteEditId(pub u64);

/// Sync lifecycle status of an active external [`RemoteFileEditSession`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteEditSyncStatus {
    Watching,
    Uploading,
    Synced {
        bytes: u64,
    },
    Conflict {
        expected_mtime: Option<u64>,
        current_mtime: Option<u64>,
    },
    Error(String),
}

/// Immutable UI snapshot of an active external remote file edit session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveRemoteEditSnapshot {
    pub id: RemoteEditId,
    pub remote_path: String,
    pub file_name: String,
    pub local_path: PathBuf,
    pub status: RemoteEditSyncStatus,
}

/// Snapshot of the collapsible Remote Search panel state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteSearchState {
    pub open: bool,
    pub filename_query: String,
    pub content_query: String,
    pub mode: SearchPatternMode,
    pub case_sensitive: bool,
    pub include_hidden: bool,
    pub searching: bool,
    pub report: Option<RemoteSearchReport>,
    pub error: Option<String>,
}

/// Typed drag payload carried during GPUI drag-out downloads from the Remote SFTP file list.
#[derive(Clone, Debug)]
pub struct RemoteDragPayload {
    pub source_key: SftpInstanceKey,
    pub entries: Vec<SftpDirEntry>,
}

impl RemoteDragPayload {
    pub fn primary_name(&self) -> &str {
        self.entries
            .first()
            .map_or("remote", |entry| entry.name.as_str())
    }

    pub fn total_bytes(&self) -> u64 {
        self.entries.iter().map(|e| e.metadata.size).sum()
    }
}

/// Tracks active drag-out download gesture state and the last staged local download folder.
#[derive(Clone, Debug, Default)]
pub struct DragOutState {
    pub active_drag: Option<RemoteDragPayload>,
    pub last_staged_dir: Option<PathBuf>,
}

/// Immutable snapshot of an SFTP instance rendered by GPUI with zero lock holding.
#[derive(Clone, Debug)]
pub struct SftpInstanceSnapshot {
    pub key: SftpInstanceKey,
    pub connection: SftpConnectionState,
    pub bound_session_id: Option<SessionId>,
    pub follow_active_ssh: bool,
    pub follow_terminal_cwd: bool,
    pub conflict_policy: TransferConflictPolicy,
    pub external_editor: Option<String>,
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
    pub remote_search: RemoteSearchState,
    pub bookmarks: Vec<HostBookmark>,
    pub active_edits: Vec<ActiveRemoteEditSnapshot>,
    pub preview: Option<RemotePreviewState>,
    pub drag_out: DragOutState,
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

    pub fn current_dir_bookmark(&self) -> Option<&HostBookmark> {
        let norm = normalize_remote_path(&self.remote_dir);
        self.bookmarks.iter().find(|bm| bm.path == norm)
    }
}

struct ActiveRemoteEditRuntime {
    snapshot: ActiveRemoteEditSnapshot,
    session: Arc<tokio::sync::Mutex<RemoteFileEditSession>>,
    cancel: TransferCancelToken,
    watcher: Option<JoinHandle<()>>,
}

impl ActiveRemoteEditRuntime {
    fn stop_watcher(&mut self) {
        self.cancel.cancel();
        if let Some(h) = self.watcher.take() {
            h.abort();
        }
    }
}

struct SftpSessionPane {
    snap: SftpInstanceSnapshot,
    client: Option<Arc<tokio::sync::Mutex<SftpClient>>>,
    epoch_watcher: Option<JoinHandle<()>>,
    bound_sync_watcher: Option<JoinHandle<()>>,
    sync_wake: Arc<tokio::sync::Notify>,
    exec_cwd_reset: Arc<AtomicU64>,
    connect_seq: u64,
    nav_seq: u64,
    search_cancel: Option<TransferCancelToken>,
    remote_edits: Vec<ActiveRemoteEditRuntime>,
    local_loaded_once: bool,
    /// Suppresses automatic re-attachment for this SSH session after an explicit Disconnect
    /// or an attach failure, until the user manually reconnects or switches to another session.
    auto_attach_suppressed_for: Option<SessionId>,
    /// Guards against redundant directory fetches when the same terminal CWD fires repeatedly.
    last_followed_cwd: Option<(SessionId, String)>,
}

impl SftpSessionPane {
    fn new(key: SftpInstanceKey, cfg: &SftpConfig) -> Self {
        Self {
            snap: SftpInstanceSnapshot {
                key,
                connection: SftpConnectionState::Disconnected,
                bound_session_id: key.bound_session(),
                follow_active_ssh: cfg.follow_active_ssh,
                follow_terminal_cwd: cfg.follow_terminal_cwd,
                conflict_policy: cfg.conflict_policy,
                external_editor: cfg.external_editor.clone(),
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
                remote_search: RemoteSearchState::default(),
                bookmarks: Vec::new(),
                active_edits: Vec::new(),
                preview: None,
                drag_out: DragOutState::default(),
            },
            client: None,
            epoch_watcher: None,
            bound_sync_watcher: None,
            sync_wake: Arc::new(tokio::sync::Notify::new()),
            exec_cwd_reset: Arc::new(AtomicU64::new(0)),
            connect_seq: 0,
            nav_seq: 0,
            search_cancel: None,
            remote_edits: Vec::new(),
            local_loaded_once: false,
            auto_attach_suppressed_for: None,
            last_followed_cwd: None,
        }
    }

    fn abort_watcher(&mut self) {
        if let Some(h) = self.epoch_watcher.take() {
            h.abort();
        }
        if let Some(h) = self.bound_sync_watcher.take() {
            h.abort();
        }
    }

    fn cancel_search(&mut self) {
        if let Some(tok) = self.search_cancel.take() {
            tok.cancel();
        }
        self.snap.remote_search.searching = false;
    }

    fn cleanup_all_remote_edits(&mut self) -> Vec<Arc<tokio::sync::Mutex<RemoteFileEditSession>>> {
        let mut sessions = Vec::with_capacity(self.remote_edits.len());
        for mut edit in self.remote_edits.drain(..) {
            edit.stop_watcher();
            sessions.push(edit.session);
        }
        self.snap.active_edits.clear();
        sessions
    }

    fn cleanup_preview(&mut self) {
        if let Some(prev) = self.snap.preview.take() {
            prev.cleanup_temp_files();
        }
    }

    fn sync_active_edit_snapshots(&mut self) {
        self.snap.active_edits = self
            .remote_edits
            .iter()
            .map(|e| e.snapshot.clone())
            .collect();
    }

    fn sync_bookmarks(&mut self, cfg: &SftpConfig) {
        if let Some(label) = self.snap.connection.label() {
            self.snap.bookmarks = bookmarks_for_host(&cfg.bookmarks, label).to_vec();
        } else {
            self.snap.bookmarks.clear();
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
            SftpActiveInput::RemoteSearchFilename => {
                self.snap.remote_search.filename_query = self.snap.input_buffer.clone();
            }
            SftpActiveInput::RemoteSearchContent => {
                self.snap.remote_search.content_query = self.snap.input_buffer.clone();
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
    ToggleFollowTerminalCwd(SftpInstanceKey),
    ToggleShowHidden(SftpInstanceKey),
    CycleConflictPolicy(SftpInstanceKey),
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
    DownloadEntryToDir {
        key: SftpInstanceKey,
        entry: SftpDirEntry,
        target_dir: PathBuf,
    },
    DropRemoteToLocalDir {
        source_key: SftpInstanceKey,
        entries: Vec<SftpDirEntry>,
        target_dir: PathBuf,
    },
    StartDragOut(RemoteDragPayload),
    CancelDragOut(SftpInstanceKey),
    RequestDelete {
        key: SftpInstanceKey,
        entry: SftpDirEntry,
    },
    CancelDelete(SftpInstanceKey),
    ConfirmDelete(SftpInstanceKey),
    CancelTransfer(TransferId),
    ResumeTransfer(TransferId),
    ClearFinishedTransfers,
    ToggleConflictApplyToAll(ConflictPromptId),
    ResolveConflict {
        conflict_id: ConflictPromptId,
        policy: TransferConflictPolicy,
    },
    CancelConflict(ConflictPromptId),
    // Remote Edit & Built-in Preview/Quick-Edit
    EditRemoteExternal {
        key: SftpInstanceKey,
        entry: SftpDirEntry,
    },
    SyncRemoteEdit {
        key: SftpInstanceKey,
        edit_id: RemoteEditId,
        force_overwrite: bool,
    },
    CloseRemoteEdit {
        key: SftpInstanceKey,
        edit_id: RemoteEditId,
    },
    PreviewRemoteFile {
        key: SftpInstanceKey,
        entry: SftpDirEntry,
    },
    TogglePreviewEditMode(SftpInstanceKey),
    RevertPreview(SftpInstanceKey),
    SavePreviewToRemote(SftpInstanceKey),
    ClosePreview(SftpInstanceKey),
    // Remote Search
    ToggleRemoteSearch(SftpInstanceKey),
    CycleRemoteSearchMode(SftpInstanceKey),
    ToggleRemoteSearchCase(SftpInstanceKey),
    ToggleRemoteSearchHidden(SftpInstanceKey),
    RunRemoteSearch(SftpInstanceKey),
    CancelRemoteSearch(SftpInstanceKey),
    JumpToSearchMatch {
        key: SftpInstanceKey,
        matched: RemoteSearchMatch,
    },
    // Per-Host Bookmarks
    TogglePinCurrentDir(SftpInstanceKey),
    AddBookmark {
        key: SftpInstanceKey,
        label: String,
        path: String,
    },
    RemoveBookmark {
        key: SftpInstanceKey,
        bookmark_id: String,
    },
    RenameBookmark {
        key: SftpInstanceKey,
        bookmark_id: String,
        new_label: String,
    },
    JumpToBookmark {
        key: SftpInstanceKey,
        path: String,
    },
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
    has_focused_input: AtomicBool,
    has_open_preview: AtomicBool,
    revision: AtomicU64,
    notify: Arc<tokio::sync::Notify>,
    next_edit_id: AtomicU64,
    config: RwLock<SftpConfig>,
    instances: RwLock<HashMap<SftpInstanceKey, SftpSessionPane>>,
    focused_instance: RwLock<Option<SftpInstanceKey>>,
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
        Self {
            active: AtomicBool::new(false),
            drawer_open: AtomicBool::new(false),
            queue_expanded: AtomicBool::new(false),
            has_focused_input: AtomicBool::new(false),
            has_open_preview: AtomicBool::new(false),
            revision: AtomicU64::new(1),
            notify: Arc::new(tokio::sync::Notify::new()),
            next_edit_id: AtomicU64::new(1),
            config: RwLock::new(SftpConfig::default()),
            instances: RwLock::new(HashMap::new()),
            focused_instance: RwLock::new(None),
            last_active_ssh_session: RwLock::new(None),
            session_cwds: RwLock::new(HashMap::new()),
            osc7_authoritative_sessions: RwLock::new(HashSet::new()),
            exec_cwd_active_sessions: RwLock::new(HashSet::new()),
            last_prompt_hints: RwLock::new(HashMap::new()),
            ssh_profiles_service: RwLock::new(None),
            saved_profiles: RwLock::new(Vec::new()),
            profiles_loaded: AtomicBool::new(false),
            transfers: Arc::new(TransferQueue::new()),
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

    /// Lock-free check for whether any SFTP instance has an open preview/quick-edit modal.
    #[inline]
    pub fn has_open_preview(&self) -> bool {
        self.has_open_preview.load(Ordering::Acquire)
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
        if !open && *self.focused_instance.read() == Some(SftpInstanceKey::BoundDrawer) {
            self.cancel_input(SftpInstanceKey::BoundDrawer);
            return;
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
                pane.sync_bookmarks(&cfg);
            }
        }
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
        self.conflicts.cancel_all();
        let mut sessions_to_cleanup = Vec::new();
        {
            let mut guard = self.instances.write();
            for pane in guard.values_mut() {
                pane.connect_seq = pane.connect_seq.wrapping_add(1);
                pane.nav_seq = pane.nav_seq.wrapping_add(1);
                pane.abort_watcher();
                pane.cancel_search();
                sessions_to_cleanup.extend(pane.cleanup_all_remote_edits());
                pane.cleanup_preview();
                pane.client = None;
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
        *self.ssh_profiles_service.write() = None;
        self.has_focused_input.store(false, Ordering::Release);
        self.has_open_preview.store(false, Ordering::Release);
        drop(sessions_to_cleanup);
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
        self.instances.read().get(&key).map_or_else(
            || SftpSessionPane::new(key, &self.config.read()).snap,
            |p| p.snap.clone(),
        )
    }

    /// Records the latest OSC 7 / 9;9 / 1337 terminal CWD for `session_id` and automatically
    /// navigates any connected bound SFTP pane with `follow_terminal_cwd == true`, expanding `~`
    /// against each pane's `remote_home` and guarding cleanly against redundant fetches.
    pub fn handle_session_cwd_updated(
        self: &Arc<Self>,
        session_id: SessionId,
        raw_cwd: &str,
    ) -> bool {
        let Some(parsed) = resolve_remote_cwd_path(raw_cwd, None) else {
            return false;
        };

        self.osc7_authoritative_sessions.write().insert(session_id);
        self.session_cwds.write().insert(session_id, parsed.clone());
        self.apply_followed_cwd_for_session(session_id, &parsed)
    }

    /// Observes a prompt-derived CWD hint (e.g. from `WorkspaceRenderView::active_cursor`) for
    /// non-local SSH sessions when authoritative OSC 7 CWD has not been emitted.
    ///
    /// Edge-triggered on prompt hint changes to stay lock-free/allocation-free across steady
    /// frames. When live SSH exec CWD probing is active for `session_id`, wakes the canonical
    /// probe instead of overwriting with a potentially symlinked prompt path.
    pub fn observe_prompt_cwd_hint(self: &Arc<Self>, session_id: SessionId, raw_hint: &str) {
        if self
            .osc7_authoritative_sessions
            .read()
            .contains(&session_id)
        {
            return;
        }
        if self.session_registry.get(session_id).is_none() {
            return;
        }
        let Some(parsed) = resolve_remote_cwd_path(raw_hint, None) else {
            return;
        };
        if self
            .last_prompt_hints
            .read()
            .get(&session_id)
            .map(String::as_str)
            == Some(parsed.as_str())
        {
            return;
        }
        self.last_prompt_hints
            .write()
            .insert(session_id, parsed.clone());

        if self.exec_cwd_active_sessions.read().contains(&session_id) {
            self.wake_bound_sync_for_session(session_id);
            return;
        }

        self.session_cwds.write().insert(session_id, parsed.clone());
        let _ = self.apply_followed_cwd_for_session(session_id, &parsed);
    }

    fn apply_followed_cwd_for_session(
        self: &Arc<Self>,
        session_id: SessionId,
        cwd_or_tilde: &str,
    ) -> bool {
        let targets: Vec<(SftpInstanceKey, String)> = {
            let mut guard = self.instances.write();
            let mut navs = Vec::new();
            for (&key, pane) in guard.iter_mut() {
                if !pane.snap.follow_terminal_cwd
                    || pane.snap.bound_session_id != Some(session_id)
                    || !pane.snap.connection.is_connected()
                {
                    continue;
                }
                let Some(resolved) =
                    resolve_remote_cwd_path(cwd_or_tilde, Some(&pane.snap.remote_home))
                else {
                    continue;
                };
                if pane.snap.remote_dir == resolved {
                    // Terminal CWD now matches the displayed directory: record it as the latest
                    // followed CWD so leaving it later (e.g. `cd ..`) triggers navigation cleanly.
                    pane.last_followed_cwd = Some((session_id, resolved));
                    continue;
                }
                if pane.last_followed_cwd.as_ref() == Some(&(session_id, resolved.clone())) {
                    continue;
                }
                pane.last_followed_cwd = Some((session_id, resolved.clone()));
                navs.push((key, resolved));
            }
            navs
        };

        if targets.is_empty() {
            return false;
        }
        for (key, target_dir) in targets {
            self.spawn_follow_cwd_remote(key, session_id, &target_dir);
        }
        true
    }

    /// Wakes the background bound sync watcher for `key` to check CWD & remote file changes now.
    pub fn wake_bound_sync(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.read().get(&key) {
            pane.sync_wake.notify_one();
        }
    }

    /// Wakes all connected bound SFTP instances currently attached to `session_id`.
    pub fn wake_bound_sync_for_session(&self, session_id: SessionId) {
        let guard = self.instances.read();
        for pane in guard.values() {
            if pane.snap.bound_session_id == Some(session_id) && pane.snap.connection.is_connected()
            {
                pane.sync_wake.notify_one();
            }
        }
    }

    /// Wakes all connected bound SFTP instances (e.g. after switching back to an SFTP tab).
    pub fn wake_all_bound_syncs(&self) {
        let guard = self.instances.read();
        for (&key, pane) in &*guard {
            if !key.is_standalone() && pane.snap.connection.is_connected() {
                pane.sync_wake.notify_one();
            }
        }
    }

    /// Handles a session transitioning to `ConnectionState::Connected`, clearing transient attach
    /// failures, resetting exec CWD probe backoff, and waking bound sync watchers.
    pub fn handle_session_connected(&self, session_id: SessionId) {
        self.exec_cwd_active_sessions.write().remove(&session_id);
        {
            let mut guard = self.instances.write();
            for pane in guard.values_mut() {
                if pane.snap.bound_session_id == Some(session_id) {
                    if matches!(pane.snap.connection, SftpConnectionState::Error(_))
                        && pane.auto_attach_suppressed_for == Some(session_id)
                    {
                        pane.auto_attach_suppressed_for = None;
                    }
                    pane.exec_cwd_reset.fetch_add(1, Ordering::AcqRel);
                    if pane.snap.connection.is_connected() {
                        pane.sync_wake.notify_one();
                    }
                }
            }
        }
        self.bump_revision();
    }

    /// Returns whether authoritative OSC 7 / 9;9 / 1337 CWD updates have been observed for `session_id`.
    pub fn is_osc7_authoritative(&self, session_id: SessionId) -> bool {
        self.osc7_authoritative_sessions
            .read()
            .contains(&session_id)
    }

    /// Returns the last observed terminal CWD for `session_id`, if any.
    pub fn tracked_session_cwd(&self, session_id: SessionId) -> Option<String> {
        self.session_cwds.read().get(&session_id).cloned()
    }

    /// Test helper: injects a connected bound state without opening a real SSH socket so unit
    /// tests can deterministically verify follow-CWD, bookmarks, and modal state machines.
    #[cfg(test)]
    pub(crate) fn set_bound_connected_for_test(
        &self,
        key: SftpInstanceKey,
        sid: SessionId,
        host_label: &str,
        remote_dir: &str,
    ) {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.connect_seq = pane.connect_seq.wrapping_add(1);
        pane.nav_seq = pane.nav_seq.wrapping_add(1);
        pane.snap.bound_session_id = Some(sid);
        pane.snap.connection = SftpConnectionState::Connected {
            label: host_label.to_string(),
            binding: SftpBinding::BoundToSession(sid),
            epoch: 1,
        };
        pane.snap.remote_home = normalize_remote_path(remote_dir);
        pane.snap.remote_dir = normalize_remote_path(remote_dir);
        pane.sync_bookmarks(&cfg);
    }

    /// Test helper: injects a connected bound state backed by a live/mock [`SftpClient`] (e.g.
    /// `SftpClient::from_stream`) so tests can deterministically verify live directory sync.
    #[cfg(test)]
    pub(crate) fn set_bound_connected_with_client_for_test(
        &self,
        key: SftpInstanceKey,
        sid: SessionId,
        host_label: &str,
        remote_dir: &str,
        client: SftpClient,
    ) {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.connect_seq = pane.connect_seq.wrapping_add(1);
        pane.nav_seq = pane.nav_seq.wrapping_add(1);
        pane.client = Some(Arc::new(tokio::sync::Mutex::new(client)));
        pane.snap.bound_session_id = Some(sid);
        pane.snap.connection = SftpConnectionState::Connected {
            label: host_label.to_string(),
            binding: SftpBinding::BoundToSession(sid),
            epoch: 1,
        };
        pane.snap.remote_home = normalize_remote_path(remote_dir);
        pane.snap.remote_dir = normalize_remote_path(remote_dir);
        pane.sync_bookmarks(&cfg);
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
        self.session_cwds.write().remove(&closed_id);
        self.osc7_authoritative_sessions.write().remove(&closed_id);
        self.exec_cwd_active_sessions.write().remove(&closed_id);
        self.last_prompt_hints.write().remove(&closed_id);

        let mut changed = false;
        let mut keys_to_cancel_conflicts = Vec::new();
        let mut edit_sessions_to_drop = Vec::new();
        {
            let mut guard = self.instances.write();
            for (&key, pane) in guard.iter_mut() {
                if pane.auto_attach_suppressed_for == Some(closed_id) {
                    pane.auto_attach_suppressed_for = None;
                }
                if pane
                    .last_followed_cwd
                    .as_ref()
                    .is_some_and(|(sid, _)| *sid == closed_id)
                {
                    pane.last_followed_cwd = None;
                }
                if pane.snap.bound_session_id == Some(closed_id)
                    && matches!(
                        pane.snap.connection,
                        SftpConnectionState::Connected {
                            binding: SftpBinding::BoundToSession(_),
                            ..
                        } | SftpConnectionState::Connecting { .. }
                            | SftpConnectionState::Reconnecting { .. }
                            | SftpConnectionState::Error(_)
                    )
                {
                    pane.connect_seq = pane.connect_seq.wrapping_add(1);
                    pane.nav_seq = pane.nav_seq.wrapping_add(1);
                    pane.abort_watcher();
                    pane.cancel_search();
                    edit_sessions_to_drop.extend(pane.cleanup_all_remote_edits());
                    pane.cleanup_preview();
                    pane.client = None;
                    if key.is_drawer() {
                        pane.snap.bound_session_id = None;
                    }
                    pane.snap.connection = SftpConnectionState::Disconnected;
                    pane.snap.remote_entries.clear();
                    pane.snap.bookmarks.clear();
                    keys_to_cancel_conflicts.push(key);
                    changed = true;
                }
            }
            if changed {
                let any_preview = guard.values().any(|p| p.snap.preview.is_some());
                self.has_open_preview.store(any_preview, Ordering::Release);
            }
        }
        for key in keys_to_cancel_conflicts {
            self.conflicts.cancel_for_instance(key);
        }
        drop(edit_sessions_to_drop);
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

    /// Returns the instance key currently displaying an open preview/quick-edit modal, if any.
    pub fn open_preview_instance(&self) -> Option<SftpInstanceKey> {
        self.instances
            .read()
            .iter()
            .find_map(|(&k, pane)| pane.snap.preview.is_some().then_some(k))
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
            self.has_focused_input.store(false, Ordering::Release);
        } else {
            *self.focused_instance.write() = Some(key);
            self.has_focused_input.store(true, Ordering::Release);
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
        self.has_focused_input.store(true, Ordering::Release);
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
            self.has_focused_input.store(false, Ordering::Release);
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

    /// Commits the focused inline input. Returns `Some(updated_config)` if plugin config changed
    /// and should be persisted via `HostAction::SavePluginConfig`.
    pub fn submit_input(self: &Arc<Self>, key: SftpInstanceKey) -> Option<SftpConfig> {
        let (mode, text, remote_dir) = {
            let mut guard = self.instances.write();
            let pane = guard.get_mut(&key)?;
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
            self.has_focused_input.store(false, Ordering::Release);
        }

        let trimmed = text.trim();
        let mut config_to_save = None;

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
            SftpActiveInput::ExternalEditor => {
                let next_editor = (!trimmed.is_empty()).then(|| trimmed.to_string());
                let updated = self.set_external_editor(next_editor);
                self.set_banner(
                    key,
                    false,
                    pawsh_core::global_i18n()
                        .msg(SftpKey::NoticeEditorUpdated)
                        .into_owned(),
                );
                config_to_save = Some(updated);
            }
            SftpActiveInput::RemoteSearchFilename => {
                if let Some(pane) = self.instances.write().get_mut(&key) {
                    pane.snap.remote_search.open = true;
                    pane.snap.remote_search.filename_query = trimmed.to_string();
                }
                self.spawn_remote_search(key);
            }
            SftpActiveInput::RemoteSearchContent => {
                if let Some(pane) = self.instances.write().get_mut(&key) {
                    pane.snap.remote_search.open = true;
                    pane.snap.remote_search.content_query = trimmed.to_string();
                }
                self.spawn_remote_search(key);
            }
            SftpActiveInput::AddBookmark { path } => {
                config_to_save = self.add_bookmark(key, trimmed, &path);
            }
            SftpActiveInput::RenameBookmark { bookmark_id, .. } => {
                if !trimmed.is_empty() {
                    config_to_save = self.rename_bookmark(key, &bookmark_id, trimmed);
                }
            }
            SftpActiveInput::StageLocalFolder { entry } => {
                if !trimmed.is_empty() {
                    let target_dir = expand_local_tilde(trimmed);
                    self.spawn_download_to_dir(key, entry, target_dir);
                }
            }
        }
        self.bump_revision();
        config_to_save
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
            if pane.snap.follow_active_ssh {
                // Re-enabling Follow Active SSH clears any prior manual disconnect suppression
                // so the next render immediately attaches to the focused SSH session.
                pane.auto_attach_suppressed_for = None;
            }
            pane.snap.follow_active_ssh
        };
        let mut cfg = self.config.write();
        cfg.follow_active_ssh = next_follow;
        let out = cfg.clone();
        drop(cfg);
        self.bump_revision();
        out
    }

    /// Toggles "Follow Terminal CWD" for `key`, persists it in `SftpConfig`, and when enabled
    /// immediately navigates to the bound session's tracked CWD (or wakes live shell CWD probing).
    pub fn toggle_follow_terminal_cwd(self: &Arc<Self>, key: SftpInstanceKey) -> SftpConfig {
        let (next_follow, immediate_nav) = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.follow_terminal_cwd = !pane.snap.follow_terminal_cwd;
            let enabled = pane.snap.follow_terminal_cwd;
            let nav = if enabled && pane.snap.connection.is_connected() {
                pane.exec_cwd_reset.fetch_add(1, Ordering::AcqRel);
                pane.sync_wake.notify_one();
                pane.snap.bound_session_id.and_then(|sid| {
                    let tracked = self.session_cwds.read().get(&sid).cloned()?;
                    let resolved = resolve_remote_cwd_path(&tracked, Some(&pane.snap.remote_home))?;
                    if resolved == pane.snap.remote_dir {
                        pane.last_followed_cwd = Some((sid, resolved));
                        None
                    } else {
                        pane.last_followed_cwd = Some((sid, resolved.clone()));
                        Some((sid, resolved))
                    }
                })
            } else {
                None
            };
            (enabled, nav)
        };
        let out = {
            let mut cfg = self.config.write();
            cfg.follow_terminal_cwd = next_follow;
            cfg.clone()
        };
        if let Some((sid, target_dir)) = immediate_nav {
            self.spawn_follow_cwd_remote(key, sid, &target_dir);
        }
        self.bump_revision();
        out
    }

    /// Cycles the default transfer conflict policy (`Ask` -> `Overwrite` -> `OverwriteIfNewer` -> `Rename` -> `Skip`).
    pub fn cycle_conflict_policy(&self, key: SftpInstanceKey) -> SftpConfig {
        let out = {
            let mut cfg = self.config.write();
            cfg.conflict_policy = next_conflict_policy(cfg.conflict_policy);
            cfg.clone()
        };
        self.conflicts.clear_batch_override(key);
        for pane in self.instances.write().values_mut() {
            pane.snap.conflict_policy = out.conflict_policy;
        }
        self.bump_revision();
        out
    }

    pub fn set_external_editor(&self, editor: Option<String>) -> SftpConfig {
        let out = {
            let mut cfg = self.config.write();
            cfg.external_editor = editor;
            cfg.clone()
        };
        for pane in self.instances.write().values_mut() {
            pane.snap.external_editor.clone_from(&out.external_editor);
        }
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

    // -----------------------------------------------------------------------
    // Per-Host Bookmarks
    // -----------------------------------------------------------------------

    fn host_key_for_instance(&self, key: SftpInstanceKey) -> Option<String> {
        self.instances
            .read()
            .get(&key)
            .and_then(|pane| pane.snap.connection.label().map(normalize_host_key))
            .filter(|s| !s.is_empty())
    }

    /// Toggles pinning of the active remote directory on `key`.
    pub fn toggle_pin_current_dir(&self, key: SftpInstanceKey) -> Option<SftpConfig> {
        let (host_key, remote_dir, existing_id) = {
            let guard = self.instances.read();
            let pane = guard.get(&key)?;
            let host = pane.snap.connection.label()?.to_string();
            let existing = pane.snap.current_dir_bookmark().map(|b| b.id.clone());
            (host, pane.snap.remote_dir.clone(), existing)
        };
        if let Some(id) = existing_id {
            self.remove_bookmark(key, &id)
        } else {
            let label = default_label_for_path(&remote_dir);
            let _ = host_key;
            self.add_bookmark(key, &label, &remote_dir)
        }
    }

    pub fn add_bookmark(
        &self,
        key: SftpInstanceKey,
        label: &str,
        remote_path: &str,
    ) -> Option<SftpConfig> {
        let host_key = self.host_key_for_instance(key)?;
        let (bm, out_cfg) = {
            let mut cfg = self.config.write();
            let bm = add_or_update_bookmark(&mut cfg.bookmarks, &host_key, label, remote_path);
            (bm, cfg.clone())
        };
        self.sync_all_instance_bookmarks(&out_cfg);
        self.set_banner(
            key,
            false,
            pawsh_core::global_i18n().fmt(SftpKey::notice_bookmark_added(&bm.label)),
        );
        Some(out_cfg)
    }

    pub fn remove_bookmark(&self, key: SftpInstanceKey, bookmark_id: &str) -> Option<SftpConfig> {
        let host_key = self.host_key_for_instance(key)?;
        let out_cfg = {
            let mut cfg = self.config.write();
            if !remove_bookmark(&mut cfg.bookmarks, &host_key, bookmark_id) {
                return None;
            }
            cfg.clone()
        };
        self.sync_all_instance_bookmarks(&out_cfg);
        self.set_banner(
            key,
            false,
            pawsh_core::global_i18n()
                .msg(SftpKey::NoticeBookmarkRemoved)
                .into_owned(),
        );
        Some(out_cfg)
    }

    pub fn rename_bookmark(
        &self,
        key: SftpInstanceKey,
        bookmark_id: &str,
        new_label: &str,
    ) -> Option<SftpConfig> {
        let host_key = self.host_key_for_instance(key)?;
        let out_cfg = {
            let mut cfg = self.config.write();
            if !rename_bookmark(&mut cfg.bookmarks, &host_key, bookmark_id, new_label) {
                return None;
            }
            cfg.clone()
        };
        self.sync_all_instance_bookmarks(&out_cfg);
        self.set_banner(
            key,
            false,
            pawsh_core::global_i18n().fmt(SftpKey::notice_bookmark_renamed(new_label.trim())),
        );
        Some(out_cfg)
    }

    fn sync_all_instance_bookmarks(&self, cfg: &SftpConfig) {
        let mut instances = self.instances.write();
        for pane in instances.values_mut() {
            pane.sync_bookmarks(cfg);
        }
    }

    // -----------------------------------------------------------------------
    // Drag-Out Download State
    // -----------------------------------------------------------------------

    pub fn start_drag_out(&self, payload: RemoteDragPayload) {
        let key = payload.source_key;
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.drag_out.active_drag = Some(payload);
        }
        self.bump_revision();
    }

    pub fn cancel_drag_out(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.drag_out.active_drag = None;
        }
        self.bump_revision();
    }

    /// Handles dropping dragged remote files/folders onto a local directory (or staging dropzone).
    pub fn drop_remote_to_local_dir(
        self: &Arc<Self>,
        source_key: SftpInstanceKey,
        entries: Vec<SftpDirEntry>,
        target_dir: &Path,
    ) {
        if let Some(pane) = self.instances.write().get_mut(&source_key) {
            pane.snap.drag_out.active_drag = None;
            pane.snap.drag_out.last_staged_dir = Some(target_dir.to_path_buf());
        }
        if entries.is_empty() {
            self.bump_revision();
            return;
        }
        let dir_label = target_dir.display().to_string();
        if entries.len() == 1 {
            let name = entries[0].name.clone();
            self.set_banner(
                source_key,
                false,
                pawsh_core::global_i18n()
                    .fmt(SftpKey::notice_drag_download_started(&name, &dir_label)),
            );
        }
        for entry in entries {
            self.spawn_download_to_dir(source_key, entry, target_dir.to_path_buf());
        }
    }

    // -----------------------------------------------------------------------
    // Remote Search
    // -----------------------------------------------------------------------

    pub fn toggle_remote_search(&self, key: SftpInstanceKey) {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.snap.remote_search.open = !pane.snap.remote_search.open;
        if !pane.snap.remote_search.open {
            pane.cancel_search();
        }
        drop(guard);
        self.bump_revision();
    }

    pub fn cycle_remote_search_mode(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.remote_search.mode = pane.snap.remote_search.mode.next();
        }
        self.bump_revision();
    }

    pub fn toggle_remote_search_case(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.remote_search.case_sensitive = !pane.snap.remote_search.case_sensitive;
        }
        self.bump_revision();
    }

    pub fn toggle_remote_search_hidden(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.remote_search.include_hidden = !pane.snap.remote_search.include_hidden;
        }
        self.bump_revision();
    }

    pub fn cancel_remote_search(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.cancel_search();
        }
        self.bump_revision();
    }

    pub fn spawn_remote_search(self: &Arc<Self>, key: SftpInstanceKey) {
        let (client, options, cancel) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            pane.cancel_search();
            let Some(client) = pane.client.clone() else {
                pane.snap.remote_search.error = Some("Not connected to an SFTP server".to_string());
                drop(guard);
                self.bump_revision();
                return;
            };

            let rs = &mut pane.snap.remote_search;
            let fn_q = rs.filename_query.trim().to_string();
            let ct_q = rs.content_query.trim().to_string();
            if fn_q.is_empty() && ct_q.is_empty() {
                rs.report = None;
                rs.error = None;
                drop(guard);
                self.bump_revision();
                return;
            }

            let mut opts = RemoteSearchOptions::new(pane.snap.remote_dir.clone())
                .with_include_hidden(rs.include_hidden);
            if !fn_q.is_empty() {
                opts = opts.with_filename_pattern(rs.mode.build_pattern(&fn_q, rs.case_sensitive));
            }
            if !ct_q.is_empty() {
                opts = opts.with_content_pattern(rs.mode.build_pattern(&ct_q, rs.case_sensitive));
            }
            let cancel = TransferCancelToken::new();
            pane.search_cancel = Some(cancel.clone());
            rs.open = true;
            rs.searching = true;
            rs.error = None;
            (client, opts, cancel)
        };
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = {
                let guard = client.lock().await;
                search_remote(&guard, &options, &cancel).await
            };
            {
                let mut map = shared.instances.write();
                if let Some(pane) = map.get_mut(&key) {
                    pane.snap.remote_search.searching = false;
                    match res {
                        Ok(report) => {
                            pane.snap.remote_search.report = Some(report);
                            pane.snap.remote_search.error = None;
                        }
                        Err(SftpError::Cancelled) => {
                            pane.snap.remote_search.error = None;
                        }
                        Err(err) => {
                            pane.snap.remote_search.error = Some(err.to_string());
                        }
                    }
                }
            }
            shared.bump_revision();
        });
    }

    pub fn jump_to_search_match(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        matched: RemoteSearchMatch,
    ) {
        if matched.metadata.is_dir() {
            self.spawn_navigate_remote(key, &matched.path);
        } else {
            let parent = remote_parent_path(&matched.path);
            self.spawn_navigate_remote(key, &parent);
            self.select_remote(key, matched.path);
        }
    }

    // -----------------------------------------------------------------------
    // Remote External Edit & Auto-Upload
    // -----------------------------------------------------------------------

    pub fn spawn_edit_remote_external(self: &Arc<Self>, key: SftpInstanceKey, entry: SftpDirEntry) {
        if entry.metadata.is_dir() {
            return;
        }
        let (client, editor_cmd, auto_upload, poll_ms) = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return;
            };
            let cfg = self.config.read();
            (
                pane.client.clone(),
                cfg.external_editor.clone(),
                cfg.auto_upload_edited_files,
                cfg.remote_edit_poll_interval_ms,
            )
        };
        let Some(client) = client else {
            self.set_banner(key, true, "Not connected to an SFTP server".to_string());
            return;
        };

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let cancel = TransferCancelToken::new();
            let fetch_res = {
                let guard = client.lock().await;
                RemoteFileEditSession::fetch(
                    &guard,
                    &entry.path,
                    None,
                    DEFAULT_REMOTE_EDIT_MAX_BYTES,
                    &cancel,
                )
                .await
            };
            let session = match fetch_res {
                Ok(sess) => sess,
                Err(err) => {
                    shared.set_banner(key, true, err.to_string());
                    return;
                }
            };
            let local_path = session.local_path().to_path_buf();
            if let Err(err) = launch_external_editor(editor_cmd.as_deref(), &local_path) {
                let _ = session.cleanup();
                shared.set_banner(key, true, err);
                return;
            }

            let edit_id = RemoteEditId(shared.next_edit_id.fetch_add(1, Ordering::Relaxed));
            let session_arc = Arc::new(tokio::sync::Mutex::new(session));
            let watcher_cancel = cancel.clone();
            let watcher = spawn_remote_edit_watcher(
                Arc::clone(&shared),
                key,
                edit_id,
                entry.name.clone(),
                Arc::clone(&client),
                Arc::clone(&session_arc),
                watcher_cancel,
                auto_upload,
                Duration::from_millis(poll_ms),
            );

            {
                let mut guard = shared.instances.write();
                if let Some(pane) = guard.get_mut(&key) {
                    pane.remote_edits.push(ActiveRemoteEditRuntime {
                        snapshot: ActiveRemoteEditSnapshot {
                            id: edit_id,
                            remote_path: entry.path.clone(),
                            file_name: entry.name.clone(),
                            local_path,
                            status: RemoteEditSyncStatus::Watching,
                        },
                        session: session_arc,
                        cancel,
                        watcher: Some(watcher),
                    });
                    pane.sync_active_edit_snapshots();
                    pane.snap.status_banner = Some((
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_edit_opened(&entry.name)),
                    ));
                }
            }
            shared.bump_revision();
        });
    }

    pub fn spawn_sync_remote_edit(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        edit_id: RemoteEditId,
        force_overwrite: bool,
    ) {
        let (client, session, cancel, file_name) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            let Some(client) = pane.client.clone() else {
                return;
            };
            let Some(edit) = pane
                .remote_edits
                .iter_mut()
                .find(|e| e.snapshot.id == edit_id)
            else {
                return;
            };
            edit.snapshot.status = RemoteEditSyncStatus::Uploading;
            let file_name = edit.snapshot.file_name.clone();
            let session = Arc::clone(&edit.session);
            let cancel = edit.cancel.clone();
            pane.sync_active_edit_snapshots();
            (client, session, cancel, file_name)
        };
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            sync_remote_edit_once(
                &shared,
                key,
                edit_id,
                &file_name,
                &client,
                &session,
                &cancel,
                !force_overwrite,
            )
            .await;
        });
    }

    pub fn close_remote_edit(&self, key: SftpInstanceKey, edit_id: RemoteEditId) {
        let removed = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            let Some(pos) = pane
                .remote_edits
                .iter()
                .position(|e| e.snapshot.id == edit_id)
            else {
                return;
            };
            let mut item = pane.remote_edits.remove(pos);
            item.stop_watcher();
            let name = item.snapshot.file_name.clone();
            pane.sync_active_edit_snapshots();
            pane.snap.status_banner = Some((
                false,
                pawsh_core::global_i18n().fmt(SftpKey::notice_edit_closed(&name)),
            ));
            Some(item.session)
        };
        drop(removed);
        self.bump_revision();
    }

    // -----------------------------------------------------------------------
    // Built-in Lightweight Preview & Quick-Edit Modal
    // -----------------------------------------------------------------------

    pub fn spawn_preview_remote_file(self: &Arc<Self>, key: SftpInstanceKey, entry: SftpDirEntry) {
        if entry.metadata.is_dir() {
            return;
        }
        let client = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            pane.cleanup_preview();
            pane.snap.preview = Some(RemotePreviewState::loading(
                entry.path.clone(),
                entry.name.clone(),
                entry.metadata.size,
                entry.metadata.permissions,
                entry.metadata.mtime,
            ));
            self.has_open_preview.store(true, Ordering::Release);
            pane.client.clone()
        };
        self.bump_revision();

        let Some(client) = client else {
            if let Some(pane) = self.instances.write().get_mut(&key)
                && let Some(ref mut prev) = pane.snap.preview
            {
                prev.kind =
                    PreviewContentKind::Error("Not connected to an SFTP server".to_string());
            }
            self.bump_revision();
            return;
        };

        let hint = classify_preview_extension(&entry.name);
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let max_bytes = match hint {
                PreviewFileHint::Image(_) => MAX_PREVIEW_IMAGE_BYTES,
                PreviewFileHint::Text(_) | PreviewFileHint::Generic => MAX_PREVIEW_TEXT_BYTES,
            };
            let read_res = {
                let guard = client.lock().await;
                guard.read_file_bytes(&entry.path, max_bytes).await
            };
            let next_kind = match read_res {
                Ok(bytes) => match hint {
                    PreviewFileHint::Image(fmt_label) => {
                        match write_preview_image_temp(&entry.name, &bytes) {
                            Ok((local_dir, local_path)) => PreviewContentKind::Image {
                                local_dir,
                                local_path,
                                format_label: fmt_label.to_string(),
                            },
                            Err(err) => PreviewContentKind::Error(err.to_string()),
                        }
                    }
                    PreviewFileHint::Text(lang) => {
                        if is_probably_binary(&bytes) {
                            PreviewContentKind::Binary
                        } else {
                            let text = String::from_utf8_lossy(&bytes).into_owned();
                            let cursor = text.len();
                            PreviewContentKind::Text {
                                language: lang.to_string(),
                                original: text.clone(),
                                draft: text,
                                editing: false,
                                cursor,
                            }
                        }
                    }
                    PreviewFileHint::Generic => {
                        if is_probably_binary(&bytes) {
                            PreviewContentKind::Binary
                        } else {
                            let text = String::from_utf8_lossy(&bytes).into_owned();
                            let cursor = text.len();
                            PreviewContentKind::Text {
                                language: "Text".to_string(),
                                original: text.clone(),
                                draft: text,
                                editing: false,
                                cursor,
                            }
                        }
                    }
                },
                Err(err) => PreviewContentKind::Error(err.to_string()),
            };

            {
                let mut guard = shared.instances.write();
                if let Some(pane) = guard.get_mut(&key)
                    && let Some(ref mut prev) = pane.snap.preview
                    && prev.remote_path == entry.path
                {
                    prev.kind = next_kind;
                }
            }
            shared.bump_revision();
        });
    }

    pub fn mutate_preview(
        &self,
        key: SftpInstanceKey,
        f: impl FnOnce(&mut RemotePreviewState) -> bool,
    ) -> bool {
        let changed = {
            let mut guard = self.instances.write();
            guard
                .get_mut(&key)
                .and_then(|pane| pane.snap.preview.as_mut())
                .is_some_and(f)
        };
        if changed {
            self.bump_revision();
        }
        changed
    }

    pub fn close_preview(&self, key: SftpInstanceKey) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.cleanup_preview();
        }
        let any_preview = guard.values().any(|p| p.snap.preview.is_some());
        self.has_open_preview.store(any_preview, Ordering::Release);
        drop(guard);
        self.bump_revision();
    }

    pub fn spawn_save_preview(self: &Arc<Self>, key: SftpInstanceKey) {
        let (client, remote_path, file_name, permissions, bytes) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            let Some(client) = pane.client.clone() else {
                return;
            };
            let Some(ref mut prev) = pane.snap.preview else {
                return;
            };
            let Some(draft) = prev.text_draft().map(str::to_string) else {
                return;
            };
            prev.saving = true;
            prev.save_error = None;
            (
                client,
                prev.remote_path.clone(),
                prev.file_name.clone(),
                prev.permissions,
                draft.into_bytes(),
            )
        };
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let new_len = bytes.len() as u64;
            let res = {
                let guard = client.lock().await;
                let write_res = guard.write_file_bytes(&remote_path, &bytes).await;
                if write_res.is_ok() && permissions != 0 {
                    let _ = guard
                        .set_permissions(&remote_path, permissions & 0o7777)
                        .await;
                }
                write_res
            };
            {
                let mut guard = shared.instances.write();
                if let Some(pane) = guard.get_mut(&key)
                    && let Some(ref mut prev) = pane.snap.preview
                    && prev.remote_path == remote_path
                {
                    match res {
                        Ok(()) => {
                            prev.mark_saved(new_len);
                            pane.snap.status_banner = Some((
                                false,
                                pawsh_core::global_i18n()
                                    .fmt(SftpKey::notice_preview_saved(&file_name)),
                            ));
                        }
                        Err(ref err) => {
                            prev.saving = false;
                            prev.save_error = Some(err.to_string());
                        }
                    }
                }
            }
            if res.is_ok() {
                shared.spawn_refresh_remote(key);
            }
            shared.bump_revision();
        });
    }

    // -----------------------------------------------------------------------
    // Local & Remote Navigation
    // -----------------------------------------------------------------------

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

    /// Attaches an SFTP instance directly to a live SSH session (zero re-authentication!),
    /// watches `live.subscribe_epoch()` to reopen the SFTP channel across reconnects, and runs
    /// a background bound sync watcher keeping both remote directory contents and terminal CWD
    /// in sync with the live session.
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
        let (follow_cwd, my_connect_seq, sync_wake, exec_cwd_reset, prev_client) = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.connect_seq = pane.connect_seq.wrapping_add(1);
            pane.nav_seq = pane.nav_seq.wrapping_add(1);
            let seq = pane.connect_seq;
            pane.abort_watcher();
            pane.cancel_search();
            let prev = pane.client.take();
            pane.auto_attach_suppressed_for = None;
            pane.last_followed_cwd = None;
            pane.snap.bound_session_id = Some(session_id);
            pane.snap.connection = SftpConnectionState::Connecting {
                label: label.clone(),
            };
            pane.snap.remote_loading = true;
            pane.snap.remote_error = None;
            pane.snap.status_banner = None;
            (
                pane.snap.follow_terminal_cwd,
                seq,
                Arc::clone(&pane.sync_wake),
                Arc::clone(&pane.exec_cwd_reset),
                prev,
            )
        };
        self.bump_revision();

        if let Some(old_client) = prev_client {
            self.tokio_handle().spawn(async move {
                let _ = old_client.lock().await.close().await;
            });
        }

        let tracked_cwd = if follow_cwd {
            self.session_cwds.read().get(&session_id).cloned()
        } else {
            None
        };
        let osc7_authoritative = self.is_osc7_authoritative(session_id);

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

                    // Resolve the initial directory when Follow Terminal CWD is enabled:
                    // 1. Authoritative OSC 7 CWD if already reported.
                    // 2. Otherwise probe the interactive remote shell's live CWD over `exec`
                    //    so attaching to an already-active SSH session lands directly in its CWD.
                    // 3. Fallback to any prompt-derived CWD hint or the SFTP home directory.
                    let resolved_tracked = tracked_cwd
                        .as_deref()
                        .and_then(|c| resolve_remote_cwd_path(c, Some(&home_norm)));
                    let initial_target_cwd = if follow_cwd {
                        if osc7_authoritative {
                            resolved_tracked
                        } else {
                            match live.probe_shell_cwd(BOUND_CWD_PROBE_TIMEOUT).await {
                                Ok(Some(probed)) => {
                                    let norm = normalize_remote_path(&probed);
                                    shared.exec_cwd_active_sessions.write().insert(session_id);
                                    shared.session_cwds.write().insert(session_id, norm.clone());
                                    Some(norm)
                                }
                                _ => resolved_tracked,
                            }
                        }
                    } else {
                        None
                    };

                    let (start_dir, initial_ls, followed_dir) =
                        if let Some(ref cwd) = initial_target_cwd {
                            match client.ls(cwd).await {
                                Ok(entries) => (cwd.clone(), Ok(entries), Some(cwd.clone())),
                                Err(_) => (home_norm.clone(), client.ls(&home_norm).await, None),
                            }
                        } else {
                            (home_norm.clone(), client.ls(&home_norm).await, None)
                        };

                    let client_arc = Arc::new(tokio::sync::Mutex::new(client));

                    // Verify this attach attempt has not been superseded before installing watchers.
                    let still_current = shared
                        .instances
                        .read()
                        .get(&key)
                        .is_some_and(|pane| pane.connect_seq == my_connect_seq);
                    if !still_current {
                        let _ = client_arc.lock().await.close().await;
                        return;
                    }

                    // Watch seamless reconnect epochs and automatically reopen SFTP channel!
                    let watcher = spawn_epoch_reopen_watcher(
                        Arc::clone(&shared),
                        key,
                        my_connect_seq,
                        &live,
                        Arc::clone(&client_arc),
                        label.clone(),
                        Arc::clone(&sync_wake),
                        Arc::clone(&exec_cwd_reset),
                    );

                    // Watch live remote directory contents & terminal CWD changes on the bound session.
                    let sync_watcher = spawn_bound_sync_watcher(
                        Arc::clone(&shared),
                        key,
                        session_id,
                        my_connect_seq,
                        live.clone(),
                        Arc::clone(&client_arc),
                        sync_wake,
                        exec_cwd_reset,
                    );

                    let committed = {
                        let cfg = shared.config.read().clone();
                        let mut guard = shared.instances.write();
                        if let Some(pane) = guard.get_mut(&key)
                            && pane.connect_seq == my_connect_seq
                        {
                            pane.abort_watcher();
                            pane.client = Some(Arc::clone(&client_arc));
                            pane.epoch_watcher = Some(watcher);
                            pane.bound_sync_watcher = Some(sync_watcher);
                            pane.snap.bound_session_id = Some(session_id);
                            pane.snap.connection = SftpConnectionState::Connected {
                                label,
                                binding,
                                epoch,
                            };
                            pane.snap.remote_home = home_norm;
                            pane.snap.remote_dir = start_dir;
                            pane.last_followed_cwd = followed_dir.map(|c| (session_id, c));
                            pane.snap.remote_loading = false;
                            pane.snap.selected_remote = None;
                            pane.sync_bookmarks(&cfg);
                            pane.snap.status_banner = Some((
                                false,
                                pawsh_core::global_i18n()
                                    .msg(SftpKey::NoticeAttached)
                                    .into_owned(),
                            ));
                            match initial_ls {
                                Ok(entries) => {
                                    pane.snap.remote_entries = entries;
                                    pane.snap.remote_error = None;
                                }
                                Err(err) => {
                                    pane.snap.remote_error = Some(err.to_string());
                                }
                            }
                            true
                        } else {
                            watcher.abort();
                            sync_watcher.abort();
                            false
                        }
                    };
                    if committed {
                        shared.bump_revision();
                    } else {
                        let _ = client_arc.lock().await.close().await;
                    }
                }
                Err(err) => {
                    let mut updated = false;
                    if let Some(pane) = shared.instances.write().get_mut(&key)
                        && pane.connect_seq == my_connect_seq
                    {
                        pane.auto_attach_suppressed_for = Some(session_id);
                        pane.snap.remote_loading = false;
                        pane.snap.connection = SftpConnectionState::Error(err.to_string());
                        pane.snap.remote_error = Some(err.to_string());
                        updated = true;
                    }
                    if updated {
                        shared.bump_revision();
                    }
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
        let (my_connect_seq, prev_client) = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.connect_seq = pane.connect_seq.wrapping_add(1);
            pane.nav_seq = pane.nav_seq.wrapping_add(1);
            let seq = pane.connect_seq;
            pane.abort_watcher();
            pane.cancel_search();
            let prev = pane.client.take();
            pane.snap.bound_session_id = None;
            pane.snap.connection = SftpConnectionState::Connecting {
                label: label.clone(),
            };
            pane.snap.remote_loading = true;
            pane.snap.remote_error = None;
            pane.snap.status_banner = None;
            (seq, prev)
        };
        self.bump_revision();

        if let Some(old_client) = prev_client {
            self.tokio_handle().spawn(async move {
                let _ = old_client.lock().await.close().await;
            });
        }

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

                    let committed = {
                        let cfg = shared.config.read().clone();
                        let mut guard = shared.instances.write();
                        if let Some(pane) = guard.get_mut(&key)
                            && pane.connect_seq == my_connect_seq
                        {
                            pane.abort_watcher();
                            pane.client = Some(Arc::clone(&client_arc));
                            pane.snap.connection = SftpConnectionState::Connected {
                                label,
                                binding,
                                epoch,
                            };
                            pane.snap.remote_home = home_norm.clone();
                            pane.snap.remote_dir = home_norm;
                            pane.snap.remote_loading = false;
                            pane.snap.selected_remote = None;
                            pane.sync_bookmarks(&cfg);
                            match initial_ls {
                                Ok(entries) => {
                                    pane.snap.remote_entries = entries;
                                    pane.snap.remote_error = None;
                                }
                                Err(err) => {
                                    pane.snap.remote_error = Some(err.to_string());
                                }
                            }
                            true
                        } else {
                            false
                        }
                    };
                    if committed {
                        shared.bump_revision();
                    } else {
                        let _ = client_arc.lock().await.close().await;
                    }
                }
                Err(err) => {
                    let mut updated = false;
                    if let Some(pane) = shared.instances.write().get_mut(&key)
                        && pane.connect_seq == my_connect_seq
                    {
                        pane.snap.remote_loading = false;
                        pane.snap.connection = SftpConnectionState::Error(err.to_string());
                        pane.snap.remote_error = Some(err.to_string());
                        updated = true;
                    }
                    if updated {
                        shared.bump_revision();
                    }
                }
            }
        });
    }

    pub fn disconnect_instance(self: &Arc<Self>, key: SftpInstanceKey) {
        self.conflicts.cancel_for_instance(key);
        let (client_to_close, edit_sessions) = {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key) {
                pane.connect_seq = pane.connect_seq.wrapping_add(1);
                pane.nav_seq = pane.nav_seq.wrapping_add(1);
                pane.abort_watcher();
                pane.cancel_search();
                let edits = pane.cleanup_all_remote_edits();
                pane.cleanup_preview();
                pane.auto_attach_suppressed_for = pane.snap.bound_session_id;
                pane.last_followed_cwd = None;
                pane.snap.connection = SftpConnectionState::Disconnected;
                pane.snap.remote_entries.clear();
                pane.snap.bookmarks.clear();
                pane.snap.remote_loading = false;
                pane.snap.remote_error = None;
                pane.snap.selected_remote = None;
                pane.snap.pending_delete = None;
                pane.snap.drag_out.active_drag = None;
                (pane.client.take(), edits)
            } else {
                (None, Vec::new())
            }
        };
        {
            let any_preview = self
                .instances
                .read()
                .values()
                .any(|p| p.snap.preview.is_some());
            self.has_open_preview.store(any_preview, Ordering::Release);
        }
        drop(edit_sessions);
        self.bump_revision();

        if let Some(client) = client_to_close {
            self.tokio_handle().spawn(async move {
                let _ = client.lock().await.close().await;
            });
        }
    }

    pub fn spawn_navigate_remote(self: &Arc<Self>, key: SftpInstanceKey, path: &str) {
        let norm = normalize_remote_path(path);
        let (client, expected_connect_seq, expected_nav_seq) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            pane.nav_seq = pane.nav_seq.wrapping_add(1);
            pane.snap.remote_dir.clone_from(&norm);
            pane.snap.selected_remote = None;
            pane.snap.pending_delete = None;
            pane.snap.remote_loading = true;
            pane.snap.remote_error = None;
            (pane.client.clone(), pane.connect_seq, pane.nav_seq)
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
            let mut updated = false;
            let mut map = shared.instances.write();
            if let Some(pane) = map.get_mut(&key)
                && pane.connect_seq == expected_connect_seq
                && pane.nav_seq == expected_nav_seq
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
                updated = true;
            }
            drop(map);
            if updated {
                shared.bump_revision();
            }
        });
    }

    /// Follows a terminal CWD change cleanly without flashing a loading/error state when a live
    /// SFTP client is attached (atomically committing `remote_dir` + `remote_entries` on `ls`
    /// success), while still updating `remote_dir` synchronously in client-less unit tests.
    fn spawn_follow_cwd_remote(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        session_id: SessionId,
        path: &str,
    ) {
        let norm = normalize_remote_path(path);
        let (client, expected_connect_seq, expected_nav_seq) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            pane.nav_seq = pane.nav_seq.wrapping_add(1);
            let client = pane.client.clone();
            if client.is_none() {
                // Headless/unit-test bound state without an active SFTP transport: update
                // `remote_dir` synchronously so state-machine assertions observe it immediately.
                pane.snap.remote_dir.clone_from(&norm);
                pane.snap.selected_remote = None;
                pane.snap.pending_delete = None;
            }
            (client, pane.connect_seq, pane.nav_seq)
        };
        let Some(client) = client else {
            self.bump_revision();
            return;
        };

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = {
                let guard = client.lock().await;
                tokio::time::timeout(BOUND_SYNC_LS_TIMEOUT, guard.ls(&norm)).await
            };
            let mut updated = false;
            let mut map = shared.instances.write();
            if let Some(pane) = map.get_mut(&key)
                && pane.connect_seq == expected_connect_seq
                && pane.nav_seq == expected_nav_seq
                && pane.snap.connection.is_connected()
            {
                match res {
                    Ok(Ok(entries)) => {
                        pane.snap.remote_dir.clone_from(&norm);
                        pane.snap.remote_entries = entries;
                        pane.snap.remote_loading = false;
                        pane.snap.remote_error = None;
                        pane.snap.selected_remote = None;
                        pane.snap.pending_delete = None;
                        pane.last_followed_cwd = Some((session_id, norm));
                        updated = true;
                    }
                    Ok(Err(err)) => {
                        tracing::debug!(
                            path = %norm,
                            %err,
                            "SFTP follow-CWD directory listing failed; retaining current directory"
                        );
                        if pane.last_followed_cwd.as_ref() == Some(&(session_id, norm)) {
                            pane.last_followed_cwd = None;
                        }
                    }
                    Err(_) => {
                        if pane.last_followed_cwd.as_ref() == Some(&(session_id, norm)) {
                            pane.last_followed_cwd = None;
                        }
                    }
                }
            }
            drop(map);
            if updated {
                shared.bump_revision();
            }
        });
    }

    /// Performs a single non-flickering remote directory sync against `key`'s connected SFTP
    /// client, returning `true` when the file list changed (added, removed, renamed, resized,
    /// modified, or permission-changed entries).
    ///
    /// Uses `try_lock()` so background syncing never contends with active transfers, searches,
    /// or explicit user navigation, and preserves the current selection if the entry still exists.
    pub async fn sync_remote_dir_once(self: &Arc<Self>, key: SftpInstanceKey) -> bool {
        let (client, current_dir, expected_connect_seq, expected_nav_seq) = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return false;
            };
            if !pane.snap.connection.is_connected() || pane.snap.remote_loading {
                return false;
            }
            let Some(client) = pane.client.clone() else {
                return false;
            };
            (
                client,
                pane.snap.remote_dir.clone(),
                pane.connect_seq,
                pane.nav_seq,
            )
        };

        let res = {
            let Ok(guard) = client.try_lock() else {
                return false;
            };
            tokio::time::timeout(BOUND_SYNC_LS_TIMEOUT, guard.ls(&current_dir)).await
        };

        let changed = {
            let mut map = self.instances.write();
            let Some(pane) = map.get_mut(&key) else {
                return false;
            };
            if pane.connect_seq != expected_connect_seq
                || pane.nav_seq != expected_nav_seq
                || pane.snap.remote_dir != current_dir
                || !pane.snap.connection.is_connected()
                || pane.snap.remote_loading
            {
                return false;
            }
            match res {
                Ok(Ok(fresh_entries)) => {
                    let entries_changed =
                        remote_entries_changed(&pane.snap.remote_entries, &fresh_entries);
                    let had_error = pane.snap.remote_error.is_some();
                    if !entries_changed && !had_error {
                        false
                    } else {
                        pane.snap.remote_entries = fresh_entries;
                        pane.snap.remote_error = None;
                        if let Some(ref sel) = pane.snap.selected_remote
                            && !pane.snap.remote_entries.iter().any(|e| &e.path == sel)
                        {
                            pane.snap.selected_remote = None;
                        }
                        if let Some(ref del) = pane.snap.pending_delete
                            && !pane.snap.remote_entries.iter().any(|e| e.path == del.path)
                        {
                            pane.snap.pending_delete = None;
                        }
                        true
                    }
                }
                Ok(Err(err)) if err.is_not_found() => {
                    let err_msg = err.to_string();
                    let changed = !pane.snap.remote_entries.is_empty()
                        || pane.snap.remote_error.as_deref() != Some(err_msg.as_str());
                    pane.snap.remote_entries.clear();
                    pane.snap.selected_remote = None;
                    pane.snap.pending_delete = None;
                    pane.snap.remote_error = Some(err_msg);
                    changed
                }
                Ok(Err(err)) => {
                    tracing::debug!(
                        dir = %current_dir,
                        %err,
                        "background SFTP directory sync failed; retaining current snapshot"
                    );
                    false
                }
                Err(_) => {
                    tracing::debug!(
                        dir = %current_dir,
                        "background SFTP directory sync timed out"
                    );
                    false
                }
            }
        };

        if changed {
            self.bump_revision();
        }
        changed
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
                        pawsh_core::global_i18n().fmt(SftpKey::notice_mkdir(&display_name)),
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
                        pawsh_core::global_i18n().fmt(SftpKey::notice_renamed(&new_name)),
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
                        pawsh_core::global_i18n().fmt(SftpKey::notice_chmod(&octal)),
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
                        pawsh_core::global_i18n().fmt(SftpKey::notice_deleted(&entry.name)),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Err(err) => shared.set_banner(key, true, err.to_string()),
            }
        });
    }

    // -----------------------------------------------------------------------
    // Resumable, Conflict-Aware Uploads & Downloads
    // -----------------------------------------------------------------------

    /// Uploads a local file or directory recursively into the instance's active remote directory
    /// using resumable SFTP writes and conflict-policy evaluation.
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
        let local_meta = std::fs::metadata(&local_path).ok();
        let is_dir = local_meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
        let initial_size = local_meta
            .as_ref()
            .map_or(0, |m| if is_dir { 0 } else { m.len() });

        let (tid, cancel_token) = self.transfers.enqueue_for_instance(
            key,
            TransferDirection::Upload,
            name.clone(),
            local_path.clone(),
            remote_dest.clone(),
            is_dir,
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
                key,
                &local_path,
                &remote_dest,
                &cancel_token,
                &shared,
                tid,
            )
            .await;

            match res {
                Ok(TransferOutcome::Transferred(total)) => {
                    shared.transfers.mark_completed(tid, total);
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_uploaded(&name)),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Ok(TransferOutcome::Skipped) => {
                    shared.transfers.mark_skipped(tid);
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_skipped(&name)),
                    );
                }
                Err(SftpError::Cancelled) => {
                    shared.transfers.mark_cancelled(tid);
                }
                Err(err) => {
                    shared.transfers.mark_failed(tid, err.to_string());
                    shared.set_banner(key, true, err.to_string());
                }
            }
            if shared.transfers.active_count() == 0 {
                shared.conflicts.clear_batch_override(key);
            }
            shared.bump_revision();
        });
    }

    /// Downloads a remote file or directory recursively into the instance's active local directory.
    pub fn spawn_download(self: &Arc<Self>, key: SftpInstanceKey, entry: SftpDirEntry) {
        let local_dir = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return;
            };
            pane.snap.local_dir.clone()
        };
        self.spawn_download_to_dir(key, entry, local_dir);
    }

    /// Downloads a remote file or directory into an explicit `target_dir` using resumable SFTP
    /// transfers and conflict-policy evaluation.
    pub fn spawn_download_to_dir(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        entry: SftpDirEntry,
        target_dir: PathBuf,
    ) {
        if let Err(err) = validate_sftp_entry_name(&entry.name) {
            self.set_banner(key, true, err.to_string());
            return;
        }
        let client = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return;
            };
            pane.client.clone()
        };
        let Some(client) = client else {
            self.set_banner(key, true, "Not connected to an SFTP server".to_string());
            return;
        };

        let local_dest = target_dir.join(&entry.name);
        let is_dir = entry.metadata.is_dir();
        let (tid, cancel_token) = self.transfers.enqueue_for_instance(
            key,
            TransferDirection::Download,
            entry.name.clone(),
            local_dest.clone(),
            entry.path.clone(),
            is_dir,
            entry.metadata.size,
        );
        self.queue_expanded.store(true, Ordering::Release);
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            if let Err(err) = tokio::fs::create_dir_all(&target_dir).await {
                shared.transfers.mark_failed(tid, err.to_string());
                shared.set_banner(key, true, err.to_string());
                shared.bump_revision();
                return;
            }
            shared.transfers.mark_running(tid);
            shared.bump_revision();

            let res = download_entry_recursive(
                &client,
                key,
                &entry,
                &local_dest,
                &cancel_token,
                &shared,
                tid,
            )
            .await;

            match res {
                Ok(TransferOutcome::Transferred(total)) => {
                    shared.transfers.mark_completed(tid, total);
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_downloaded(&entry.name)),
                    );
                    shared.spawn_refresh_local(key);
                }
                Ok(TransferOutcome::Skipped) => {
                    shared.transfers.mark_skipped(tid);
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_skipped(&entry.name)),
                    );
                }
                Err(SftpError::Cancelled) => {
                    shared.transfers.mark_cancelled(tid);
                }
                Err(err) => {
                    shared.transfers.mark_failed(tid, err.to_string());
                    shared.set_banner(key, true, err.to_string());
                }
            }
            if shared.transfers.active_count() == 0 {
                shared.conflicts.clear_batch_override(key);
            }
            shared.bump_revision();
        });
    }

    /// Resumes an interrupted (`Cancelled` or `Failed`) upload or download using Wave 1
    /// `upload_file_resumable` / `download_file_resumable` with automatic partial-offset probing.
    pub fn spawn_resume_transfer(self: &Arc<Self>, id: TransferId) {
        let Some((item, cancel_token)) = self.transfers.prepare_resume(id) else {
            return;
        };
        let key = item.instance_key;
        let client = self
            .instances
            .read()
            .get(&key)
            .and_then(|p| p.client.clone());
        let Some(client) = client else {
            self.transfers
                .mark_failed(id, "Not connected to an SFTP server");
            self.bump_revision();
            return;
        };
        self.queue_expanded.store(true, Ordering::Release);
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            shared.transfers.mark_running(id);
            shared.bump_revision();

            let res = match item.direction {
                TransferDirection::Upload => {
                    let guard = client.lock().await;
                    guard
                        .upload_file_resumable(
                            &item.local_path,
                            &item.remote_path,
                            None,
                            &cancel_token,
                            |p| {
                                shared.transfers.update_progress(id, &p);
                                shared.bump_revision();
                            },
                        )
                        .await
                }
                TransferDirection::Download => {
                    let guard = client.lock().await;
                    guard
                        .download_file_resumable(
                            &item.remote_path,
                            &item.local_path,
                            None,
                            &cancel_token,
                            |p| {
                                shared.transfers.update_progress(id, &p);
                                shared.bump_revision();
                            },
                        )
                        .await
                }
            };

            match res {
                Ok(summary) => {
                    shared
                        .transfers
                        .set_resumed_from_offset(id, summary.resumed_from_offset);
                    shared.transfers.mark_completed(id, summary.total_bytes);
                    match item.direction {
                        TransferDirection::Upload => {
                            shared.set_banner(
                                key,
                                false,
                                pawsh_core::global_i18n()
                                    .fmt(SftpKey::notice_uploaded(&item.label)),
                            );
                            shared.spawn_refresh_remote(key);
                        }
                        TransferDirection::Download => {
                            shared.set_banner(
                                key,
                                false,
                                pawsh_core::global_i18n()
                                    .fmt(SftpKey::notice_downloaded(&item.label)),
                            );
                            shared.spawn_refresh_local(key);
                        }
                    }
                }
                Err(SftpError::Cancelled) => {
                    shared.transfers.mark_cancelled(id);
                }
                Err(err) => {
                    shared.transfers.mark_failed(id, err.to_string());
                    shared.set_banner(key, true, err.to_string());
                }
            }
            shared.bump_revision();
        });
    }
}

enum TransferOutcome {
    Transferred(u64),
    Skipped,
}

/// Text edit operation for an active inline input field.
#[derive(Clone, Debug)]
pub enum InputEditOp {
    Insert(String),
    Backspace,
    Clear,
}

fn looks_like_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Parses an incoming CWD payload (`file://host/path`, POSIX absolute path, or `~`/`~/...`) into
/// a clean POSIX remote path, rejecting Windows drive/UNC paths and relative tokens.
///
/// When `remote_home` is `Some`, expands `~` and `~/...` against it; when `None`, preserves
/// normalized `~` / `~/...` so it can be expanded once the bound SFTP session resolves its home.
pub(crate) fn resolve_remote_cwd_path(raw: &str, remote_home: Option<&str>) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }

    let decoded = if trimmed
        .as_bytes()
        .get(..7)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"file://"))
    {
        SessionCwdUpdate::parse_osc7(SessionId::new(), None, trimmed)?.cwd
    } else {
        trimmed.to_string()
    };

    let path = decoded.trim();
    if path.is_empty() || looks_like_windows_drive_path(path) || path.starts_with("\\\\") {
        return None;
    }

    if path == "~" {
        return Some(remote_home.map_or_else(|| "~".to_string(), normalize_remote_path));
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = remote_home {
            let joined = join_remote_path(&normalize_remote_path(home), rest);
            return Some(normalize_remote_path(&joined));
        }
        let cleaned_rest = rest.trim_start_matches('/');
        return Some(if cleaned_rest.is_empty() {
            "~".to_string()
        } else {
            format!("~/{cleaned_rest}")
        });
    }
    if !path.starts_with('/') {
        return None;
    }
    Some(normalize_remote_path(path))
}

fn remote_entries_changed(current: &[SftpDirEntry], fresh: &[SftpDirEntry]) -> bool {
    if current.len() != fresh.len() {
        return true;
    }
    current.iter().zip(fresh.iter()).any(|(a, b)| {
        a.name != b.name
            || a.path != b.path
            || a.metadata.kind != b.metadata.kind
            || a.metadata.size != b.metadata.size
            || a.metadata.permissions != b.metadata.permissions
            || a.metadata.mtime != b.metadata.mtime
    })
}

fn bound_sync_interval_for_entry_count(count: usize) -> Duration {
    if count > 2_000 {
        HUGE_DIR_BOUND_SYNC_INTERVAL
    } else if count > 500 {
        LARGE_DIR_BOUND_SYNC_INTERVAL
    } else {
        DEFAULT_BOUND_SYNC_INTERVAL
    }
}

fn write_preview_image_temp(name: &str, bytes: &[u8]) -> std::io::Result<(PathBuf, PathBuf)> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir =
        std::env::temp_dir().join(format!("pawsh-sftp-preview-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let safe_name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let file_name = if safe_name.is_empty() || safe_name == "." || safe_name == ".." {
        "preview.bin".to_string()
    } else {
        safe_name
    };
    let path = dir.join(file_name);
    std::fs::write(&path, bytes)?;
    Ok((dir, path))
}

#[allow(
    clippy::too_many_arguments,
    reason = "watcher task spawns with shared state, instance/edit identifiers, client, session, cancellation, and polling config"
)]
fn spawn_remote_edit_watcher(
    shared: Arc<SftpSharedState>,
    key: SftpInstanceKey,
    edit_id: RemoteEditId,
    file_name: String,
    client: Arc<tokio::sync::Mutex<SftpClient>>,
    session: Arc<tokio::sync::Mutex<RemoteFileEditSession>>,
    cancel: TransferCancelToken,
    auto_upload: bool,
    poll_interval: Duration,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(poll_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Skip immediate first tick right after fetch.
        ticker.tick().await;
        loop {
            ticker.tick().await;
            if cancel.is_cancelled() || !shared.is_active() {
                break;
            }
            if !auto_upload {
                continue;
            }
            let has_changes = {
                let guard = session.lock().await;
                guard.has_local_changes().unwrap_or(false)
            };
            if has_changes {
                sync_remote_edit_once(
                    &shared, key, edit_id, &file_name, &client, &session, &cancel, true,
                )
                .await;
            }
        }
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "remote-edit sync helper takes shared state, identifiers, client, session, cancellation token, and conflict flag"
)]
async fn sync_remote_edit_once(
    shared: &Arc<SftpSharedState>,
    key: SftpInstanceKey,
    edit_id: RemoteEditId,
    file_name: &str,
    client: &Arc<tokio::sync::Mutex<SftpClient>>,
    session: &Arc<tokio::sync::Mutex<RemoteFileEditSession>>,
    cancel: &TransferCancelToken,
    check_remote_conflict: bool,
) {
    let outcome = {
        let client_guard = client.lock().await;
        let mut sess_guard = session.lock().await;
        sess_guard
            .upload_if_modified(&client_guard, check_remote_conflict, cancel)
            .await
    };

    let mut refresh = false;
    {
        let mut guard = shared.instances.write();
        if let Some(pane) = guard.get_mut(&key)
            && let Some(edit) = pane
                .remote_edits
                .iter_mut()
                .find(|e| e.snapshot.id == edit_id)
        {
            match outcome {
                Ok(RemoteEditUploadOutcome::Unchanged) => {
                    if matches!(edit.snapshot.status, RemoteEditSyncStatus::Uploading) {
                        edit.snapshot.status = RemoteEditSyncStatus::Watching;
                    }
                }
                Ok(RemoteEditUploadOutcome::Uploaded { bytes_written, .. }) => {
                    edit.snapshot.status = RemoteEditSyncStatus::Synced {
                        bytes: bytes_written,
                    };
                    pane.snap.status_banner = Some((
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_edit_uploaded(file_name)),
                    ));
                    refresh = true;
                }
                Ok(RemoteEditUploadOutcome::RemoteModifiedConflict {
                    expected_mtime,
                    current_mtime,
                }) => {
                    edit.snapshot.status = RemoteEditSyncStatus::Conflict {
                        expected_mtime,
                        current_mtime,
                    };
                    pane.snap.status_banner = Some((
                        true,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_edit_conflict(file_name)),
                    ));
                }
                Err(SftpError::Cancelled) => {}
                Err(err) => {
                    edit.snapshot.status = RemoteEditSyncStatus::Error(err.to_string());
                    pane.snap.status_banner = Some((true, err.to_string()));
                }
            }
            pane.sync_active_edit_snapshots();
        }
    }
    shared.bump_revision();
    if refresh {
        shared.spawn_refresh_remote(key);
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "epoch watcher coordinates shared state, instance/generation ids, live session, client, label, and sync wake handles"
)]
fn spawn_epoch_reopen_watcher(
    shared: Arc<SftpSharedState>,
    key: SftpInstanceKey,
    expected_connect_seq: u64,
    live: &LiveSshSession,
    client: Arc<tokio::sync::Mutex<SftpClient>>,
    label: String,
    sync_wake: Arc<tokio::sync::Notify>,
    exec_cwd_reset: Arc<AtomicU64>,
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
            let still_current = {
                let mut guard = shared.instances.write();
                if let Some(pane) = guard.get_mut(&key)
                    && pane.connect_seq == expected_connect_seq
                {
                    pane.snap.connection = SftpConnectionState::Reconnecting {
                        label: label.clone(),
                    };
                    true
                } else {
                    false
                }
            };
            if !still_current {
                break;
            }
            shared.bump_revision();

            let reopen_res = client.lock().await.reopen_channel().await;
            match reopen_res {
                Ok(()) => {
                    let binding = client.lock().await.binding();
                    let committed = {
                        let mut guard = shared.instances.write();
                        if let Some(pane) = guard.get_mut(&key)
                            && pane.connect_seq == expected_connect_seq
                        {
                            pane.snap.connection = SftpConnectionState::Connected {
                                label: label.clone(),
                                binding,
                                epoch: new_epoch,
                            };
                            pane.snap.status_banner = Some((
                                false,
                                pawsh_core::global_i18n()
                                    .msg(SftpKey::NoticeReopened)
                                    .into_owned(),
                            ));
                            true
                        } else {
                            false
                        }
                    };
                    if !committed {
                        break;
                    }
                    exec_cwd_reset.fetch_add(1, Ordering::AcqRel);
                    shared.bump_revision();
                    shared.spawn_refresh_remote(key);
                    sync_wake.notify_one();
                }
                Err(err) => {
                    let mut updated = false;
                    if let Some(pane) = shared.instances.write().get_mut(&key)
                        && pane.connect_seq == expected_connect_seq
                    {
                        pane.snap.connection = SftpConnectionState::Error(err.to_string());
                        updated = true;
                    }
                    if !updated {
                        break;
                    }
                    shared.bump_revision();
                }
            }
        }
    })
}

/// Background synchronization loop for a connected bound SFTP pane (`BoundDrawer` or `BoundTab`):
/// 1. When `follow_terminal_cwd` is enabled and OSC 7 has not been emitted by the remote shell,
///    probes the interactive PTY shell's live working directory via [`LiveSshSession::probe_shell_cwd`]
///    so SFTP follows `cd` commands on standard Linux/macOS/BSD servers automatically.
/// 2. Silently refreshes the displayed remote directory listing over the multiplexed SFTP channel
///    using `try_lock()` (zero contention with transfers/user actions, zero UI flicker/repaint
///    when unchanged) so file creations, deletions, renames, content edits, and permission changes
///    from the terminal appear automatically.
/// 3. Pauses completely when `BoundDrawer` is closed (`0` network traffic while hidden) and wakes
///    immediately on command completion, drawer open, tab focus, or toggle changes.
#[allow(
    clippy::too_many_arguments,
    reason = "bound sync watcher coordinates shared state, instance/session/generation ids, live session, client, and wake/reset handles"
)]
fn spawn_bound_sync_watcher(
    shared: Arc<SftpSharedState>,
    key: SftpInstanceKey,
    session_id: SessionId,
    expected_connect_seq: u64,
    live: LiveSshSession,
    client: Arc<tokio::sync::Mutex<SftpClient>>,
    sync_wake: Arc<tokio::sync::Notify>,
    exec_cwd_reset: Arc<AtomicU64>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_reset_seen = exec_cwd_reset.load(Ordering::Acquire);
        let mut consecutive_cwd_probe_failures = 0u32;
        let mut exec_cwd_disabled = false;

        loop {
            let entry_count = shared
                .instances
                .read()
                .get(&key)
                .map_or(0, |p| p.snap.remote_entries.len());
            let interval = bound_sync_interval_for_entry_count(entry_count);

            let woke_early = tokio::select! {
                () = tokio::time::sleep(interval) => false,
                () = sync_wake.notified() => true,
            };
            if woke_early {
                // Brief settle window so an in-flight shell `cd` or file write finishes before probing.
                tokio::time::sleep(Duration::from_millis(80)).await;
            }

            if !shared.is_active() {
                break;
            }

            let cur_reset = exec_cwd_reset.load(Ordering::Acquire);
            if cur_reset != last_reset_seen {
                last_reset_seen = cur_reset;
                consecutive_cwd_probe_failures = 0;
                exec_cwd_disabled = false;
            }

            let Some((follow_cwd, current_dir, last_followed, nav_seq)) = ({
                let guard = shared.instances.read();
                guard.get(&key).and_then(|pane| {
                    if pane.connect_seq != expected_connect_seq
                        || pane.snap.bound_session_id != Some(session_id)
                    {
                        return None;
                    }
                    Some((
                        pane.snap.follow_terminal_cwd,
                        pane.snap.remote_dir.clone(),
                        pane.last_followed_cwd.clone(),
                        pane.nav_seq,
                    ))
                })
            }) else {
                break;
            };

            if !live.is_connected() {
                continue;
            }
            if key.is_drawer() && !shared.is_drawer_open() {
                continue;
            }

            let is_connected_and_idle = {
                let guard = shared.instances.read();
                guard.get(&key).is_some_and(|pane| {
                    pane.connect_seq == expected_connect_seq
                        && pane.snap.connection.is_connected()
                        && !pane.snap.remote_loading
                })
            };
            if !is_connected_and_idle {
                continue;
            }

            // 1. Live remote shell CWD sync when Follow Terminal CWD is enabled and OSC 7 is absent.
            let mut navigated_this_tick = false;
            if follow_cwd && !exec_cwd_disabled && !shared.is_osc7_authoritative(session_id) {
                if let Ok(Some(probed)) = live.probe_shell_cwd(BOUND_CWD_PROBE_TIMEOUT).await {
                    consecutive_cwd_probe_failures = 0;
                    let norm = normalize_remote_path(&probed);
                    shared.exec_cwd_active_sessions.write().insert(session_id);
                    shared.session_cwds.write().insert(session_id, norm.clone());

                    if norm == current_dir {
                        if last_followed.as_ref() != Some(&(session_id, norm.clone()))
                            && let Some(pane) = shared.instances.write().get_mut(&key)
                            && pane.connect_seq == expected_connect_seq
                            && pane.snap.remote_dir == norm
                        {
                            pane.last_followed_cwd = Some((session_id, norm));
                        }
                    } else if last_followed.as_ref() != Some(&(session_id, norm.clone()))
                        && let Ok(guard) = client.try_lock()
                    {
                        let ls_res =
                            tokio::time::timeout(BOUND_SYNC_LS_TIMEOUT, guard.ls(&norm)).await;
                        drop(guard);
                        if let Ok(Ok(entries)) = ls_res {
                            let committed = {
                                let mut map = shared.instances.write();
                                if let Some(pane) = map.get_mut(&key)
                                    && pane.connect_seq == expected_connect_seq
                                    && pane.nav_seq == nav_seq
                                    && pane.snap.follow_terminal_cwd
                                    && pane.snap.connection.is_connected()
                                {
                                    pane.snap.remote_dir.clone_from(&norm);
                                    pane.snap.remote_entries = entries;
                                    pane.snap.remote_error = None;
                                    pane.snap.selected_remote = None;
                                    pane.snap.pending_delete = None;
                                    pane.last_followed_cwd = Some((session_id, norm));
                                    true
                                } else {
                                    false
                                }
                            };
                            if committed {
                                shared.bump_revision();
                                navigated_this_tick = true;
                            }
                        }
                    }
                } else {
                    consecutive_cwd_probe_failures =
                        consecutive_cwd_probe_failures.saturating_add(1);
                    if consecutive_cwd_probe_failures >= MAX_CONSECUTIVE_CWD_PROBE_FAILURES {
                        exec_cwd_disabled = true;
                        shared.exec_cwd_active_sessions.write().remove(&session_id);
                    }
                }
            }

            if navigated_this_tick {
                continue;
            }

            // 2. Non-flickering live remote directory file-list sync.
            let _ = shared.sync_remote_dir_once(key).await;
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

#[allow(
    clippy::too_many_arguments,
    reason = "upload conflict resolution threads client, instance key, local/remote paths, metadata, cancellation, and shared state"
)]
async fn resolve_upload_target_with_prompt(
    client: &SftpClient,
    key: SftpInstanceKey,
    local_path: &Path,
    remote_path: &str,
    source_info: ConflictTargetInfo,
    cancel: &TransferCancelToken,
    shared: &Arc<SftpSharedState>,
) -> Result<ConflictDecision, SftpError> {
    let default_policy = shared.config().conflict_policy;
    let effective = shared.conflicts.effective_policy(key, default_policy);
    let decision = resolve_remote_conflict(client, effective, source_info, remote_path).await?;
    let ConflictDecision::PromptRequired { source, existing } = decision else {
        return Ok(decision);
    };

    let file_name = local_path.file_name().map_or_else(
        || remote_path.to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let (_cid, rx) = shared.conflicts.request_decision(
        key,
        TransferDirection::Upload,
        file_name,
        local_path.display().to_string(),
        remote_path.to_string(),
        source,
        existing,
    );
    shared.bump_revision();

    let resolution = rx.await.map_err(|_| SftpError::Cancelled)?;
    if cancel.is_cancelled() {
        return Err(SftpError::Cancelled);
    }
    match resolution {
        ConflictResolution::Cancel => Err(SftpError::Cancelled),
        ConflictResolution::Apply(chosen_policy) => {
            resolve_remote_conflict(client, chosen_policy, source_info, remote_path).await
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "download conflict resolution threads instance key, remote/local paths, metadata, cancellation, and shared state"
)]
async fn resolve_download_target_with_prompt(
    key: SftpInstanceKey,
    remote_path: &str,
    local_path: &Path,
    source_info: ConflictTargetInfo,
    cancel: &TransferCancelToken,
    shared: &Arc<SftpSharedState>,
) -> Result<ConflictDecision, SftpError> {
    let default_policy = shared.config().conflict_policy;
    let effective = shared.conflicts.effective_policy(key, default_policy);
    let decision = resolve_local_conflict(effective, source_info, local_path)?;
    let ConflictDecision::PromptRequired { source, existing } = decision else {
        return Ok(decision);
    };

    let file_name = remote_path
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(remote_path)
        .to_string();
    let (_cid, rx) = shared.conflicts.request_decision(
        key,
        TransferDirection::Download,
        file_name,
        remote_path.to_string(),
        local_path.display().to_string(),
        source,
        existing,
    );
    shared.bump_revision();

    let resolution = rx.await.map_err(|_| SftpError::Cancelled)?;
    if cancel.is_cancelled() {
        return Err(SftpError::Cancelled);
    }
    match resolution {
        ConflictResolution::Cancel => Err(SftpError::Cancelled),
        ConflictResolution::Apply(chosen_policy) => {
            resolve_local_conflict(chosen_policy, source_info, local_path)
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "recursive upload worker threads client, instance key, local/remote roots, cancellation, shared state, and transfer id"
)]
async fn upload_path_recursive(
    client: &Arc<tokio::sync::Mutex<SftpClient>>,
    key: SftpInstanceKey,
    local_root: &Path,
    remote_root: &str,
    cancel: &TransferCancelToken,
    shared: &Arc<SftpSharedState>,
    tid: TransferId,
) -> Result<TransferOutcome, SftpError> {
    const MAX_UPLOAD_DEPTH: usize = 64;

    let root_sym_meta = tokio::fs::symlink_metadata(local_root).await?;
    let meta = if root_sym_meta.file_type().is_symlink() {
        tokio::fs::metadata(local_root).await?
    } else {
        root_sym_meta
    };
    if !meta.is_dir() {
        let source_info = ConflictTargetInfo::from_local_metadata(&meta);
        let guard = client.lock().await;
        let target_remote = match resolve_upload_target_with_prompt(
            &guard,
            key,
            local_root,
            remote_root,
            source_info,
            cancel,
            shared,
        )
        .await?
        {
            ConflictDecision::Skip => return Ok(TransferOutcome::Skipped),
            ConflictDecision::Proceed | ConflictDecision::PromptRequired { .. } => {
                remote_root.to_string()
            }
            ConflictDecision::RenameTo(renamed) => {
                let new_label = renamed
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                shared
                    .transfers
                    .update_target_paths(tid, None, Some(renamed.clone()), new_label);
                renamed
            }
        };
        let res = guard
            .upload_file_resumable(local_root, &target_remote, Some(0), cancel, |p| {
                shared.transfers.update_progress(tid, &p);
                shared.bump_revision();
            })
            .await?;
        return Ok(TransferOutcome::Transferred(res.total_bytes));
    }

    // Iterative directory walk with symlink-loop and depth protection.
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    if let Ok(canon) = std::fs::canonicalize(local_root) {
        visited_dirs.insert(canon);
    }
    let mut dirs_to_visit: Vec<(PathBuf, String, usize)> =
        vec![(local_root.to_path_buf(), remote_root.to_string(), 0)];
    let mut files_to_upload: Vec<(PathBuf, String, ConflictTargetInfo)> = Vec::new();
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
                files_to_upload.push((
                    child_local,
                    child_remote,
                    ConflictTargetInfo::from_local_metadata(&cmeta),
                ));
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
    for (idx, (lpath, rpath, src_info)) in files_to_upload.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let target_remote = match resolve_upload_target_with_prompt(
            &guard, key, lpath, rpath, *src_info, cancel, shared,
        )
        .await?
        {
            ConflictDecision::Skip => continue,
            ConflictDecision::Proceed | ConflictDecision::PromptRequired { .. } => rpath.clone(),
            ConflictDecision::RenameTo(renamed) => renamed,
        };
        let base = cumulative;
        let res = guard
            .upload_file_resumable(lpath, &target_remote, Some(0), cancel, |p| {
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
        cumulative += res.total_bytes;
    }
    Ok(TransferOutcome::Transferred(cumulative))
}

#[allow(
    clippy::too_many_arguments,
    reason = "recursive download worker threads client, instance key, directory entry, destination, cancellation, shared state, and transfer id"
)]
async fn download_entry_recursive(
    client: &Arc<tokio::sync::Mutex<SftpClient>>,
    key: SftpInstanceKey,
    entry: &SftpDirEntry,
    local_dest: &Path,
    cancel: &TransferCancelToken,
    shared: &Arc<SftpSharedState>,
    tid: TransferId,
) -> Result<TransferOutcome, SftpError> {
    if !entry.metadata.is_dir() {
        let source_info = ConflictTargetInfo::from_sftp_metadata(&entry.metadata);
        let target_local = match resolve_download_target_with_prompt(
            key,
            &entry.path,
            local_dest,
            source_info,
            cancel,
            shared,
        )
        .await?
        {
            ConflictDecision::Skip => return Ok(TransferOutcome::Skipped),
            ConflictDecision::Proceed | ConflictDecision::PromptRequired { .. } => {
                local_dest.to_path_buf()
            }
            ConflictDecision::RenameTo(renamed) => {
                let path = PathBuf::from(&renamed);
                let new_label = path.file_name().map(|n| n.to_string_lossy().into_owned());
                shared
                    .transfers
                    .update_target_paths(tid, Some(path.clone()), None, new_label);
                path
            }
        };
        let guard = client.lock().await;
        let res = guard
            .download_file_resumable(&entry.path, &target_local, Some(0), cancel, |p| {
                shared.transfers.update_progress(tid, &p);
                shared.bump_revision();
            })
            .await?;
        return Ok(TransferOutcome::Transferred(res.total_bytes));
    }

    let guard = client.lock().await;
    let mut dirs_stack: Vec<(String, PathBuf)> =
        vec![(entry.path.clone(), local_dest.to_path_buf())];
    let mut files_to_dl: Vec<(String, PathBuf, ConflictTargetInfo)> = Vec::new();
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
                files_to_dl.push((
                    child.path,
                    child_local,
                    ConflictTargetInfo::from_sftp_metadata(&child.metadata),
                ));
            }
        }
    }

    let total_files = files_to_dl.len().max(1);
    let mut cumulative = 0u64;
    for (idx, (rpath, lpath, src_info)) in files_to_dl.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let target_local =
            match resolve_download_target_with_prompt(key, rpath, lpath, *src_info, cancel, shared)
                .await?
            {
                ConflictDecision::Skip => continue,
                ConflictDecision::Proceed | ConflictDecision::PromptRequired { .. } => {
                    lpath.clone()
                }
                ConflictDecision::RenameTo(renamed) => PathBuf::from(renamed),
            };
        let base = cumulative;
        let res = guard
            .download_file_resumable(rpath, &target_local, Some(0), cancel, |p| {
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
        cumulative += res.total_bytes;
    }
    Ok(TransferOutcome::Transferred(cumulative))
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
