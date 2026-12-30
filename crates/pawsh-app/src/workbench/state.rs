//! Lean Core workspace state (`CoreState`) free of any SSH, theme-catalog, acrylic,
//! or plugin-private UI fields.

use crate::core_settings::{
    CoreKeybindingsUiState, CorePluginsUiState, CoreSettingsSearchUiState, CoreTerminalUiState,
    CoreWorkspaceUiState, TAB_TERMINAL,
};
use crate::workbench::close_confirm::CloseConfirmSessionItem;
use crate::workbench::workspace_persistence::apply_cwd_to_local_target;
use pawsh_config::{
    AppConfig, ClosedTabEntry, ConfigStore, NewSessionWorkingDirMode, RecentWorkspacesState,
};
use pawsh_core::{
    ConnectionState, LOCAL_TRANSPORT_ID, LayoutNode, PaneId, PluginId, SessionId, SessionNotice,
    SessionTarget, TabId, TerminalSize, WindowId,
};
use pawsh_plugin_api::{OverlayId, TerminalProgressState, TerminalProgressUpdate};
use pawsh_term::{LocalProfileCatalog, cached_local_profiles, discover_local_profiles_fast};
use pawsh_ui::{ActiveSessionSummary, SessionSummary, TabSummary};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Transient working-folder override active inside the `+ ▾` New Local Session popover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PopoverWorkingDirSelection {
    /// Use the Preferences working-folder policy (or profile default).
    #[default]
    Default,
    /// Launch the selected profile in the active local tab's current working directory.
    CurrentTab,
    /// Launch the selected profile in a user-chosen local folder path.
    Custom(PathBuf),
}

/// Maximum visible character length of a running command snippet composed into tab/window titles.
pub const MAX_TITLE_COMMAND_CHARS: usize = 36;

#[inline]
const fn progress_state_priority(state: TerminalProgressState) -> u8 {
    match state {
        TerminalProgressState::Hidden => 0,
        TerminalProgressState::Indeterminate => 1,
        TerminalProgressState::Normal => 2,
        TerminalProgressState::Paused => 3,
        TerminalProgressState::Error => 4,
    }
}

/// Aggregates multiple [`TerminalProgressUpdate`] values using Windows `ITaskbarList3` /
/// Windows Terminal priority (`Error > Paused > Normal > Indeterminate > Hidden`), picking
/// the highest determinate percentage when multiple sources share the winning state.
pub fn aggregate_terminal_progress(
    updates: impl IntoIterator<Item = TerminalProgressUpdate>,
) -> TerminalProgressUpdate {
    let mut best = TerminalProgressUpdate::hidden();
    let mut best_prio = 0u8;
    for raw in updates {
        let clamped = raw.clamped();
        let prio = progress_state_priority(clamped.state);
        if prio == 0 {
            continue;
        }
        if prio > best_prio {
            best = clamped;
            best_prio = prio;
        } else if prio == best_prio {
            best.progress = match (best.progress, clamped.progress) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
        }
    }
    best
}

/// Sanitizes a raw running command string for single-line tab/session/window title display:
/// replaces control characters with spaces, collapses whitespace runs, and ellipsizes past
/// [`MAX_TITLE_COMMAND_CHARS`].
pub fn sanitize_running_command_for_title(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut normalized = String::new();
    for token in cleaned.split_whitespace() {
        if !normalized.is_empty() {
            normalized.push(' ');
        }
        normalized.push_str(token);
    }
    if normalized.is_empty() {
        return None;
    }
    if normalized.chars().count() <= MAX_TITLE_COMMAND_CHARS {
        return Some(normalized);
    }
    let truncated: String = normalized
        .chars()
        .take(MAX_TITLE_COMMAND_CHARS.saturating_sub(1))
        .collect();
    let trimmed = truncated.trim_end();
    if trimmed.is_empty() {
        None
    } else {
        Some(format!("{trimmed}…"))
    }
}

fn starts_with_command_prefix(haystack: &str, prefix: &str) -> bool {
    if haystack.eq_ignore_ascii_case(prefix) {
        return true;
    }
    if haystack.len() > prefix.len()
        && haystack.is_char_boundary(prefix.len())
        && haystack[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        return haystack[prefix.len()..].chars().next().is_some_and(|ch| {
            ch.is_whitespace() || matches!(ch, ':' | '-' | '·' | '—' | '/' | '\\')
        });
    }
    false
}

/// Composes a session's base title with its currently running command when enabled,
/// deduplicating cases where the shell already mirrored the running command into its title.
pub fn format_session_title(
    base_title: &str,
    running_command: Option<&str>,
    show_running_command: bool,
) -> String {
    let base = base_title.trim();
    if !show_running_command {
        return base.to_string();
    }
    let Some(cmd) = running_command.and_then(sanitize_running_command_for_title) else {
        return base.to_string();
    };
    if base.is_empty() {
        return cmd;
    }
    if starts_with_command_prefix(base, &cmd) {
        return base.to_string();
    }
    if starts_with_command_prefix(&cmd, base) {
        return cmd;
    }
    format!("{cmd} · {base}")
}

/// Composes a tab title honoring an optional user-defined `custom_title` while still surfacing
/// the active running command cleanly when `show_running_command` is enabled.
pub fn format_tab_title(
    custom_title: Option<&str>,
    base_title: &str,
    running_command: Option<&str>,
    show_running_command: bool,
) -> String {
    if let Some(custom) = custom_title.map(str::trim).filter(|s| !s.is_empty()) {
        if show_running_command
            && let Some(cmd) = running_command.and_then(sanitize_running_command_for_title)
        {
            if starts_with_command_prefix(custom, &cmd) {
                return custom.to_string();
            }
            return format!("{custom} · {cmd}");
        }
        return custom.to_string();
    }
    format_session_title(base_title, running_command, show_running_command)
}

/// Lightweight metadata tracked per live session on the workbench (zero grid copies!).
#[derive(Clone, Debug)]
pub struct CoreSessionMeta {
    pub id: SessionId,
    pub target: SessionTarget,
    pub title: String,
    pub connection_state: ConnectionState,
    pub size: TerminalSize,
    /// Latest structured auto-reconnect status emitted by this session's transport, if any.
    pub reconnect_status: Option<pawsh_core::SessionReconnectUpdate>,
    /// Active command currently executing in this session (from OSC 133 `CommandExecuted`
    /// or local PTY foreground process fallback), sanitized for compact title display.
    pub running_command: Option<String>,
    /// `true` once this session has emitted any OSC 133 semantic prompt/command marker,
    /// making OSC 133 authoritative over local PTY foreground process polling.
    pub has_osc133: bool,
    /// Latest decoded working directory tracked via OSC 7 (persisted on workspace snapshot).
    pub cwd: Option<String>,
    /// Latest OSC 9;4 progress bar state reported by this session.
    pub progress: Option<TerminalProgressUpdate>,
    /// Last full remote command submitted via Enter in a non-OSC-133 local session so
    /// foreground-process polling can preserve target host/args while that tool runs.
    pub last_submitted_remote_command: Option<String>,
    /// Last raw untrimmed command submitted via Enter (preserves leading ASCII space `' '`
    /// for Pawsh command history's `ignore_space_prefix` privacy control).
    pub last_submitted_raw_command: Option<String>,
    /// Last command recorded via echo-verified non-OSC-133 prompt capture `(trimmed_cmd, ts_ms)`,
    /// used strictly to prevent duplicate recording if OSC 133 activates mid-transition.
    pub last_prompt_recorded: Option<(String, i64)>,
    /// Last untruncated running command broadcast on `HostEvent::SessionRunningCommandChanged`.
    pub last_broadcast_running_command: Option<String>,
}

