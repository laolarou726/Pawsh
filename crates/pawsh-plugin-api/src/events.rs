use crate::commands::CommandId;
use pawsh_core::{
    CommandBlockId, ConnectionState, Locale, LogLevel, Osc133Marker, PaneId, PluginId, RgbColor,
    SessionId, SessionTarget, SplitDirection, TabId, TerminalSize, ThemeTone, TransportControl,
    TransportPluginEvent,
};
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::fmt;
use std::path::PathBuf;

/// Stable identifier for a plugin-contributed modal or popover overlay.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OverlayId(pub String);

impl OverlayId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for OverlayId {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl From<String> for OverlayId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Display for OverlayId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Anchored insertion slots inside Core's minimal 38px titlebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TitlebarSlot {
    Left,
    Right,
}

/// Alignment clusters inside the bottom status bar plugin (`pawsh.status_bar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatusAlign {
    Left,
    Right,
}

/// Dock position for workspace accessory bars above or below the terminal viewport
/// (e.g. `pawsh.telemetry`, `pawsh.broadcast`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalBarDock {
    Top,
    Bottom,
}

/// Descriptor for a plugin-contributed tab inside Core's Preferences drawer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsTabDescriptor {
    pub id: String,
    pub owner: PluginId,
    pub label: String,
    pub icon_path: Option<String>,
    pub priority: i32,
}

/// Startup CLI flag declared by a plugin during `init()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliFlagSpec {
    pub flag: &'static str,
    pub takes_value: bool,
    pub help: &'static str,
    pub owner: PluginId,
}

/// Classification of user input sent to the focused terminal pane, used by
/// IntelliSense to distinguish genuine typing intent from navigation, submission,
/// shortcuts, or paste operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TerminalInputKind {
    Text,
    Delete,
    Submit,
    Navigation,
    ControlOrPaste,
}

/// Non-hot-path lifecycle & workspace events broadcast by Core to active subscribed plugins.
///
/// Raw PTY output streams are NEVER broadcast on `HostEvent`.
#[derive(Clone, Debug)]
pub enum HostEvent {
    SessionOpened {
        session_id: SessionId,
        target: SessionTarget,
    },
    SessionClosed {
        session_id: SessionId,
    },
    SessionStateChanged {
        session_id: SessionId,
        state: ConnectionState,
    },
    SessionTitleChanged {
        session_id: SessionId,
        title: String,
    },
    SessionResized {
        session_id: SessionId,
        size: TerminalSize,
    },
    SessionBell {
        session_id: SessionId,
    },
    SessionTransportEvent(TransportPluginEvent),
    ActiveTabChanged(TabId),
    ActivePaneChanged(PaneId),
    TabOpened {
        tab_id: TabId,
        session_id: SessionId,
    },
    TabClosed {
        tab_id: TabId,
    },
    SessionBackgroundActivity {
        session_id: SessionId,
    },
    CommandFinished {
        window_id: u64,
        tab_id: TabId,
        pane_id: PaneId,
        session_id: SessionId,
        block_id: u64,
        command: String,
        exit_code: Option<i32>,
        duration_ms: u64,
        cwd: Option<String>,
        session_title: String,
        window_focused: bool,
        pane_focused: bool,
    },
    PluginEnabled(PluginId),
    PluginDisabled(PluginId),
    AppearanceChanged,
    TerminalConfigChanged,
    LocaleChanged(Locale),
    SystemAppearanceChanged {
        tone: ThemeTone,
    },
    SystemAccentChanged {
        accent: Option<RgbColor>,
    },
    CwdChanged {
        session_id: SessionId,
        cwd: String,
    },
    CommandBlockUpdated {
        session_id: SessionId,
        block_id: CommandBlockId,
        marker: Osc133Marker,
    },
    ExternalFilesHover {
        pane_id: PaneId,
        session_id: SessionId,
        hovering: bool,
        count: usize,
    },
    ExternalFilesDropped {
        pane_id: PaneId,
        session_id: SessionId,
        paths: Vec<PathBuf>,
    },
    SystemWake,
    NetworkChanged {
        online: bool,
    },
    TerminalInputActivity {
        session_id: SessionId,
        pane_id: PaneId,
        kind: TerminalInputKind,
    },
    CliFlag {
        flag: String,
        value: Option<String>,
    },
    /// Emitted when Core persists user-driven `config.toml` changes (gated by
    /// `HookFlags::ON_CONFIG_SAVED`; omitted on cloud-sync's own writes to prevent sync loops).
    ConfigSaved {
        revision: u64,
    },
}

