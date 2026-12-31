//! State, configuration, local/remote session awareness, scoped query engine, and safe
//! command insertion / guarded execution action builders for `pawsh.history`.

use parking_lot::{Mutex, RwLock};
use pawsh_config::{HistorySettings, SidePanelDock};
use pawsh_core::{
    HistoryDateFilter, HistoryFilter, HistoryMatch, HistoryPrivacyPolicy, HistoryRecord,
    HistoryService, SessionId, SessionNotice, SessionTarget,
};
use pawsh_plugin_api::{
    AsyncRuntimeService, HostAction, RemoteCommandRunner, ServiceRegistry, SettingsSnapshotProvider,
};
use pawsh_ui::{TextEditState, WorkspaceRenderView};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use tokio::sync::Notify;

/// Default maximum visible rows in the History side panel list.
pub const DEFAULT_MAX_VISIBLE_ROWS: usize = 150;
/// Minimum configurable visible rows.
pub const MIN_VISIBLE_ROWS: usize = 25;
/// Maximum configurable visible rows.
pub const MAX_VISIBLE_ROWS: usize = 1_000;
/// Default side-panel width in logical pixels.
pub const DEFAULT_PANEL_WIDTH_PX: f32 = 328.0;
/// Minimum side-panel width in logical pixels.
pub const MIN_PANEL_WIDTH_PX: f32 = 240.0;
/// Maximum side-panel width in logical pixels.
pub const MAX_PANEL_WIDTH_PX: f32 = 520.0;

/// Scope filter active in the History side panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryScopeFilter {
    #[default]
    All,
    Local,
    Remote,
    ThisHost,
    ThisCwd,
    FailedOnly,
}

impl HistoryScopeFilter {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Local,
        Self::Remote,
        Self::ThisHost,
        Self::ThisCwd,
        Self::FailedOnly,
    ];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Local => 1,
            Self::Remote => 2,
            Self::ThisHost => 3,
            Self::ThisCwd => 4,
            Self::FailedOnly => 5,
        }
    }

    #[inline]
    pub const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Local,
            2 => Self::Remote,
            3 => Self::ThisHost,
            4 => Self::ThisCwd,
            5 => Self::FailedOnly,
            _ => Self::All,
        }
    }
}

const fn default_dock_right() -> SidePanelDock {
    SidePanelDock::Right
}

const fn default_max_visible_rows() -> usize {
    DEFAULT_MAX_VISIBLE_ROWS
}

const fn default_allow_remote_fetch() -> bool {
    true
}

const fn default_panel_width_px() -> f32 {
    DEFAULT_PANEL_WIDTH_PX
}

/// Persisted plugin configuration stored under `[plugins.settings."pawsh.history"]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryPanelConfig {
    /// Preferred default dock edge (`Right` by default; user can switch Left/Right live).
    #[serde(default = "default_dock_right")]
    pub default_dock: SidePanelDock,
    /// Initial scope filter selected when activating/opening the panel.
    #[serde(default)]
    pub default_scope: HistoryScopeFilter,
    /// Maximum history entries rendered in the side panel list (`25..=1000`).
    #[serde(default = "default_max_visible_rows")]
    pub max_visible_rows: usize,
    /// Enables bounded, read-only on-demand remote SSH shell history import.
    #[serde(default = "default_allow_remote_fetch")]
    pub allow_remote_fetch: bool,
    /// Logical width of the docked panel (`240..=520`).
    #[serde(default = "default_panel_width_px")]
    pub panel_width_px: f32,
}

impl Default for HistoryPanelConfig {
    fn default() -> Self {
        Self {
            default_dock: SidePanelDock::Right,
            default_scope: HistoryScopeFilter::All,
            max_visible_rows: DEFAULT_MAX_VISIBLE_ROWS,
            allow_remote_fetch: true,
            panel_width_px: DEFAULT_PANEL_WIDTH_PX,
        }
    }
}

impl HistoryPanelConfig {
    #[must_use]
    pub fn clamped(&self) -> Self {
        let width = if self.panel_width_px.is_finite() {
            self.panel_width_px
                .clamp(MIN_PANEL_WIDTH_PX, MAX_PANEL_WIDTH_PX)
        } else {
            DEFAULT_PANEL_WIDTH_PX
        };
        Self {
            default_dock: self.default_dock,
            default_scope: self.default_scope,
            max_visible_rows: self
                .max_visible_rows
                .clamp(MIN_VISIBLE_ROWS, MAX_VISIBLE_ROWS),
            allow_remote_fetch: self.allow_remote_fetch,
            panel_width_px: width,
        }
    }

    #[must_use]
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        let Some(val) = raw else {
            return Self::default();
        };
        val.clone()
            .try_into::<Self>()
            .map_or_default(|c| c.clamped())
    }

    #[must_use]
    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self.clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }
}