impl CoreSessionMeta {
    pub fn new(id: SessionId, target: SessionTarget, initial_size: TerminalSize) -> Self {
        let initial_state = if target.is_local() {
            ConnectionState::Connected
        } else {
            ConnectionState::Connecting
        };
        let title = target.display_label();
        let initial_cwd = target
            .as_local_config()
            .and_then(|c| c.working_dir)
            .map(|p| p.to_string_lossy().into_owned());
        Self {
            id,
            target,
            title,
            connection_state: initial_state,
            reconnect_status: None,
            size: initial_size,
            running_command: None,
            has_osc133: false,
            cwd: initial_cwd,
            progress: None,
            last_submitted_remote_command: None,
            last_submitted_raw_command: None,
            last_prompt_recorded: None,
            last_broadcast_running_command: None,
        }
    }
}

/// Collects all `(PaneId, SessionId)` leaf pairs from a [`LayoutNode`] in DFS order.
pub fn layout_leaves(layout: &LayoutNode) -> Vec<(PaneId, SessionId)> {
    let mut out = Vec::new();
    collect_layout_leaves(layout, &mut out);
    out
}

fn collect_layout_leaves(node: &LayoutNode, out: &mut Vec<(PaneId, SessionId)>) {
    match node {
        LayoutNode::Leaf {
            pane_id,
            session_id,
        } => out.push((*pane_id, *session_id)),
        LayoutNode::Split { first, second, .. } => {
            collect_layout_leaves(first, out);
            collect_layout_leaves(second, out);
        }
    }
}

/// Descriptor for a plugin-contributed workspace tab (e.g. SSH Tunnels or standalone SFTP).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginTabView {
    pub plugin_id: PluginId,
    pub view_id: String,
    pub bound_session: Option<SessionId>,
    pub icon_path: Option<String>,
}

/// Active subtle non-blocking toast notice (e.g. seamless reconnect hint).
#[derive(Clone, Debug)]
pub struct ActiveSessionNotice {
    pub session_id: SessionId,
    pub notice: SessionNotice,
    pub expires_at: Instant,
}

/// Top-level workspace tab containing either a terminal pane layout (`plugin_view == None`)
/// or a plugin-contributed workspace view (`plugin_view == Some(..)`).
#[derive(Clone, Debug)]
pub struct WorkspaceTab {
    pub id: TabId,
    pub title: String,
    pub custom_title: Option<String>,
    pub custom_color: Option<String>,
    pub layout: LayoutNode,
    pub focused_pane: PaneId,
    pub plugin_view: Option<PluginTabView>,
}

impl WorkspaceTab {
    pub fn single_pane(title: impl Into<String>, pane_id: PaneId, session_id: SessionId) -> Self {
        Self {
            id: TabId::new(),
            title: title.into(),
            custom_title: None,
            custom_color: None,
            layout: LayoutNode::Leaf {
                pane_id,
                session_id,
            },
            focused_pane: pane_id,
            plugin_view: None,
        }
    }

    pub fn plugin_view(
        title: impl Into<String>,
        plugin_id: PluginId,
        view_id: String,
        icon_path: Option<String>,
        bound_session: Option<SessionId>,
    ) -> Self {
        let sentinel_pane = PaneId::new();
        let sentinel_session = SessionId::new();
        Self {
            id: TabId::new(),
            title: title.into(),
            custom_title: None,
            custom_color: None,
            layout: LayoutNode::Leaf {
                pane_id: sentinel_pane,
                session_id: sentinel_session,
            },
            focused_pane: sentinel_pane,
            plugin_view: Some(PluginTabView {
                plugin_id,
                view_id,
                bound_session,
                icon_path,
            }),
        }
    }

    #[inline]
    pub fn is_plugin_view(&self) -> bool {
        self.plugin_view.is_some()
    }

    /// Sets or clears the user-defined tab title override (empty/whitespace clears to live OSC title).
    pub fn set_custom_title(&mut self, title: Option<String>) -> bool {
        let normalized = title.and_then(|raw| {
            let trimmed = raw.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        });
        if self.custom_title == normalized {
            return false;
        }
        self.custom_title = normalized;
        true
    }

    /// Sets or clears the user-defined tab color tag/hex override.
    pub fn set_custom_color(&mut self, color: Option<String>) -> bool {
        let normalized = color.and_then(|raw| {
            let trimmed = raw.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        });
        if self.custom_color == normalized {
            return false;
        }
        self.custom_color = normalized;
        true
    }

    /// Returns terminal `(PaneId, SessionId)` leaves for terminal tabs, or an empty `Vec`
    /// for plugin-contributed workspace tabs.
    pub fn terminal_leaves(&self) -> Vec<(PaneId, SessionId)> {
        if self.plugin_view.is_some() {
            Vec::new()
        } else {
            layout_leaves(&self.layout)
        }
    }
}

/// Lean Core workspace state owned by `PawshWorkbench`.
pub struct CoreState {
    pub window_id: WindowId,
    pub config_store: ConfigStore,
    pub config: AppConfig,
    pub tabs: Vec<WorkspaceTab>,
    pub active_tab: TabId,
    /// Most recently active non-plugin-view tab (used as the fallback drop target when dragging
    /// the currently active tab into the workspace pane area).
    pub last_active_tab: Option<TabId>,
    pub sessions: HashMap<SessionId, CoreSessionMeta>,
    pub zoomed_pane: Option<PaneId>,
    pub active_overlay: Option<OverlayId>,
    pub active_popover: Option<OverlayId>,
    pub settings_open: bool,
    pub active_settings_tab: String,
    pub base_font_size: f32,
    pub terminal_ui: CoreTerminalUiState,
    pub keybindings_ui: CoreKeybindingsUiState,
    pub plugins_ui: CorePluginsUiState,
    pub workspace_ui: CoreWorkspaceUiState,
    pub settings_search_ui: CoreSettingsSearchUiState,
    pub active_notice: Option<ActiveSessionNotice>,
    pub local_profiles: LocalProfileCatalog,
    /// Persisted recent & pinned local workspace folders shown in the New Local Session dropdown.
    pub recent_workspaces: RecentWorkspacesState,
    /// Transient working-folder override selected inside the `+ ▾` New Local Session popover.
    pub popover_working_dir: PopoverWorkingDirSelection,
    /// LIFO stack of recently closed tabs for `Reopen Closed Tab` (`P0.6`).
    pub closed_tabs: Vec<ClosedTabEntry>,
    /// Per-window Always on Top state (`P2.6`).
    pub always_on_top: bool,
    /// Per-tab OSC 9;4 progress bar indicator state (`P0.3`).
    pub tab_progress: HashMap<TabId, TerminalProgressUpdate>,
}