/// Unified deferred action bus emitted by Core chrome and any active plugin via `HostActionSink`.
///
/// Using deferred `HostAction`s avoids mutable re-entrancy / `RefCell` borrow panics in GPUI 0.3
/// while keeping Core cleanly decoupled from plugin-private state.
pub enum HostAction {
    // --- Tabs & Sessions ---
    OpenTab(SessionTarget),
    OpenLocalTab,
    CloseTab(TabId),
    CloseTabs(Vec<TabId>),
    SelectTab(TabId),
    ReorderTabs(Vec<TabId>),
    DuplicateTab(TabId),
    SetTabTitle {
        tab_id: TabId,
        title: Option<String>,
    },
    SetTabColor {
        tab_id: TabId,
        color: Option<String>,
    },
    ReconnectSession(SessionId),
    ReconnectActiveSession,
    SendTransportControl {
        session_id: SessionId,
        control: TransportControl,
    },

    // --- Split Pane & Workspace Layout Mutations (consumed by `pawsh.split_panes`) ---
    SplitPane {
        pane_id: PaneId,
        direction: SplitDirection,
        target: SessionTarget,
    },
    SplitActive {
        direction: SplitDirection,
        target: Option<SessionTarget>,
    },
    ClosePane(PaneId),
    FocusPane(PaneId),
    FocusSession {
        tab_id: TabId,
        pane_id: PaneId,
    },
    TogglePaneZoom(PaneId),
    SetSplitRatio {
        tab_id: TabId,
        path: Vec<bool>,
        ratio: f32,
    },
    /// Safely promotes any secondary panes in multi-pane tabs to top-level tabs
    /// (invoked automatically when `pawsh.split_panes` is disabled so zero shells are killed).
    PromoteSplitsToTabs,

    // --- Overlays, Popovers & Core Preferences ---
    OpenOverlay(OverlayId),
    CloseOverlay,
    ToggleOverlay(OverlayId),
    OpenPopover(OverlayId),
    ClosePopover,
    TogglePopover(OverlayId),
    ToggleSettings,
    OpenSettingsTab(String),
    CloseSettings,

    // --- Plugin Lifecycle, Config & Appearance ---
    SetPluginEnabled {
        plugin_id: PluginId,
        enabled: bool,
    },
    SavePluginConfig {
        plugin_id: PluginId,
        config: toml::Value,
    },
    /// Applies a merged settings table pulled from a sync provider (atomically persists
    /// `config.toml` preserving local `pawsh.cloud_sync` settings, and live-reloads Core &
    /// active plugins without restarting Pawsh).
    ApplySyncedConfig {
        config: toml::Table,
        reload_custom_themes: bool,
    },
    SetLocale(Locale),
    SetLogLevel(LogLevel),
    OpenLogsDirectory,
    NotifyAppearanceChanged,
    RefreshWindowSurface,
    RefreshHighlighter,
    RefreshEnvironment,
    RefreshSessionVisuals,
    RefreshSearchOverlay {
        session_id: SessionId,
    },
    RefreshScrollbarStyle,
    ScrollSessionToAbsLine {
        session_id: SessionId,
        abs_line: u64,
    },
    SetSessionScrollOffset {
        session_id: SessionId,
        display_offset: usize,
    },
    NotifyPluginUi,

    // --- Direct Session Input, Broadcast & Command Blocks ---
    SendSessionInput {
        session_id: SessionId,
        bytes: Vec<u8>,
    },
    SendBroadcastInput {
        session_ids: Vec<SessionId>,
        bytes: Vec<u8>,
    },
    ToggleCommandBlock {
        session_id: SessionId,
        block_id: CommandBlockId,
    },
    CopyCommandBlock {
        session_id: SessionId,
        block_id: CommandBlockId,
        copy_output: bool,
    },
    ExternalFilesDropped {
        pane_id: PaneId,
        session_id: SessionId,
        paths: Vec<PathBuf>,
    },

    // --- Multi-Window & Plugin Workspace Views (Tunnels / SFTP) ---
    OpenNewWindow,
    OpenPluginTab {
        plugin_id: PluginId,
        view_id: String,
        title: String,
        icon_path: Option<String>,
        bound_session: Option<SessionId>,
    },
    OpenPluginWindow {
        plugin_id: PluginId,
        view_id: String,
        title: String,
        bound_session: Option<SessionId>,
        width: f32,
        height: f32,
    },
    ClosePluginTab {
        tab_id: TabId,
    },