/// Metadata tracked per live terminal session via `HostEvent`s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackedSessionMeta {
    pub session_id: SessionId,
    pub target: SessionTarget,
    pub title: String,
    pub cwd: Option<String>,
    pub is_local: bool,
    pub host_label: String,
    pub transport_id: String,
}

impl TrackedSessionMeta {
    #[must_use]
    pub fn from_target(session_id: SessionId, target: SessionTarget) -> Self {
        let is_local = target.is_local();
        let host_label = host_label_for_target(&target);
        let title = target.display_label();
        let transport_id = target.transport_id.clone();
        Self {
            session_id,
            target,
            title,
            cwd: None,
            is_local,
            host_label,
            transport_id,
        }
    }
}

/// Snapshot of the currently focused terminal session used to drive scope chips,
/// remote fetch availability, and Insert/Run targets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveSessionContext {
    pub session_id: Option<SessionId>,
    pub is_local: bool,
    pub is_remote: bool,
    pub host_label: Option<String>,
    pub transport_id: Option<String>,
    pub shell_name: Option<String>,
    pub cwd: Option<String>,
    pub can_fetch_remote: bool,
}

impl ActiveSessionContext {
    /// Resolves active session metadata from `view` plus tracked `HostEvent` metadata.
    #[must_use]
    pub fn resolve(
        view: &WorkspaceRenderView<'_>,
        tracked: &HashMap<SessionId, TrackedSessionMeta>,
        allow_remote_fetch: bool,
    ) -> Self {
        let Some(active) = view.active_session else {
            return Self::default();
        };
        let sid = active.id;
        let tracked_meta = tracked.get(&sid);
        let is_local = active.target.is_local();
        let is_remote = !is_local;
        let host_label = Some(host_label_for_target(&active.target));
        let transport_id = Some(active.target.transport_id.clone());
        let shell_name = view
            .active_cursor
            .and_then(|c| c.shell_program.as_deref())
            .map(normalize_shell_name)
            .filter(|s| !s.is_empty());
        let cwd = view
            .active_cursor
            .and_then(|c| c.cwd.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| tracked_meta.and_then(|m| m.cwd.clone()));

        let can_fetch_remote = is_remote
            && allow_remote_fetch
            && view
                .services
                .get::<Arc<dyn RemoteCommandRunner>>()
                .is_some_and(|runner| runner.supports_session(sid));

        Self {
            session_id: Some(sid),
            is_local,
            is_remote,
            host_label,
            transport_id,
            shell_name,
            cwd,
            can_fetch_remote,
        }
    }
}

/// Derives the canonical `HistoryRecord::host` identifier matching Core's `history_host_for_target`.
#[must_use]
pub fn host_label_for_target(target: &SessionTarget) -> String {
    if target.is_local() {
        return "local".to_string();
    }
    let label = target.display_label();
    let trimmed = label.trim();
    if trimmed.is_empty() {
        target.transport_id.clone()
    } else {
        trimmed.to_string()
    }
}

/// Normalizes a shell executable path into a short lowercase shell tag (`"zsh"`, `"bash"`, etc.).
#[must_use]
pub fn normalize_shell_name(raw: &str) -> String {
    let stem = std::path::Path::new(raw)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(raw)
        .trim()
        .to_ascii_lowercase();
    match stem.as_str() {
        "powershell" | "pwsh" => "pwsh".to_string(),
        other => other.to_string(),
    }
}

/// Returns `true` when `record` originated from a local shell session or local shell history import.
#[inline]
#[must_use]
pub fn is_local_history_record(record: &HistoryRecord) -> bool {
    let h = record.host.trim();
    h.is_empty() || h.eq_ignore_ascii_case("local")
}

/// Returns `true` when `record` originated from a remote session (SSH, Telnet, Mosh, Serial, etc.).
#[inline]
#[must_use]
pub fn is_remote_history_record(record: &HistoryRecord) -> bool {
    !is_local_history_record(record)
}