impl CoreState {
    /// Initializes Core workspace state with one local shell tab ready to spawn.
    pub fn new(
        config_store: ConfigStore,
        config: AppConfig,
        open_settings: bool,
        settings_tab: Option<String>,
    ) -> (Self, PaneId, SessionId) {
        Self::new_with_cwd(config_store, config, open_settings, settings_tab, None)
    }

    /// Initializes Core workspace state with one local shell tab optionally rooted at `initial_cwd`.
    pub fn new_with_cwd(
        config_store: ConfigStore,
        config: AppConfig,
        open_settings: bool,
        settings_tab: Option<String>,
        initial_cwd: Option<&Path>,
    ) -> (Self, PaneId, SessionId) {
        let mut local_profiles =
            cached_local_profiles().unwrap_or_else(discover_local_profiles_fast);
        for profile in &mut local_profiles.profiles {
            profile.appearance = config.profile_appearances.get(&profile.id).cloned();
        }
        let mut target = local_profiles.resolve_default(
            config.terminal.default_profile.as_deref(),
            config.terminal.default_shell.as_deref(),
        );
        let effective_cwd = initial_cwd.map(Path::to_path_buf).or_else(|| {
            (config.terminal.new_session_working_dir_mode == NewSessionWorkingDirMode::Custom)
                .then(|| config.terminal.resolve_custom_working_dir())
                .flatten()
        });
        if let Some(ref dir) = effective_cwd {
            target = apply_cwd_to_local_target(&target, dir, true);
        }
        Self::new_with_target_and_profiles(
            config_store,
            config,
            open_settings,
            settings_tab,
            target,
            local_profiles,
        )
    }

    /// Initializes Core workspace state with one tab directly opening `initial_target`.
    pub fn new_with_target(
        config_store: ConfigStore,
        config: AppConfig,
        open_settings: bool,
        settings_tab: Option<String>,
        initial_target: SessionTarget,
    ) -> (Self, PaneId, SessionId) {
        let mut local_profiles =
            cached_local_profiles().unwrap_or_else(discover_local_profiles_fast);
        for profile in &mut local_profiles.profiles {
            profile.appearance = config.profile_appearances.get(&profile.id).cloned();
        }
        Self::new_with_target_and_profiles(
            config_store,
            config,
            open_settings,
            settings_tab,
            initial_target,
            local_profiles,
        )
    }

    fn new_with_target_and_profiles(
        config_store: ConfigStore,
        config: AppConfig,
        open_settings: bool,
        settings_tab: Option<String>,
        target: SessionTarget,
        local_profiles: LocalProfileCatalog,
    ) -> (Self, PaneId, SessionId) {
        let initial_size = TerminalSize::default();
        let session_id = SessionId::new();
        let pane_id = PaneId::new();
        let meta = CoreSessionMeta::new(session_id, target, initial_size);
        let tab = WorkspaceTab::single_pane(meta.title.clone(), pane_id, session_id);
        let active_tab = tab.id;
        let base_font_size = config.terminal.font_size;
        let bold_as_bright = config.terminal.bold_as_bright;
        let always_on_top = config.window.always_on_top;
        let mut workspace_ui = CoreWorkspaceUiState::from_window(&config.window);
        workspace_ui.mcp_server_enabled =
            crate::mcp_server::read_mcp_server_config(&config).enabled;
        let recent_workspaces = config_store.load_recent_workspaces_or_default();
        let mut terminal_ui = CoreTerminalUiState {
            bold_as_bright,
            ..CoreTerminalUiState::default()
        };
        terminal_ui.sync_inputs_from_terminal(&config.terminal);

        let mut sessions = HashMap::new();
        sessions.insert(session_id, meta);

        let state = Self {
            window_id: WindowId::new(),
            config_store,
            config,
            tabs: vec![tab],
            active_tab,
            last_active_tab: None,
            sessions,
            zoomed_pane: None,
            active_overlay: None,
            active_popover: None,
            settings_open: open_settings,
            active_settings_tab: settings_tab.unwrap_or_else(|| TAB_TERMINAL.to_string()),
            base_font_size,
            terminal_ui,
            keybindings_ui: CoreKeybindingsUiState::default(),
            plugins_ui: CorePluginsUiState::default(),
            workspace_ui,
            settings_search_ui: CoreSettingsSearchUiState::default(),
            active_notice: None,
            local_profiles,
            recent_workspaces,
            popover_working_dir: PopoverWorkingDirSelection::Default,
            closed_tabs: Vec::new(),
            always_on_top,
            tab_progress: HashMap::new(),
        };

        (state, pane_id, session_id)
    }