    // --- Utilities & Window Controls ---
    ResetFontZoom,
    InvokeCommand(CommandId),
    WriteClipboard(String),
    WindowMinimize,
    WindowMaximize,
    WindowClose,

    /// Plugin-private message routed directly to `UiPlugin::handle_message` of `plugin_id`.
    PluginMessage {
        plugin_id: PluginId,
        payload: Box<dyn Any>,
    },
}

impl HostAction {
    /// Helper for constructing a typed [`HostAction::PluginMessage`].
    pub fn plugin_message<T: 'static>(plugin_id: impl Into<PluginId>, payload: T) -> Self {
        Self::PluginMessage {
            plugin_id: plugin_id.into(),
            payload: Box::new(payload),
        }
    }
}

impl fmt::Debug for HostAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OpenTab(t) => f.debug_tuple("OpenTab").field(&t.label).finish(),
            Self::OpenLocalTab => f.write_str("OpenLocalTab"),
            Self::CloseTab(id) => f.debug_tuple("CloseTab").field(id).finish(),
            Self::CloseTabs(ids) => f.debug_tuple("CloseTabs").field(&ids.len()).finish(),
            Self::SelectTab(id) => f.debug_tuple("SelectTab").field(id).finish(),
            Self::ReorderTabs(ids) => f.debug_tuple("ReorderTabs").field(&ids.len()).finish(),
            Self::DuplicateTab(id) => f.debug_tuple("DuplicateTab").field(id).finish(),
            Self::SetTabTitle { tab_id, title } => f
                .debug_struct("SetTabTitle")
                .field("tab_id", tab_id)
                .field("title", title)
                .finish(),
            Self::SetTabColor { tab_id, color } => f
                .debug_struct("SetTabColor")
                .field("tab_id", tab_id)
                .field("color", color)
                .finish(),
            Self::ReconnectSession(id) => f.debug_tuple("ReconnectSession").field(id).finish(),
            Self::ReconnectActiveSession => f.write_str("ReconnectActiveSession"),
            Self::SendTransportControl {
                session_id,
                control,
            } => f
                .debug_struct("SendTransportControl")
                .field("session_id", session_id)
                .field("kind", &control.kind)
                .finish(),
            Self::SplitPane {
                pane_id, direction, ..
            } => f
                .debug_struct("SplitPane")
                .field("pane_id", pane_id)
                .field("direction", direction)
                .finish(),
            Self::SplitActive { direction, .. } => f
                .debug_struct("SplitActive")
                .field("direction", direction)
                .finish(),
            Self::ClosePane(id) => f.debug_tuple("ClosePane").field(id).finish(),
            Self::FocusPane(id) => f.debug_tuple("FocusPane").field(id).finish(),
            Self::FocusSession { tab_id, pane_id } => f
                .debug_struct("FocusSession")
                .field("tab_id", tab_id)
                .field("pane_id", pane_id)
                .finish(),
            Self::TogglePaneZoom(id) => f.debug_tuple("TogglePaneZoom").field(id).finish(),
            Self::SetSplitRatio {
                tab_id,
                path,
                ratio,
            } => f
                .debug_struct("SetSplitRatio")
                .field("tab_id", tab_id)
                .field("path", path)
                .field("ratio", ratio)
                .finish(),
            Self::PromoteSplitsToTabs => f.write_str("PromoteSplitsToTabs"),
            Self::OpenOverlay(id) => f.debug_tuple("OpenOverlay").field(id).finish(),
            Self::CloseOverlay => f.write_str("CloseOverlay"),
            Self::ToggleOverlay(id) => f.debug_tuple("ToggleOverlay").field(id).finish(),
            Self::OpenPopover(id) => f.debug_tuple("OpenPopover").field(id).finish(),
            Self::ClosePopover => f.write_str("ClosePopover"),
            Self::TogglePopover(id) => f.debug_tuple("TogglePopover").field(id).finish(),
            Self::ToggleSettings => f.write_str("ToggleSettings"),
            Self::OpenSettingsTab(tab) => f.debug_tuple("OpenSettingsTab").field(tab).finish(),
            Self::CloseSettings => f.write_str("CloseSettings"),
            Self::SetPluginEnabled { plugin_id, enabled } => f
                .debug_struct("SetPluginEnabled")
                .field("plugin_id", plugin_id)
                .field("enabled", enabled)
                .finish(),
            Self::SavePluginConfig { plugin_id, .. } => f
                .debug_struct("SavePluginConfig")
                .field("plugin_id", plugin_id)
                .finish(),
            Self::ApplySyncedConfig {
                config,
                reload_custom_themes,
            } => f
                .debug_struct("ApplySyncedConfig")
                .field("keys", &config.len())
                .field("reload_custom_themes", reload_custom_themes)
                .finish(),
            Self::SetLocale(loc) => f.debug_tuple("SetLocale").field(loc).finish(),
            Self::SetLogLevel(lvl) => f.debug_tuple("SetLogLevel").field(lvl).finish(),
            Self::OpenLogsDirectory => f.write_str("OpenLogsDirectory"),
            Self::NotifyAppearanceChanged => f.write_str("NotifyAppearanceChanged"),
            Self::RefreshWindowSurface => f.write_str("RefreshWindowSurface"),
            Self::RefreshHighlighter => f.write_str("RefreshHighlighter"),
            Self::RefreshEnvironment => f.write_str("RefreshEnvironment"),
            Self::RefreshSessionVisuals => f.write_str("RefreshSessionVisuals"),
            Self::RefreshSearchOverlay { session_id } => f
                .debug_struct("RefreshSearchOverlay")
                .field("session_id", session_id)
                .finish(),
            Self::RefreshScrollbarStyle => f.write_str("RefreshScrollbarStyle"),
            Self::ScrollSessionToAbsLine {
                session_id,
                abs_line,
            } => f
                .debug_struct("ScrollSessionToAbsLine")
                .field("session_id", session_id)
                .field("abs_line", abs_line)
                .finish(),
            Self::SetSessionScrollOffset {
                session_id,
                display_offset,
            } => f
                .debug_struct("SetSessionScrollOffset")
                .field("session_id", session_id)
                .field("display_offset", display_offset)
                .finish(),
            Self::NotifyPluginUi => f.write_str("NotifyPluginUi"),
            Self::SendSessionInput { session_id, bytes } => f
                .debug_struct("SendSessionInput")
                .field("session_id", session_id)
                .field("bytes_len", &bytes.len())
                .finish(),
            Self::SendBroadcastInput { session_ids, bytes } => f
                .debug_struct("SendBroadcastInput")
                .field("targets", &session_ids.len())
                .field("bytes_len", &bytes.len())
                .finish(),
            Self::ToggleCommandBlock {
                session_id,
                block_id,
            } => f
                .debug_struct("ToggleCommandBlock")
                .field("session_id", session_id)
                .field("block_id", block_id)
                .finish(),
            Self::CopyCommandBlock {
                session_id,
                block_id,
                copy_output,
            } => f
                .debug_struct("CopyCommandBlock")
                .field("session_id", session_id)
                .field("block_id", block_id)
                .field("copy_output", copy_output)
                .finish(),
            Self::ExternalFilesDropped {
                pane_id,
                session_id,
                paths,
            } => f
                .debug_struct("ExternalFilesDropped")
                .field("pane_id", pane_id)
                .field("session_id", session_id)
                .field("paths_len", &paths.len())
                .finish(),
            Self::OpenNewWindow => f.write_str("OpenNewWindow"),
            Self::OpenPluginTab {
                plugin_id,
                view_id,
                title,
                bound_session,
                ..
            } => f
                .debug_struct("OpenPluginTab")
                .field("plugin_id", plugin_id)
                .field("view_id", view_id)
                .field("title", title)
                .field("bound_session", bound_session)
                .finish(),
            Self::OpenPluginWindow {
                plugin_id,
                view_id,
                title,
                bound_session,
                width,
                height,
            } => f
                .debug_struct("OpenPluginWindow")
                .field("plugin_id", plugin_id)
                .field("view_id", view_id)
                .field("title", title)
                .field("bound_session", bound_session)
                .field("width", width)
                .field("height", height)
                .finish(),
            Self::ClosePluginTab { tab_id } => f
                .debug_struct("ClosePluginTab")
                .field("tab_id", tab_id)
                .finish(),
            Self::ResetFontZoom => f.write_str("ResetFontZoom"),
            Self::InvokeCommand(id) => f.debug_tuple("InvokeCommand").field(id).finish(),
            Self::WriteClipboard(_) => f.write_str("WriteClipboard(..)"),
            Self::WindowMinimize => f.write_str("WindowMinimize"),
            Self::WindowMaximize => f.write_str("WindowMaximize"),
            Self::WindowClose => f.write_str("WindowClose"),
            Self::PluginMessage { plugin_id, .. } => f
                .debug_struct("PluginMessage")
                .field("plugin_id", plugin_id)
                .finish(),
        }
    }
}