/// Pure in-memory scoped query engine backing the History side panel (zero disk I/O).
#[must_use]
pub fn query_history_panel_records(
    records: &[HistoryRecord],
    query: &str,
    scope: HistoryScopeFilter,
    date: HistoryDateFilter,
    active_ctx: &ActiveSessionContext,
    now_ms: i64,
    limit: usize,
) -> Vec<HistoryMatch> {
    if limit == 0 || records.is_empty() {
        return Vec::new();
    }

    let mut filter = HistoryFilter {
        cwd: None,
        host: None,
        failed_only: scope == HistoryScopeFilter::FailedOnly,
        date,
        now_ms,
    };

    match scope {
        HistoryScopeFilter::All | HistoryScopeFilter::FailedOnly => {
            pawsh_core::search_history(records, query, &filter, limit)
        }
        HistoryScopeFilter::Local => {
            let scoped: Vec<HistoryRecord> = records
                .iter()
                .filter(|r| is_local_history_record(r))
                .cloned()
                .collect();
            pawsh_core::search_history(&scoped, query, &filter, limit)
        }
        HistoryScopeFilter::Remote => {
            let scoped: Vec<HistoryRecord> = records
                .iter()
                .filter(|r| is_remote_history_record(r))
                .cloned()
                .collect();
            pawsh_core::search_history(&scoped, query, &filter, limit)
        }
        HistoryScopeFilter::ThisHost => {
            let Some(host) = active_ctx
                .host_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Vec::new();
            };
            if active_ctx.is_local || host.eq_ignore_ascii_case("local") {
                let scoped: Vec<HistoryRecord> = records
                    .iter()
                    .filter(|r| is_local_history_record(r))
                    .cloned()
                    .collect();
                pawsh_core::search_history(&scoped, query, &filter, limit)
            } else {
                filter.host = Some(host.to_string());
                pawsh_core::search_history(records, query, &filter, limit)
            }
        }
        HistoryScopeFilter::ThisCwd => {
            let Some(cwd) = active_ctx
                .cwd
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Vec::new();
            };
            filter.cwd = Some(cwd.to_string());
            pawsh_core::search_history(records, query, &filter, limit)
        }
    }
}

/// Sanitizes a command for non-executing prompt insertion: strips trailing CR/LF so insertion
/// can never auto-submit, and preserves clean content for Core's bracketed-paste-safe insertion.
#[must_use]
pub fn sanitize_command_for_panel_insert(command: &str) -> String {
    command.trim_end_matches(['\r', '\n']).to_string()
}

/// Builds the safe non-executing insert [`HostAction`] for `session_id` and `command`.
#[must_use]
pub fn build_insert_action(session_id: SessionId, command: &str) -> Option<HostAction> {
    let clean = sanitize_command_for_panel_insert(command);
    if clean.is_empty() {
        return None;
    }
    Some(HostAction::InsertTerminalCommand {
        session_id,
        command: clean,
    })
}

/// Builds the env-isolation-guarded execution [`HostAction`] for `session_id` and `command`.
///
/// ALWAYS emits [`HostAction::ExecuteGuardedCommand`] so PROD/STAGING/hazardous commands on
/// both local and remote sessions pass through `ON_COMMAND_INTERCEPT` / `CommandExecutionInterceptor`.
#[must_use]
pub fn build_guarded_run_action(session_id: SessionId, command: &str) -> Option<HostAction> {
    let clean = sanitize_command_for_panel_insert(command);
    if clean.is_empty() {
        return None;
    }
    Some(HostAction::ExecuteGuardedCommand {
        session_id,
        command: clean,
    })
}

/// Send + Sync background worker events drained onto the GPUI UI thread and mapped into
/// [`HostAction`]s (keeping [`HistoryPanelCoordinator`] strictly `Send + Sync`).
#[derive(Clone, Debug)]
pub enum PendingBgEvent {
    NotifyUi,
    ShowNotice {
        session_id: Option<SessionId>,
        notice: SessionNotice,
    },
}

impl PendingBgEvent {
    pub fn into_host_action(self) -> HostAction {
        match self {
            Self::NotifyUi => HostAction::NotifyPluginUi,
            Self::ShowNotice { session_id, notice } => {
                HostAction::ShowNotice { session_id, notice }
            }
        }
    }
}

/// UI-thread runtime state of the History side panel (strictly `Send + Sync`).
#[derive(Clone, Debug, Default)]
pub struct HistoryPanelUiState {
    pub panel_open: bool,
    pub search: TextEditState,
    pub search_focused: bool,
    pub scope: HistoryScopeFilter,
    pub date_filter: HistoryDateFilter,
    pub selected_index: usize,
    pub fetching_remote_host: Option<String>,
    pub inline_error: Option<String>,
    pub tracked_sessions: HashMap<SessionId, TrackedSessionMeta>,
}

/// Plugin-private UI messages routed through [`HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryPanelMessage {
    TogglePanel,
    OpenPanel,
    ClosePanel,
    ToggleDockSide,
    SetDockSide(SidePanelDock),
    FocusSearch(bool),
    SetSearchSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearSearch,
    SetScope(HistoryScopeFilter),
    SetDateFilter(HistoryDateFilter),
    SelectIndex(usize),
    InsertCommand {
        session_id: SessionId,
        command: String,
    },
    RunCommand {
        session_id: SessionId,
        command: String,
    },
    CopyCommand(String),
    DeleteEntry(u64),
    FetchRemoteHistory {
        session_id: SessionId,
        host_label: String,
    },
    DismissInlineError,
    // Settings tab mutations
    SetDefaultDock(SidePanelDock),
    SetDefaultScope(HistoryScopeFilter),
    SetMaxVisibleRows(usize),
    SetAllowRemoteFetch(bool),
    SetPanelWidth(f32),
}

