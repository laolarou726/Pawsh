//! State types, configuration, snapshots, pane runtime structures, and UI messages for `pawsh.sftp`.

use crate::archive_ui::SftpOperationDialog;
use crate::bookmarks::HostBookmark;
use crate::bookmarks::bookmarks_for_host;
use crate::compare::FolderCompareModalState;
use crate::conflict::ConflictPromptId;
use crate::i18n::SftpKey;
use crate::preview::RemotePreviewState;
use crate::selection::{
    SelectionModifiers, SftpPaneFocus, is_selectable_local_entry, is_selectable_remote_entry,
    prune_selection,
};
use crate::transfers::DEFAULT_MAX_PARALLEL_TRANSFERS;
use crate::transfers::MAX_MAX_PARALLEL_TRANSFERS;
use crate::transfers::MIN_MAX_PARALLEL_TRANSFERS;
use crate::transfers::TransferId;
use crate::transfers::normalize_remote_path;
use parking_lot::Mutex as SyncMutex;
use pawsh_core::SessionId;
use pawsh_ssh::ArchiveFormat;
use pawsh_ssh::PlannedSyncAction;
use pawsh_ssh::RemoteFileEditSession;
use pawsh_ssh::RemoteSearchMatch;
use pawsh_ssh::RemoteSearchPattern;
use pawsh_ssh::RemoteSearchReport;
use pawsh_ssh::SftpBinding;
use pawsh_ssh::SftpClient;
use pawsh_ssh::SftpDirEntry;
use pawsh_ssh::SftpFileKind;
use pawsh_ssh::SshProfile;
use pawsh_ssh::SyncDirection;
use pawsh_ssh::TransferCancelToken;
use pawsh_ssh::TransferConflictPolicy;
use pawsh_ssh::sftp::DEFAULT_SFTP_REQUEST_TIMEOUT_SECS;
use pawsh_ssh::sftp::MAX_SFTP_REQUEST_TIMEOUT_SECS;
use pawsh_ssh::sftp::MIN_SFTP_REQUEST_TIMEOUT_SECS;
use pawsh_ui::TextEditState;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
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
    /// Per-request SFTP RPC timeout in seconds (default: 30s, range: 5–300s).
    pub request_timeout_secs: u64,
    /// Maximum concurrent parallel transfers (`1..=8`, default `3`).
    pub max_parallel_transfers: usize,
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
            request_timeout_secs: DEFAULT_SFTP_REQUEST_TIMEOUT_SECS,
            max_parallel_transfers: DEFAULT_MAX_PARALLEL_TRANSFERS,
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
        self.request_timeout_secs = self
            .request_timeout_secs
            .clamp(MIN_SFTP_REQUEST_TIMEOUT_SECS, MAX_SFTP_REQUEST_TIMEOUT_SECS);
        self.max_parallel_transfers = self
            .max_parallel_transfers
            .clamp(MIN_MAX_PARALLEL_TRANSFERS, MAX_MAX_PARALLEL_TRANSFERS);
        self
    }

    /// Returns the configured per-request SFTP timeout as a [`Duration`].
    pub fn request_timeout(&self) -> Duration {
        Duration::from_secs(
            self.request_timeout_secs
                .clamp(MIN_SFTP_REQUEST_TIMEOUT_SECS, MAX_SFTP_REQUEST_TIMEOUT_SECS),
        )
    }

    /// Returns `true` when all preference controls exposed in the SFTP Settings tab match defaults.
    pub fn matches_default_preferences(&self) -> bool {
        let def = Self::default();
        self.request_timeout_secs == def.request_timeout_secs
            && self.max_parallel_transfers == def.max_parallel_transfers
            && self.conflict_policy == def.conflict_policy
            && self.follow_active_ssh == def.follow_active_ssh
            && self.follow_terminal_cwd == def.follow_terminal_cwd
            && self.show_hidden == def.show_hidden
            && self.auto_upload_edited_files == def.auto_upload_edited_files
    }

    /// Computes the initial local path without performing blocking filesystem metadata syscalls
    /// on the GPUI UI thread (path validity is checked asynchronously by `read_local_dir_async`).
    pub fn initial_local_dir(&self) -> PathBuf {
        let raw = self
            .default_local_dir
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(dirs::home_dir)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        crate::local_fs::normalize_local_path_buf(raw)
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

/// Open right-click context menu anchor for a file-browser pane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SftpContextMenuState {
    pub pane: SftpPaneFocus,
    pub anchor_x: f32,
    pub anchor_y: f32,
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
    pub local_showing_drives: bool,
    pub local_drives: Vec<PathBuf>,
    pub local_entries: Vec<LocalEntry>,
    pub local_loading: bool,
    pub local_error: Option<String>,
    pub selected_local: Option<PathBuf>,
    pub selected_locals: HashSet<PathBuf>,
    pub local_selection_anchor: Option<PathBuf>,
    pub remote_dir: String,
    pub remote_home: String,
    pub remote_entries: Vec<SftpDirEntry>,
    pub remote_loading: bool,
    pub remote_error: Option<String>,
    pub selected_remote: Option<String>,
    pub selected_remotes: HashSet<String>,
    pub remote_selection_anchor: Option<String>,
    pub active_pane: SftpPaneFocus,
    pub context_menu: Option<SftpContextMenuState>,
    pub search_query: String,
    pub sort_column: SortColumn,
    pub sort_ascending: bool,
    pub show_hidden: bool,
    pub quick_connect_draft: String,
    pub active_input: SftpActiveInput,
    pub input_buffer: String,
    pub input_edit: TextEditState,
    pub pending_delete: Vec<SftpDirEntry>,
    pub status_banner: Option<(bool, String)>,
    pub remote_search: RemoteSearchState,
    pub bookmarks: Vec<HostBookmark>,
    pub active_edits: Vec<ActiveRemoteEditSnapshot>,
    pub preview: Option<RemotePreviewState>,
    pub compare: Option<FolderCompareModalState>,
    pub operation_dialog: Option<SftpOperationDialog>,
    pub drag_out: DragOutState,
}

