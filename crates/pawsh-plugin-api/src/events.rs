use crate::commands::CommandId;
use pawsh_core::{
    ConnectionState, PaneId, PluginId, SessionId, SessionTarget, SplitDirection, TabId,
    TerminalSize, TransportControl, TransportPluginEvent,
};
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::fmt;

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
    PluginEnabled(PluginId),
    PluginDisabled(PluginId),
    AppearanceChanged,
    TerminalConfigChanged,
    CliFlag {
        flag: String,
        value: Option<String>,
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
    SelectTab(TabId),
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
    NotifyAppearanceChanged,
    RefreshWindowSurface,
    NotifyPluginUi,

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
            Self::SelectTab(id) => f.debug_tuple("SelectTab").field(id).finish(),
            Self::ReconnectSession(id) => f.debug_tuple("ReconnectSession").field(id).finish(),
            Self::ReconnectActiveSession => f.write_str("ReconnectActiveSession"),
            Self::SendTransportControl { session_id, control } => f
                .debug_struct("SendTransportControl")
                .field("session_id", session_id)
                .field("kind", &control.kind)
                .finish(),
            Self::SplitPane {
                pane_id,
                direction,
                ..
            } => f
                .debug_struct("SplitPane")
                .field("pane_id", pane_id)
                .field("direction", direction)
                .finish(),
            Self::SplitActive { direction, .. } => {
                f.debug_struct("SplitActive").field("direction", direction).finish()
            }
            Self::ClosePane(id) => f.debug_tuple("ClosePane").field(id).finish(),
            Self::FocusPane(id) => f.debug_tuple("FocusPane").field(id).finish(),
            Self::FocusSession { tab_id, pane_id } => f
                .debug_struct("FocusSession")
                .field("tab_id", tab_id)
                .field("pane_id", pane_id)
                .finish(),
            Self::TogglePaneZoom(id) => f.debug_tuple("TogglePaneZoom").field(id).finish(),
            Self::SetSplitRatio { tab_id, path, ratio } => f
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
            Self::NotifyAppearanceChanged => f.write_str("NotifyAppearanceChanged"),
            Self::RefreshWindowSurface => f.write_str("RefreshWindowSurface"),
            Self::NotifyPluginUi => f.write_str("NotifyPluginUi"),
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