/// Thread-safe shared coordinator bridging `HistorySidePanelPlugin` (domain) and
/// `HistorySidePanelUiPlugin` (GPUI UI) plus background remote history fetches.
pub struct HistoryPanelCoordinator {
    pub active: RwLock<bool>,
    pub config: RwLock<HistoryPanelConfig>,
    pub ui: RwLock<HistoryPanelUiState>,
    pub history_service: RwLock<Option<Arc<HistoryService>>>,
    pub remote_runner: RwLock<Option<Arc<dyn RemoteCommandRunner>>>,
    pub async_runtime: RwLock<Option<tokio::runtime::Handle>>,
    pub settings_snapshot: RwLock<Option<Arc<dyn SettingsSnapshotProvider>>>,
    pub pending_events: Mutex<Vec<PendingBgEvent>>,
    pub result_notify: Arc<Notify>,
    pub fetch_generation: AtomicU64,
}

impl Default for HistoryPanelCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryPanelCoordinator {
    pub fn new() -> Self {
        Self {
            active: RwLock::new(false),
            config: RwLock::new(HistoryPanelConfig::default()),
            ui: RwLock::new(HistoryPanelUiState::default()),
            history_service: RwLock::new(None),
            remote_runner: RwLock::new(None),
            async_runtime: RwLock::new(None),
            settings_snapshot: RwLock::new(None),
            pending_events: Mutex::new(Vec::new()),
            result_notify: Arc::new(Notify::new()),
            fetch_generation: AtomicU64::new(0),
        }
    }

    /// Synchronizes decoupled runtime handles from Core's [`ServiceRegistry`].
    pub fn sync_services(&self, services: &ServiceRegistry) {
        *self.history_service.write() = services.get::<HistoryService>();
        *self.remote_runner.write() = services
            .get::<Arc<dyn RemoteCommandRunner>>()
            .map(|outer| Arc::clone(&*outer));
        *self.async_runtime.write() = services
            .get::<AsyncRuntimeService>()
            .map(|rt| rt.handle().clone());
        *self.settings_snapshot.write() = services
            .get::<Arc<dyn SettingsSnapshotProvider>>()
            .map(|outer| Arc::clone(&*outer));
    }

    /// Reads the active Core `[history]` privacy policy (`ignore_space_prefix`, `exclude_patterns`,
    /// and mandatory P1.5 `SecretRedactor`) from `SettingsSnapshotProvider`, falling back to
    /// [`HistoryPrivacyPolicy::default`].
    #[must_use]
    pub fn effective_privacy_policy(&self) -> HistoryPrivacyPolicy {
        let Some(provider) = self.settings_snapshot.read().clone() else {
            return HistoryPrivacyPolicy::default();
        };
        let (_, table) = provider.current_config_table();
        let Some(hist_val) = table.get("history") else {
            return HistoryPrivacyPolicy::default();
        };
        match hist_val.clone().try_into::<HistorySettings>() {
            Ok(settings) => settings.clamped().to_privacy_policy(),
            Err(_) => HistoryPrivacyPolicy::default(),
        }
    }

    pub fn enqueue_event(&self, event: PendingBgEvent) {
        self.pending_events.lock().push(event);
        self.result_notify.notify_one();
    }

    pub fn enqueue_events(&self, events: impl IntoIterator<Item = PendingBgEvent>) {
        let mut guard = self.pending_events.lock();
        guard.extend(events);
        drop(guard);
        self.result_notify.notify_one();
    }

    #[must_use]
    pub fn has_pending_events(&self) -> bool {
        !self.pending_events.lock().is_empty()
    }

    #[must_use]
    pub fn drain_pending_events(&self) -> Vec<PendingBgEvent> {
        let mut guard = self.pending_events.lock();
        std::mem::take(&mut *guard)
    }

    /// Drains refresh-only [`PendingBgEvent::NotifyUi`] events (already satisfied by
    /// `window.refresh()` when no `HostActionSink` is attached yet), retaining notices or other
    /// sink-dependent actions until `attach_sink()` runs.
    pub fn drain_notify_only_events(&self) -> bool {
        let mut guard = self.pending_events.lock();
        let before = guard.len();
        guard.retain(|ev| !matches!(ev, PendingBgEvent::NotifyUi));
        guard.len() != before
    }
}