impl SftpInstanceSnapshot {
    /// Returns filtered and sorted indices into `self.remote_entries` respecting `show_hidden`,
    /// `search_query`, `sort_column`, and `sort_ascending` (directories always grouped first).
    pub fn visible_remote_indices(&self) -> Vec<usize> {
        let q = self.search_query.trim().to_ascii_lowercase();
        let mut indices: Vec<usize> = self
            .remote_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.show_hidden || !e.name.starts_with('.'))
            .filter(|(_, e)| q.is_empty() || e.name.to_ascii_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect();

        let col = self.sort_column;
        let asc = self.sort_ascending;
        let entries = &self.remote_entries;
        indices.sort_by(|&ai, &bi| {
            let a = &entries[ai];
            let b = &entries[bi];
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
        indices
    }

    /// Returns filtered and sorted remote entries respecting `show_hidden`, `search_query`,
    /// `sort_column`, and `sort_ascending` (directories always grouped first).
    pub fn visible_remote_entries(&self) -> Vec<&SftpDirEntry> {
        self.visible_remote_indices()
            .into_iter()
            .map(|i| &self.remote_entries[i])
            .collect()
    }

    /// Returns filtered and sorted indices into `self.local_entries` respecting `show_hidden`,
    /// `search_query`, `sort_column`, and `sort_ascending` (directories always grouped first).
    pub fn visible_local_indices(&self) -> Vec<usize> {
        let q = self.search_query.trim().to_ascii_lowercase();
        let mut indices: Vec<usize> = self
            .local_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.show_hidden || !e.name.starts_with('.'))
            .filter(|(_, e)| q.is_empty() || e.name.to_ascii_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect();

        let col = self.sort_column;
        let asc = self.sort_ascending;
        let entries = &self.local_entries;
        indices.sort_by(|&ai, &bi| {
            let a = &entries[ai];
            let b = &entries[bi];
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
        indices
    }

    /// Returns filtered and sorted local entries respecting `show_hidden`, `search_query`,
    /// `sort_column`, and `sort_ascending` (directories always grouped first).
    pub fn visible_local_entries(&self) -> Vec<&LocalEntry> {
        self.visible_local_indices()
            .into_iter()
            .map(|i| &self.local_entries[i])
            .collect()
    }

    pub fn selected_remote_entry(&self) -> Option<&SftpDirEntry> {
        let sel = self.selected_remote.as_deref()?;
        self.remote_entries
            .iter()
            .find(|e| e.path == sel && is_selectable_remote_entry(&e.name, &e.path))
    }

    /// Returns `true` when `path` is currently part of the remote pane selection.
    #[inline]
    pub fn is_remote_selected(&self, path: &str) -> bool {
        self.selected_remotes.contains(path) || self.selected_remote.as_deref() == Some(path)
    }

    /// Returns `true` when `path` is currently part of the local pane selection.
    #[inline]
    pub fn is_local_selected(&self, path: &Path) -> bool {
        self.selected_locals.contains(path) || self.selected_local.as_deref() == Some(path)
    }

    /// Ordered visible remote paths eligible for multi-selection (excludes `.`, `..`, `/`).
    pub fn visible_selectable_remote_paths(&self) -> Vec<String> {
        self.visible_remote_entries()
            .into_iter()
            .filter(|e| is_selectable_remote_entry(&e.name, &e.path))
            .map(|e| e.path.clone())
            .collect()
    }

    /// Ordered visible local paths eligible for multi-selection (excludes `.`, `..`, drives view).
    pub fn visible_selectable_local_paths(&self) -> Vec<PathBuf> {
        if self.local_showing_drives {
            return Vec::new();
        }
        self.visible_local_entries()
            .into_iter()
            .filter(|e| is_selectable_local_entry(&e.name, &e.path))
            .map(|e| e.path.clone())
            .collect()
    }

    /// Returns all currently selected selectable remote entries in visible display order.
    pub fn selected_remote_entries(&self) -> Vec<&SftpDirEntry> {
        let visible: Vec<&SftpDirEntry> = self
            .visible_remote_entries()
            .into_iter()
            .filter(|e| {
                is_selectable_remote_entry(&e.name, &e.path) && self.is_remote_selected(&e.path)
            })
            .collect();
        if !visible.is_empty() {
            return visible;
        }
        if self.selected_remotes.is_empty() {
            return self.selected_remote_entry().into_iter().collect();
        }
        Vec::new()
    }

    /// Number of currently selected selectable remote entries.
    #[inline]
    pub fn selected_remote_count(&self) -> usize {
        self.selected_remote_entries().len()
    }

    /// Returns all currently selected selectable local entries in visible display order.
    pub fn selected_local_entries(&self) -> Vec<&LocalEntry> {
        if self.local_showing_drives {
            return Vec::new();
        }
        self.visible_local_entries()
            .into_iter()
            .filter(|e| {
                is_selectable_local_entry(&e.name, &e.path) && self.is_local_selected(&e.path)
            })
            .collect()
    }

    /// Returns all currently selected local paths (falls back to `selected_local` when mutated directly).
    pub fn selected_local_paths(&self) -> Vec<PathBuf> {
        if self.local_showing_drives {
            return Vec::new();
        }
        let visible: Vec<PathBuf> = self
            .selected_local_entries()
            .into_iter()
            .map(|e| e.path.clone())
            .collect();
        if !visible.is_empty() {
            return visible;
        }
        if self.selected_locals.is_empty() {
            return self.selected_local.iter().cloned().collect();
        }
        Vec::new()
    }

    /// Number of currently selected selectable local entries.
    #[inline]
    pub fn selected_local_count(&self) -> usize {
        self.selected_local_paths().len()
    }

    pub fn current_dir_bookmark(&self) -> Option<&HostBookmark> {
        let norm = normalize_remote_path(&self.remote_dir);
        self.bookmarks.iter().find(|bm| bm.path == norm)
    }
}

/// Lock-free checkout slot for an active [`RemoteFileEditSession`] so neither local file hashing
/// nor remote SFTP uploads ever hold a mutex across `.await`, and session temp-file cleanup never
/// blocks the GPUI UI thread.
pub(super) struct RemoteEditSlot {
    session: SyncMutex<Option<RemoteFileEditSession>>,
    closed: AtomicBool,
}

impl RemoteEditSlot {
    pub(super) fn new(session: RemoteFileEditSession) -> Self {
        Self {
            session: SyncMutex::new(Some(session)),
            closed: AtomicBool::new(false),
        }
    }

    pub(super) fn checkout(&self) -> Option<RemoteFileEditSession> {
        if self.closed.load(Ordering::Acquire) {
            return None;
        }
        self.session.lock().take()
    }

    pub(super) fn checkin(&self, session: RemoteFileEditSession) -> Option<RemoteFileEditSession> {
        let mut guard = self.session.lock();
        if self.closed.load(Ordering::Acquire) {
            Some(session)
        } else {
            *guard = Some(session);
            None
        }
    }

    pub(super) fn close_and_take(&self) -> Option<RemoteFileEditSession> {
        self.closed.store(true, Ordering::Release);
        self.session.lock().take()
    }
}

pub(super) struct ActiveRemoteEditRuntime {
    pub(super) snapshot: ActiveRemoteEditSnapshot,
    pub(super) slot: Arc<RemoteEditSlot>,
    pub(super) cancel: TransferCancelToken,
    pub(super) watcher: Option<JoinHandle<()>>,
}

impl ActiveRemoteEditRuntime {
    pub(super) fn stop_watcher(&mut self) {
        self.cancel.cancel();
        if let Some(h) = self.watcher.take() {
            h.abort();
        }
    }
}

pub(crate) struct SftpSessionPane {
    pub(crate) snap: SftpInstanceSnapshot,
    pub(crate) client: Option<Arc<SftpClient>>,
    pub(super) epoch_watcher: Option<JoinHandle<()>>,
    pub(super) bound_sync_watcher: Option<JoinHandle<()>>,
    pub(super) sync_wake: Arc<tokio::sync::Notify>,
    pub(super) sync_in_flight: Arc<AtomicBool>,
    pub(super) exec_cwd_reset: Arc<AtomicU64>,
    pub(super) connect_seq: u64,
    pub(super) nav_seq: u64,
    pub(super) local_nav_seq: u64,
    pub(super) search_cancel: Option<TransferCancelToken>,
    pub(crate) compare_cancel: Option<TransferCancelToken>,
    pub(super) remote_edits: Vec<ActiveRemoteEditRuntime>,
    pub(crate) local_loaded_once: bool,
    /// Suppresses automatic re-attachment for this SSH session after an explicit Disconnect
    /// or an attach failure, until the user manually reconnects or switches to another session.
    pub(super) auto_attach_suppressed_for: Option<SessionId>,
    /// Guards against redundant directory fetches when the same terminal CWD fires repeatedly.
    pub(super) last_followed_cwd: Option<(SessionId, String)>,
}

impl SftpSessionPane {
    pub(crate) fn new(key: SftpInstanceKey, cfg: &SftpConfig) -> Self {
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
                local_showing_drives: false,
                local_drives: Vec::new(),
                local_entries: Vec::new(),
                local_loading: false,
                local_error: None,
                selected_local: None,
                selected_locals: HashSet::new(),
                local_selection_anchor: None,
                remote_dir: "/".to_string(),
                remote_home: "/".to_string(),
                remote_entries: Vec::new(),
                remote_loading: false,
                remote_error: None,
                selected_remote: None,
                selected_remotes: HashSet::new(),
                remote_selection_anchor: None,
                active_pane: SftpPaneFocus::Remote,
                context_menu: None,
                search_query: String::new(),
                sort_column: cfg.sort_column,
                sort_ascending: cfg.sort_ascending,
                show_hidden: cfg.show_hidden,
                quick_connect_draft: String::new(),
                active_input: SftpActiveInput::None,
                input_buffer: String::new(),
                input_edit: TextEditState::default(),
                pending_delete: Vec::new(),
                status_banner: None,
                remote_search: RemoteSearchState::default(),
                bookmarks: Vec::new(),
                active_edits: Vec::new(),
                preview: None,
                compare: None,
                operation_dialog: None,
                drag_out: DragOutState::default(),
            },
            client: None,
            epoch_watcher: None,
            bound_sync_watcher: None,
            sync_wake: Arc::new(tokio::sync::Notify::new()),
            sync_in_flight: Arc::new(AtomicBool::new(false)),
            exec_cwd_reset: Arc::new(AtomicU64::new(0)),
            connect_seq: 0,
            nav_seq: 0,
            local_nav_seq: 0,
            search_cancel: None,
            compare_cancel: None,
            remote_edits: Vec::new(),
            local_loaded_once: false,
            auto_attach_suppressed_for: None,
            last_followed_cwd: None,
        }
    }

    pub(super) fn abort_watcher(&mut self) {
        if let Some(h) = self.epoch_watcher.take() {
            h.abort();
        }
        if let Some(h) = self.bound_sync_watcher.take() {
            h.abort();
        }
    }

    pub(super) fn cancel_search(&mut self) {
        if let Some(tok) = self.search_cancel.take() {
            tok.cancel();
        }
        self.snap.remote_search.searching = false;
    }

    pub(crate) fn cancel_compare(&mut self) {
        if let Some(tok) = self.compare_cancel.take() {
            tok.cancel();
        }
        if let Some(ref mut cmp) = self.snap.compare {
            cmp.scanning = false;
        }
    }

    pub(super) fn cleanup_all_remote_edits(&mut self) -> Vec<RemoteFileEditSession> {
        let mut sessions = Vec::with_capacity(self.remote_edits.len());
        for mut edit in self.remote_edits.drain(..) {
            edit.stop_watcher();
            if let Some(sess) = edit.slot.close_and_take() {
                sessions.push(sess);
            }
        }
        self.snap.active_edits.clear();
        sessions
    }

    pub(super) fn take_preview_temp_files(&mut self) -> Option<(PathBuf, PathBuf)> {
        self.snap
            .preview
            .take()
            .and_then(|prev| prev.temp_file_paths())
    }

    pub(super) fn sync_active_edit_snapshots(&mut self) {
        self.snap.active_edits = self
            .remote_edits
            .iter()
            .map(|e| e.snapshot.clone())
            .collect();
    }

    pub(crate) fn clear_remote_selection(&mut self) {
        self.snap.selected_remote = None;
        self.snap.selected_remotes.clear();
        self.snap.remote_selection_anchor = None;
    }

    pub(crate) fn clear_local_selection(&mut self) {
        self.snap.selected_local = None;
        self.snap.selected_locals.clear();
        self.snap.local_selection_anchor = None;
    }

    pub(crate) fn clear_pending_delete(&mut self) {
        self.snap.pending_delete.clear();
    }

    pub(crate) fn close_context_menu(&mut self) {
        self.snap.context_menu = None;
    }

    pub(crate) fn prune_remote_selection(&mut self) {
        let ordered = self.snap.visible_selectable_remote_paths();
        let valid: HashSet<String> = self
            .snap
            .remote_entries
            .iter()
            .filter(|e| is_selectable_remote_entry(&e.name, &e.path))
            .map(|e| e.path.clone())
            .collect();
        prune_selection(
            &valid,
            &ordered,
            &mut self.snap.selected_remotes,
            &mut self.snap.selected_remote,
            &mut self.snap.remote_selection_anchor,
        );
        self.snap
            .pending_delete
            .retain(|entry| valid.contains(&entry.path));
    }

    pub(crate) fn prune_local_selection(&mut self) {
        if self.snap.local_showing_drives {
            self.clear_local_selection();
            return;
        }
        let ordered = self.snap.visible_selectable_local_paths();
        let valid: HashSet<PathBuf> = self
            .snap
            .local_entries
            .iter()
            .filter(|e| is_selectable_local_entry(&e.name, &e.path))
            .map(|e| e.path.clone())
            .collect();
        prune_selection(
            &valid,
            &ordered,
            &mut self.snap.selected_locals,
            &mut self.snap.selected_local,
            &mut self.snap.local_selection_anchor,
        );
    }

    pub(super) fn sync_bookmarks(&mut self, cfg: &SftpConfig) {
        if let Some(label) = self.snap.connection.label() {
            self.snap.bookmarks = bookmarks_for_host(&cfg.bookmarks, label).to_vec();
        } else {
            self.snap.bookmarks.clear();
        }
    }

    pub(super) fn sync_input_buffer(&mut self) {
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
    SetInputText {
        key: SftpInstanceKey,
        text: String,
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
    ClickRemoteRow {
        key: SftpInstanceKey,
        path: String,
        modifiers: SelectionModifiers,
    },
    SelectAllRemote(SftpInstanceKey),
    ClearRemoteSelection(SftpInstanceKey),
    SetRemoteSelection {
        key: SftpInstanceKey,
        paths: Vec<String>,
        primary: Option<String>,
        anchor: Option<String>,
    },
    RefreshLocal(SftpInstanceKey),
    NavigateLocal {
        key: SftpInstanceKey,
        path: PathBuf,
    },
    LocalUp(SftpInstanceKey),
    LocalDrivesRoot(SftpInstanceKey),
    LocalHome(SftpInstanceKey),
    SelectLocal {
        key: SftpInstanceKey,
        path: PathBuf,
    },
    ClickLocalRow {
        key: SftpInstanceKey,
        path: PathBuf,
        modifiers: SelectionModifiers,
    },
    SelectAllLocal(SftpInstanceKey),
    ClearLocalSelection(SftpInstanceKey),
    SetLocalSelection {
        key: SftpInstanceKey,
        paths: Vec<PathBuf>,
        primary: Option<PathBuf>,
        anchor: Option<PathBuf>,
    },
    OpenRemoteContextMenu {
        key: SftpInstanceKey,
        target_path: Option<String>,
        anchor_x: f32,
        anchor_y: f32,
    },
    OpenLocalContextMenu {
        key: SftpInstanceKey,
        target_path: Option<PathBuf>,
        anchor_x: f32,
        anchor_y: f32,
    },
    CloseContextMenu(SftpInstanceKey),
    FocusBrowserPane {
        key: SftpInstanceKey,
        pane: SftpPaneFocus,
    },
    ClearBrowserFocus(SftpInstanceKey),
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
    RequestDeleteSelected(SftpInstanceKey),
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
    // Preferences -> SFTP Settings Tab
    SetRequestTimeoutSecs(u64),
    SetMaxParallelTransfers(usize),
    SetConflictPolicy(TransferConflictPolicy),
    SetAutoUploadEditedFiles(bool),
    SetShowHiddenGlobal(bool),
    SetFollowActiveSshGlobal(bool),
    SetFollowTerminalCwdGlobal(bool),
    ResetSettingsDefaults,
    // P4.2: Queue/History tabs, Folder Compare & Sync, Server-Side Ops Dialogs
    SetQueueTabHistory(bool),
    ClearTransferHistory,
    RetryTransferHistory {
        key: SftpInstanceKey,
        entry_id: u64,
    },
    OpenFolderCompare(SftpInstanceKey),
    CloseFolderCompare(SftpInstanceKey),
    RunFolderCompare(SftpInstanceKey),
    CancelFolderCompare(SftpInstanceKey),
    SetCompareDirection {
        key: SftpInstanceKey,
        direction: SyncDirection,
    },
    ToggleCompareHash(SftpInstanceKey),
    ToggleCompareHidden(SftpInstanceKey),
    ToggleCompareEntry {
        key: SftpInstanceKey,
        relative_path: String,
    },
    ResolveCompareEntry {
        key: SftpInstanceKey,
        relative_path: String,
        action: PlannedSyncAction,
    },
    CompareSelectAll {
        key: SftpInstanceKey,
        selected: bool,
    },
    ExecuteFolderCompare(SftpInstanceKey),
    OpenSymlinkDialog(SftpInstanceKey),
    OpenChownDialog {
        key: SftpInstanceKey,
        entry: SftpDirEntry,
    },
    OpenCopyDialog {
        key: SftpInstanceKey,
        entry: SftpDirEntry,
    },
    OpenArchiveDialog {
        key: SftpInstanceKey,
        entry: SftpDirEntry,
    },
    OpenExtractDialog {
        key: SftpInstanceKey,
        entry: SftpDirEntry,
    },
    SetArchiveDialogFormat {
        key: SftpInstanceKey,
        format: ArchiveFormat,
    },
    SetOperationDialogSelection {
        key: SftpInstanceKey,
        field: u8,
        anchor: Option<usize>,
        cursor: usize,
    },
    SubmitOperationDialog(SftpInstanceKey),
    CloseOperationDialog(SftpInstanceKey),
}

/// Text edit operation for an active inline input field.
#[derive(Clone, Debug)]
pub enum InputEditOp {
    Insert(String),
    Backspace,
    Clear,
}