    /// Initializes Core workspace state pre-populated with custom tabs/sessions (used for
    /// workspace restoration and cross-window live tab tear-off).
    #[allow(
        clippy::too_many_arguments,
        reason = "state constructor threads restored tabs, sessions, closed history, and settings flags"
    )]
    pub fn from_tabs(
        config_store: ConfigStore,
        config: AppConfig,
        tabs: Vec<WorkspaceTab>,
        active_tab: TabId,
        sessions: HashMap<SessionId, CoreSessionMeta>,
        closed_tabs: Vec<ClosedTabEntry>,
        open_settings: bool,
        settings_tab: Option<String>,
    ) -> Self {
        let mut local_profiles =
            cached_local_profiles().unwrap_or_else(discover_local_profiles_fast);
        for profile in &mut local_profiles.profiles {
            profile.appearance = config.profile_appearances.get(&profile.id).cloned();
        }
        let base_font_size = config.terminal.font_size;
        let bold_as_bright = config.terminal.bold_as_bright;
        let always_on_top = config.window.always_on_top;
        let mut workspace_ui = CoreWorkspaceUiState::from_window(&config.window);
        workspace_ui.mcp_server_enabled =
            crate::mcp_server::read_mcp_server_config(&config).enabled;
        let recent_workspaces = config_store.load_recent_workspaces_or_default();
        let mut terminal_ui = CoreTerminalUiState {
            bold_as_bright,
            ..CoreTerminalUiState::default()
        };
        terminal_ui.sync_inputs_from_terminal(&config.terminal);
        Self {
            window_id: WindowId::new(),
            config_store,
            config,
            tabs,
            active_tab,
            last_active_tab: None,
            sessions,
            zoomed_pane: None,
            active_overlay: None,
            active_popover: None,
            settings_open: open_settings,
            active_settings_tab: settings_tab.unwrap_or_else(|| TAB_TERMINAL.to_string()),
            base_font_size,
            terminal_ui,
            keybindings_ui: CoreKeybindingsUiState::default(),
            plugins_ui: CorePluginsUiState::default(),
            workspace_ui,
            settings_search_ui: CoreSettingsSearchUiState::default(),
            active_notice: None,
            local_profiles,
            recent_workspaces,
            popover_working_dir: PopoverWorkingDirSelection::Default,
            closed_tabs,
            always_on_top,
            tab_progress: HashMap::new(),
        }
    }

    /// Resolves the default local [`SessionTarget`] honoring `terminal.default_profile`
    /// and `terminal.default_shell`.
    pub fn default_local_target(&self) -> SessionTarget {
        self.local_profiles.resolve_default(
            self.config.terminal.default_profile.as_deref(),
            self.config.terminal.default_shell.as_deref(),
        )
    }

    /// Returns the effective default local profile ID for UI highlighting.
    pub fn effective_default_profile_id(&self) -> Option<&str> {
        self.local_profiles
            .effective_default_id(self.config.terminal.default_profile.as_deref())
    }

    pub fn active_tab_ref(&self) -> Option<&WorkspaceTab> {
        self.tabs.iter().find(|t| t.id == self.active_tab)
    }

    /// Switches `active_tab` to `next`, recording the previous non-plugin-view tab in
    /// `last_active_tab` for MRU fallback during active-tab drag-to-split.
    pub fn set_active_tab(&mut self, next: TabId) {
        if self.active_tab != next {
            let prev = self.active_tab;
            if self
                .tabs
                .iter()
                .any(|t| t.id == prev && !t.is_plugin_view())
            {
                self.last_active_tab = Some(prev);
            }
            self.active_tab = next;
        }
        if self.last_active_tab == Some(next) {
            self.last_active_tab = None;
        }
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut WorkspaceTab> {
        self.tabs.iter_mut().find(|t| t.id == self.active_tab)
    }

    pub fn active_pane_and_session(&self) -> Option<(PaneId, SessionId)> {
        let tab = self.active_tab_ref()?;
        if tab.is_plugin_view() {
            return None;
        }
        let sid = tab.layout.session_for_pane(tab.focused_pane)?;
        Some((tab.focused_pane, sid))
    }

    pub fn active_session_meta(&self) -> Option<&CoreSessionMeta> {
        let tab = self.active_tab_ref()?;
        if let Some(pv) = &tab.plugin_view {
            return pv.bound_session.and_then(|sid| self.sessions.get(&sid));
        }
        let sid = tab.layout.session_for_pane(tab.focused_pane)?;
        self.sessions.get(&sid)
    }

    /// Returns current font zoom percentage when zoomed away from baseline (`Some(115)` etc.).
    pub fn font_zoom_percent(&self) -> Option<u16> {
        let base = self.base_font_size.max(8.0);
        let ratio = self.config.terminal.font_size / base;
        if (ratio - 1.0).abs() < 0.015 {
            None
        } else {
            let pct = (ratio * 100.0).round().clamp(0.0, f32::from(u16::MAX));
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "zoom percentage is rounded and clamped into non-negative u16 bounds"
            )]
            {
                Some(pct as u16)
            }
        }
    }

    /// Updates a session's title and propagates it to any tab whose focused pane owns it.
    /// Returns `true` only if any visible title actually changed.
    pub fn apply_session_title(&mut self, session_id: SessionId, title: &str) -> bool {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return false;
        }
        let mut changed = false;
        if let Some(meta) = self.sessions.get_mut(&session_id)
            && meta.title != trimmed
        {
            meta.title = trimmed.to_string();
            changed = true;
        }
        for tab in &mut self.tabs {
            if !tab.is_plugin_view()
                && tab.layout.session_for_pane(tab.focused_pane) == Some(session_id)
                && tab.title != trimmed
            {
                tab.title = trimmed.to_string();
                changed = true;
            }
        }
        changed
    }

    /// Updates a session's active running command from either OSC 133 (`from_osc133 = true`)
    /// or local PTY foreground process polling (`from_osc133 = false`).
    ///
    /// Once a session reports OSC 133 markers, OSC 133 becomes authoritative and fallback
    /// polling updates are ignored to avoid flicker. Returns `true` only when the visible
    /// running command actually changed.
    pub fn set_session_running_command(
        &mut self,
        session_id: SessionId,
        command: Option<&str>,
        from_osc133: bool,
    ) -> bool {
        let Some(meta) = self.sessions.get_mut(&session_id) else {
            return false;
        };
        if from_osc133 {
            meta.has_osc133 = true;
        } else if meta.has_osc133 {
            return false;
        }
        let next = command.and_then(sanitize_running_command_for_title);
        if meta.running_command == next {
            return false;
        }
        meta.running_command = next;
        true
    }

    /// Returns `true` when at least one connected local session has not emitted OSC 133 markers
    /// and therefore benefits from lightweight foreground-process fallback polling.
    pub fn has_non_osc133_live_local_session(&self) -> bool {
        self.sessions.values().any(|meta| {
            meta.target.is_local()
                && !meta.has_osc133
                && matches!(meta.connection_state, ConnectionState::Connected)
        })
    }

    /// Returns `true` when `meta` is in a live (non-disconnected, non-failed) state whose
    /// OSC 9;4 progress indicator is allowed to display.
    #[inline]
    fn session_allows_progress(meta: &CoreSessionMeta) -> bool {
        !matches!(
            meta.connection_state,
            ConnectionState::Disconnected { .. } | ConnectionState::Failed { .. }
        )
    }

    /// Recomputes and stores `self.tab_progress[tab_id]` from all live sessions owned by `tab_id`.
    /// Removes the entry whenever no live session in that tab reports active progress.
    pub fn recompute_tab_progress(&mut self, tab_id: TabId) -> Option<TerminalProgressUpdate> {
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else {
            self.tab_progress.remove(&tab_id);
            return None;
        };
        let aggregated = aggregate_terminal_progress(tab.terminal_leaves().into_iter().filter_map(
            |(_, sid)| {
                let meta = self.sessions.get(&sid)?;
                Self::session_allows_progress(meta)
                    .then_some(meta.progress)
                    .flatten()
            },
        ));
        if aggregated.state == TerminalProgressState::Hidden {
            self.tab_progress.remove(&tab_id);
            None
        } else {
            self.tab_progress.insert(tab_id, aggregated);
            Some(aggregated)
        }
    }

    /// Rebuilds `self.tab_progress` across all live tabs from `self.sessions`, pruning any
    /// closed, disconnected, or failed entries.
    pub fn recompute_all_tab_progress(&mut self) {
        self.tab_progress.clear();
        let tab_ids: Vec<TabId> = self.tabs.iter().map(|t| t.id).collect();
        for tab_id in tab_ids {
            let _ = self.recompute_tab_progress(tab_id);
        }
    }

    /// Resolves the effective window-level taskbar progress across all live sessions in this
    /// window (`Error > Paused > Normal > Indeterminate > Hidden`), returning `Hidden` whenever
    /// no live session in any tab has an active progress indicator.
    pub fn effective_window_taskbar_progress(&self) -> TerminalProgressUpdate {
        aggregate_terminal_progress(self.tabs.iter().flat_map(|tab| {
            tab.terminal_leaves().into_iter().filter_map(|(_, sid)| {
                let meta = self.sessions.get(&sid)?;
                Self::session_allows_progress(meta)
                    .then_some(meta.progress)
                    .flatten()
            })
        }))
    }

    /// Returns `true` when at least one connected local non-OSC-133 session currently has an
    /// active OSC 9;4 progress indicator so foreground-process polling stays awake to detect
    /// process exit even when running-command title display is disabled.
    pub fn has_active_local_progress(&self) -> bool {
        self.sessions.values().any(|meta| {
            meta.target.is_local()
                && !meta.has_osc133
                && matches!(meta.connection_state, ConnectionState::Connected)
                && meta
                    .progress
                    .is_some_and(|p| p.state != TerminalProgressState::Hidden)
        })
    }

    /// Collects all currently active (non-disconnected, non-failed) terminal sessions in this
    /// window for the close-window confirmation modal.
    pub fn active_sessions_for_close_confirm(&self) -> Vec<CloseConfirmSessionItem> {
        let mut out = Vec::new();
        for tab in &self.tabs {
            let single_pane_custom = (tab.layout.pane_count() == 1)
                .then_some(tab.custom_title.as_deref())
                .flatten();
            for (pane_id, session_id) in tab.terminal_leaves() {
                let Some(meta) = self.sessions.get(&session_id) else {
                    continue;
                };
                if matches!(
                    meta.connection_state,
                    ConnectionState::Disconnected { .. } | ConnectionState::Failed { .. }
                ) {
                    continue;
                }
                let title = single_pane_custom.map_or_else(
                    || {
                        if meta.title.is_empty() {
                            tab.title.clone()
                        } else {
                            meta.title.clone()
                        }
                    },
                    str::to_string,
                );
                out.push(CloseConfirmSessionItem {
                    tab_id: tab.id,
                    pane_id,
                    session_id,
                    title,
                    is_remote: !meta.target.is_local(),
                    running_command: meta.running_command.clone(),
                });
            }
        }
        out
    }

    /// Formats the native OS window title reflecting the active tab and optional running command.
    pub fn active_window_title(&self) -> String {
        let Some(tab) = self.active_tab_ref() else {
            return "Pawsh".to_string();
        };
        let label = if tab.is_plugin_view() {
            tab.custom_title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| tab.title.trim())
                .to_string()
        } else {
            let focused_meta = tab
                .layout
                .session_for_pane(tab.focused_pane)
                .and_then(|sid| self.sessions.get(&sid));
            let base_title = focused_meta
                .map(|m| m.title.as_str())
                .filter(|t| !t.is_empty())
                .unwrap_or(tab.title.as_str());
            format_tab_title(
                tab.custom_title.as_deref(),
                base_title,
                focused_meta.and_then(|m| m.running_command.as_deref()),
                self.config.terminal.show_running_command_in_title,
            )
        };
        if label.is_empty() {
            "Pawsh".to_string()
        } else {
            format!("{label} — Pawsh")
        }
    }

    /// Promotes any secondary split panes across all multi-pane tabs into standalone top-level
    /// tabs so disabling `pawsh.split_panes` preserves 100% of live shell sessions.
    pub fn promote_splits_to_tabs(&mut self) -> bool {
        let mut promoted_any = false;
        let mut next_tabs = Vec::with_capacity(self.tabs.len());

        for mut tab in self.tabs.drain(..) {
            if tab.is_plugin_view() || tab.layout.pane_count() <= 1 {
                next_tabs.push(tab);
                continue;
            }

            promoted_any = true;
            let leaves = layout_leaves(&tab.layout);
            let primary = leaves
                .iter()
                .copied()
                .find(|(pid, _)| *pid == tab.focused_pane)
                .or_else(|| leaves.first().copied());

            if let Some((primary_pane, primary_session)) = primary {
                tab.layout = LayoutNode::Leaf {
                    pane_id: primary_pane,
                    session_id: primary_session,
                };
                tab.focused_pane = primary_pane;
                if let Some(meta) = self.sessions.get(&primary_session) {
                    tab.title.clone_from(&meta.title);
                }
                next_tabs.push(tab);

                for (pane_id, session_id) in leaves {
                    if pane_id == primary_pane {
                        continue;
                    }
                    let title = self
                        .sessions
                        .get(&session_id)
                        .map_or_else(|| "Shell".to_string(), |m| m.title.clone());
                    next_tabs.push(WorkspaceTab::single_pane(title, pane_id, session_id));
                }
            } else {
                next_tabs.push(tab);
            }
        }

        self.tabs = next_tabs;
        if promoted_any {
            self.zoomed_pane = None;
        }
        promoted_any
    }

    /// Reorders `self.tabs` safely according to `ordered_ids` without ever dropping or duplicating
    /// live tabs (any existing tabs omitted from `ordered_ids` are appended in their relative order).
    /// Returns `true` if the resulting order actually changed.
    pub fn reorder_tabs(&mut self, ordered_ids: &[TabId]) -> bool {
        if self.tabs.len() <= 1 || ordered_ids.is_empty() {
            return false;
        }
        let original_order: Vec<TabId> = self.tabs.iter().map(|t| t.id).collect();
        let mut remaining: Vec<Option<WorkspaceTab>> = self.tabs.drain(..).map(Some).collect();
        let mut next = Vec::with_capacity(remaining.len());

        for &target_id in ordered_ids {
            if let Some(slot) = remaining
                .iter_mut()
                .find(|slot| slot.as_ref().is_some_and(|t| t.id == target_id))
                && let Some(tab) = slot.take()
            {
                next.push(tab);
            }
        }
        next.extend(remaining.into_iter().flatten());
        let changed = next.iter().map(|t| t.id).ne(original_order.iter().copied());
        self.tabs = next;
        changed
    }

    /// Sets or clears a user-defined custom title override on `tab_id`.
    pub fn set_tab_title(&mut self, tab_id: TabId, title: Option<String>) -> bool {
        self.tabs
            .iter_mut()
            .find(|t| t.id == tab_id)
            .is_some_and(|t| t.set_custom_title(title))
    }

    /// Sets or clears a user-defined custom color override on `tab_id`.
    pub fn set_tab_color(&mut self, tab_id: TabId, color: Option<String>) -> bool {
        self.tabs
            .iter_mut()
            .find(|t| t.id == tab_id)
            .is_some_and(|t| t.set_custom_color(color))
    }

    /// Builds lightweight [`TabSummary`] records for the titlebar and UI plugins.
    pub fn build_tab_summaries(&self) -> Vec<TabSummary> {
        let show_running = self.config.terminal.show_running_command_in_title;
        self.tabs
            .iter()
            .map(|tab| {
                let has_custom_title = tab.custom_title.is_some();
                if let Some(pv) = &tab.plugin_view {
                    let connection_state = pv
                        .bound_session
                        .and_then(|sid| self.sessions.get(&sid))
                        .map_or(ConnectionState::Connected, |m| m.connection_state.clone());
                    let title = tab
                        .custom_title
                        .clone()
                        .unwrap_or_else(|| tab.title.clone());
                    return TabSummary {
                        id: tab.id,
                        title,
                        transport_id: pv.plugin_id.as_str().to_string(),
                        icon_path: pv.icon_path.clone(),
                        color_tag: tab.custom_color.clone(),
                        connection_state,
                        pane_count: 1,
                        is_active: tab.id == self.active_tab,
                        focused_session_id: pv.bound_session,
                        has_custom_title,
                        is_plugin_view: true,
                        running_command: None,
                    };
                }

                let focused_session_id = tab.layout.session_for_pane(tab.focused_pane);
                let focused_meta = focused_session_id.and_then(|sid| self.sessions.get(&sid));

                let (transport_id, icon_path, base_color_tag, mut connection_state, base_title) =
                    match focused_meta {
                        Some(meta) => (
                            meta.target.transport_id.clone(),
                            meta.target.icon_path.clone(),
                            meta.target.color_tag.clone(),
                            meta.connection_state.clone(),
                            if meta.title.is_empty() {
                                tab.title.clone()
                            } else {
                                meta.title.clone()
                            },
                        ),
                        None => (
                            LOCAL_TRANSPORT_ID.to_string(),
                            None,
                            None,
                            ConnectionState::Disconnected { reason: None },
                            tab.title.clone(),
                        ),
                    };

                // When a split-pane tab's focused pane is healthy, still surface an inactive or
                // reconnecting sibling pane's status on the tab indicator so drops never hide.
                if connection_state.is_connected() && tab.layout.pane_count() > 1 {
                    let mut sibling_issue: Option<ConnectionState> = None;
                    for (_, sid) in tab.terminal_leaves() {
                        let Some(meta) = self.sessions.get(&sid) else {
                            continue;
                        };
                        match &meta.connection_state {
                            ConnectionState::Reconnecting { .. } => {
                                sibling_issue = Some(meta.connection_state.clone());
                                break;
                            }
                            ConnectionState::Failed { .. }
                            | ConnectionState::Disconnected { reason: Some(_) }
                                if sibling_issue.is_none() =>
                            {
                                sibling_issue = Some(meta.connection_state.clone());
                            }
                            _ => {}
                        }
                    }
                    if let Some(issue) = sibling_issue {
                        connection_state = issue;
                    }
                }

                let shown_cmd = if show_running {
                    focused_meta.and_then(|m| m.running_command.clone())
                } else {
                    None
                };
                let title = format_tab_title(
                    tab.custom_title.as_deref(),
                    &base_title,
                    shown_cmd.as_deref(),
                    show_running,
                );

                TabSummary {
                    id: tab.id,
                    title,
                    transport_id,
                    icon_path,
                    color_tag: tab.custom_color.clone().or(base_color_tag),
                    connection_state,
                    pane_count: tab.layout.pane_count(),
                    is_active: tab.id == self.active_tab,
                    focused_session_id,
                    has_custom_title,
                    is_plugin_view: false,
                    running_command: shown_cmd,
                }
            })
            .collect()
    }

    /// Builds the active session summary for status bars and plugins.
    pub fn build_active_session_summary(&self) -> Option<SessionSummary> {
        let meta = self.active_session_meta()?;
        let show_running = self.config.terminal.show_running_command_in_title;
        Some(SessionSummary {
            id: meta.id,
            target: meta.target.clone(),
            title: format_session_title(&meta.title, meta.running_command.as_deref(), show_running),
            detail_text: meta.target.subtitle.clone(),
            connection_state: meta.connection_state.clone(),
            size: meta.size,
        })
    }

    /// Builds lightweight entries for every open pane/session across all tabs (used by sidebars).
    pub fn build_all_session_summaries(&self) -> Vec<ActiveSessionSummary> {
        let show_running = self.config.terminal.show_running_command_in_title;
        let active_pane = self
            .active_tab_ref()
            .filter(|t| !t.is_plugin_view())
            .map(|t| t.focused_pane);
        let mut out = Vec::new();
        for tab in &self.tabs {
            let single_pane_custom_title = (tab.layout.pane_count() == 1)
                .then_some(tab.custom_title.as_deref())
                .flatten();
            for (pane_id, session_id) in tab.terminal_leaves() {
                if let Some(meta) = self.sessions.get(&session_id) {
                    let subtitle = meta
                        .target
                        .subtitle
                        .clone()
                        .unwrap_or_else(|| format!("{}×{}", meta.size.cols, meta.size.rows));
                    let title = format_tab_title(
                        single_pane_custom_title,
                        &meta.title,
                        meta.running_command.as_deref(),
                        show_running,
                    );
                    out.push(ActiveSessionSummary {
                        tab_id: tab.id,
                        pane_id,
                        session_id,
                        transport_id: meta.target.transport_id.clone(),
                        icon_path: meta.target.icon_path.clone(),
                        title,
                        subtitle,
                        connection_state: meta.connection_state.clone(),
                        is_active: tab.id == self.active_tab && active_pane == Some(pane_id),
                    });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::SplitDirection;
    use std::path::PathBuf;

    fn test_state() -> (CoreState, PaneId, SessionId) {
        let store = ConfigStore::at_dir(PathBuf::from("/tmp/pawsh-core-state-test"));
        CoreState::new(store, AppConfig::default(), false, None)
    }

    #[test]
    fn promote_splits_to_tabs_preserves_all_sessions_without_killing_shells() {
        let (mut state, p1, s1) = test_state();
        let p2 = PaneId::new();
        let s2 = SessionId::new();
        let p3 = PaneId::new();
        let s3 = SessionId::new();

        state.sessions.insert(
            s2,
            CoreSessionMeta::new(s2, SessionTarget::local_default(), TerminalSize::default()),
        );
        state.sessions.insert(
            s3,
            CoreSessionMeta::new(s3, SessionTarget::local_default(), TerminalSize::default()),
        );

        {
            let tab = state.active_tab_mut().unwrap();
            assert!(
                tab.layout
                    .split_pane(p1, SplitDirection::Horizontal, p2, s2)
            );
            assert!(tab.layout.split_pane(p2, SplitDirection::Vertical, p3, s3));
            tab.focused_pane = p2;
            assert_eq!(tab.layout.pane_count(), 3);
        }
        state.zoomed_pane = Some(p2);

        assert!(state.promote_splits_to_tabs());
        assert_eq!(state.tabs.len(), 3);
        assert!(state.zoomed_pane.is_none());

        // Primary tab retains focused pane p2; p1 and p3 are promoted to standalone tabs.
        assert_eq!(state.tabs[0].focused_pane, p2);
        assert_eq!(state.tabs[0].layout.pane_count(), 1);
        assert_eq!(state.tabs[1].layout.pane_count(), 1);
        assert_eq!(state.tabs[2].layout.pane_count(), 1);

        let all_sessions: Vec<SessionId> = state
            .tabs
            .iter()
            .flat_map(|t| layout_leaves(&t.layout).into_iter().map(|(_, s)| s))
            .collect();
        assert_eq!(all_sessions.len(), 3);
        assert!(all_sessions.contains(&s1));
        assert!(all_sessions.contains(&s2));
        assert!(all_sessions.contains(&s3));
    }

    #[test]
    fn title_update_propagates_to_focused_tab_and_deduplicates() {
        let (mut state, _, s1) = test_state();
        assert!(state.apply_session_title(s1, "vim main.rs"));
        assert_eq!(state.tabs[0].title, "vim main.rs");
        assert!(!state.apply_session_title(s1, "vim main.rs"));
        assert!(!state.apply_session_title(s1, "   "));

        // Custom title overrides summary while preserving live OSC updates underneath.
        let tab_id = state.tabs[0].id;
        assert!(state.set_tab_title(tab_id, Some("Deploy API".to_string())));
        assert!(state.set_tab_color(tab_id, Some("#EF4444".to_string())));
        assert!(state.apply_session_title(s1, "cargo test"));
        let summaries = state.build_tab_summaries();
        assert_eq!(summaries[0].title, "Deploy API");
        assert!(summaries[0].has_custom_title);
        assert_eq!(summaries[0].color_tag.as_deref(), Some("#EF4444"));
        assert_eq!(summaries[0].focused_session_id, Some(s1));
        assert!(!summaries[0].is_plugin_view);

        // Clearing custom title restores the latest OSC title immediately.
        assert!(state.set_tab_title(tab_id, None));
        let restored = state.build_tab_summaries();
        assert_eq!(restored[0].title, "cargo test");
        assert!(!restored[0].has_custom_title);
    }

    #[test]
    fn reorder_tabs_preserves_all_live_tabs_and_ignores_unknown_ids() {
        let (mut state, _, _) = test_state();
        let t1 = state.tabs[0].id;
        let t2 = WorkspaceTab::single_pane("Second", PaneId::new(), SessionId::new());
        let t2_id = t2.id;
        let t3 = WorkspaceTab::single_pane("Third", PaneId::new(), SessionId::new());
        let t3_id = t3.id;
        state.tabs.push(t2);
        state.tabs.push(t3);

        let ghost = TabId::new();
        assert!(state.reorder_tabs(&[t3_id, ghost, t1, t3_id]));
        let ids: Vec<TabId> = state.tabs.iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![t3_id, t1, t2_id]);
        assert!(!state.reorder_tabs(&[t3_id, t1, t2_id]));
    }

    #[test]
    fn running_command_title_formatting_deduplicates_and_respects_toggle() {
        assert_eq!(
            sanitize_running_command_for_title("  cargo\ttest\n--workspace  "),
            Some("cargo test --workspace".to_string())
        );
        let long = "python3 scripts/very_long_pipeline_runner.py --stage=production --verbose";
        let sanitized = sanitize_running_command_for_title(long).unwrap();
        assert_eq!(sanitized.chars().count(), MAX_TITLE_COMMAND_CHARS);
        assert!(sanitized.ends_with('…'));

        // Composes "{cmd} · {base}" when distinct; deduplicates exact/prefix matches.
        assert_eq!(
            format_session_title("PowerShell", Some("cargo test"), true),
            "cargo test · PowerShell"
        );
        assert_eq!(
            format_session_title("vim main.rs", Some("vim main.rs"), true),
            "vim main.rs"
        );
        assert_eq!(
            format_session_title("cargo", Some("cargo test"), true),
            "cargo test"
        );
        assert_eq!(
            format_session_title("PowerShell", Some("cargo test"), false),
            "PowerShell"
        );

        // Custom tab titles stay primary anchor with running command appended.
        assert_eq!(
            format_tab_title(Some("Prod API"), "ubuntu@prod", Some("docker logs"), true),
            "Prod API · docker logs"
        );
        assert_eq!(
            format_tab_title(Some("Prod API"), "ubuntu@prod", Some("docker logs"), false),
            "Prod API"
        );
    }

    #[test]
    fn osc133_running_command_takes_precedence_and_close_confirm_filters_inactive_sessions() {
        let (mut state, _, s1) = test_state();
        state.apply_session_title(s1, "PowerShell");

        // Fallback poll updates title before OSC 133 is observed.
        assert!(state.has_non_osc133_live_local_session());
        assert!(state.set_session_running_command(s1, Some("ping"), false));
        assert!(!state.set_session_running_command(s1, Some("ping"), false));
        assert_eq!(state.build_tab_summaries()[0].title, "ping · PowerShell");
        assert_eq!(
            state.build_tab_summaries()[0].running_command.as_deref(),
            Some("ping")
        );
        assert_eq!(state.active_window_title(), "ping · PowerShell — Pawsh");

        // Once OSC 133 reports, fallback polling is ignored.
        assert!(state.set_session_running_command(s1, Some("cargo test"), true));
        assert!(!state.has_non_osc133_live_local_session());
        assert!(!state.set_session_running_command(s1, Some("rustc"), false));
        assert_eq!(
            state.build_tab_summaries()[0].title,
            "cargo test · PowerShell"
        );

        // Disabling the config toggle hides the running command across tab/session/window titles.
        state.config.terminal.show_running_command_in_title = false;
        assert_eq!(state.build_tab_summaries()[0].title, "PowerShell");
        assert_eq!(state.build_tab_summaries()[0].running_command, None);
        assert_eq!(
            state.build_active_session_summary().unwrap().title,
            "PowerShell"
        );
        assert_eq!(state.active_window_title(), "PowerShell — Pawsh");
        state.config.terminal.show_running_command_in_title = true;

        // Add a disconnected terminal tab and a plugin tab — neither should appear in close confirm.
        let s2 = SessionId::new();
        let p2 = PaneId::new();
        let mut dead_meta =
            CoreSessionMeta::new(s2, SessionTarget::local_default(), TerminalSize::default());
        dead_meta.connection_state = ConnectionState::Disconnected { reason: None };
        state.sessions.insert(s2, dead_meta);
        state.tabs.push(WorkspaceTab::single_pane("Exited", p2, s2));
        state.tabs.push(WorkspaceTab::plugin_view(
            "Tunnels",
            PluginId::new("pawsh.ssh_tunnels"),
            "tunnels".to_string(),
            None,
            None,
        ));

        let active = state.active_sessions_for_close_confirm();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].session_id, s1);
        assert_eq!(active[0].running_command.as_deref(), Some("cargo test"));
    }

    #[test]
    fn progress_aggregation_and_window_reconciliation_ignore_dead_or_closed_sessions() {
        let (mut state, p1, s1) = test_state();
        let t1 = state.tabs[0].id;
        assert_eq!(
            state.effective_window_taskbar_progress(),
            TerminalProgressUpdate::hidden()
        );
        assert!(!state.has_active_local_progress());

        // Split tab 1 with a second pane and add a second tab.
        let p2 = PaneId::new();
        let s2 = SessionId::new();
        state.sessions.insert(
            s2,
            CoreSessionMeta::new(s2, SessionTarget::local_default(), TerminalSize::default()),
        );
        assert!(
            state.tabs[0]
                .layout
                .split_pane(p1, SplitDirection::Horizontal, p2, s2)
        );
        let p3 = PaneId::new();
        let s3 = SessionId::new();
        state.sessions.insert(
            s3,
            CoreSessionMeta::new(s3, SessionTarget::local_default(), TerminalSize::default()),
        );
        let t2_tab = WorkspaceTab::single_pane("Tab 2", p3, s3);
        let t2 = t2_tab.id;
        state.tabs.push(t2_tab);

        // Priority order: Error > Paused > Normal > Indeterminate > Hidden.
        state.sessions.get_mut(&s1).unwrap().progress = Some(TerminalProgressUpdate {
            state: TerminalProgressState::Normal,
            progress: Some(35),
        });
        state.sessions.get_mut(&s2).unwrap().progress = Some(TerminalProgressUpdate {
            state: TerminalProgressState::Paused,
            progress: Some(50),
        });
        assert!(state.has_active_local_progress());
        assert_eq!(
            state.recompute_tab_progress(t1),
            Some(TerminalProgressUpdate {
                state: TerminalProgressState::Paused,
                progress: Some(50),
            })
        );
        assert_eq!(
            state.effective_window_taskbar_progress(),
            TerminalProgressUpdate {
                state: TerminalProgressState::Paused,
                progress: Some(50),
            }
        );

        // Clearing s2 falls back to sibling pane s1 instead of wiping tab 1 progress.
        state.sessions.get_mut(&s2).unwrap().progress = None;
        assert_eq!(
            state.recompute_tab_progress(t1),
            Some(TerminalProgressUpdate {
                state: TerminalProgressState::Normal,
                progress: Some(35),
            })
        );

        // Background tab Error outranks active tab Normal.
        state.sessions.get_mut(&s3).unwrap().progress = Some(TerminalProgressUpdate {
            state: TerminalProgressState::Error,
            progress: None,
        });
        state.recompute_all_tab_progress();
        assert_eq!(
            state.effective_window_taskbar_progress(),
            TerminalProgressUpdate {
                state: TerminalProgressState::Error,
                progress: None,
            }
        );

        // Disconnecting s3 immediately excludes it even if meta.progress wasn't cleared yet.
        state.sessions.get_mut(&s3).unwrap().connection_state =
            ConnectionState::Disconnected { reason: None };
        assert_eq!(
            state.recompute_tab_progress(t2),
            None,
            "disconnected session must not show tab progress"
        );
        assert_eq!(
            state.effective_window_taskbar_progress(),
            TerminalProgressUpdate {
                state: TerminalProgressState::Normal,
                progress: Some(35),
            }
        );

        // Clearing s1 leaves zero live sessions with progress -> window taskbar returns Hidden.
        state.sessions.get_mut(&s1).unwrap().progress = None;
        assert_eq!(state.recompute_tab_progress(t1), None);
        assert_eq!(
            state.effective_window_taskbar_progress(),
            TerminalProgressUpdate::hidden()
        );
        assert!(!state.has_active_local_progress());
    }

    #[test]
    fn build_tab_summaries_surfaces_sibling_pane_reconnect_or_failure() {
        let (mut state, focused_pane, focused_sid) = test_state();
        let tab_id = state.active_tab;
        let sibling_pane = PaneId::new();
        let sibling_sid = SessionId::new();

        state.sessions.insert(
            sibling_sid,
            CoreSessionMeta::new(
                sibling_sid,
                SessionTarget::local_default(),
                TerminalSize::default(),
            ),
        );
        state.tabs[0].layout = LayoutNode::Split {
            direction: SplitDirection::Horizontal,
            ratio: 0.5,
            first: Box::new(LayoutNode::Leaf {
                pane_id: focused_pane,
                session_id: focused_sid,
            }),
            second: Box::new(LayoutNode::Leaf {
                pane_id: sibling_pane,
                session_id: sibling_sid,
            }),
        };

        // Both connected -> tab reports Connected.
        assert_eq!(
            state.build_tab_summaries()[0].connection_state,
            ConnectionState::Connected
        );

        // Sibling enters Reconnecting -> tab surfaces Reconnecting even while focused pane is live.
        state
            .sessions
            .get_mut(&sibling_sid)
            .unwrap()
            .connection_state = ConnectionState::Reconnecting { attempt: 3 };
        let summary = state
            .build_tab_summaries()
            .into_iter()
            .find(|t| t.id == tab_id)
            .unwrap();
        assert_eq!(
            summary.connection_state,
            ConnectionState::Reconnecting { attempt: 3 }
        );

        // Sibling fails -> tab surfaces Failed.
        state
            .sessions
            .get_mut(&sibling_sid)
            .unwrap()
            .connection_state = ConnectionState::Failed {
            error: "timeout".into(),
        };
        let summary = state
            .build_tab_summaries()
            .into_iter()
            .find(|t| t.id == tab_id)
            .unwrap();
        assert_eq!(
            summary.connection_state,
            ConnectionState::Failed {
                error: "timeout".into()
            }
        );
    }
}
