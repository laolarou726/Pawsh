use bitflags::bitflags;
use pawsh_core::PluginId;
use serde::{Deserialize, Serialize};

/// High-level functional category displayed in the Preferences -> Plugins manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginCategory {
    Transport,
    Layout,
    Appearance,
    Chrome,
    Navigation,
    Utility,
}

impl PluginCategory {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Transport => "Transport",
            Self::Layout => "Layout",
            Self::Appearance => "Appearance",
            Self::Chrome => "Chrome",
            Self::Navigation => "Navigation",
            Self::Utility => "Utility",
        }
    }
}

bitflags! {
    /// Fine-grained capability declarations enforced by [`crate::PluginHost`] and surfaced
    /// as badges in the Plugins Manager.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(transparent)]
    pub struct PluginCapabilities: u32 {
        const TRANSPORT        = 1 << 0;
        const QUICK_CONNECT    = 1 << 1;
        const COMMANDS         = 1 << 2;
        const KEYBINDINGS      = 1 << 3;
        const TITLEBAR_UI      = 1 << 4;
        const SIDEBAR_UI       = 1 << 5;
        const STATUS_BAR_UI    = 1 << 6;
        const WORKSPACE_LAYOUT = 1 << 7;
        const OVERLAY_UI       = 1 << 8;
        const SETTINGS_UI      = 1 << 9;
        const THEME_PROVIDER   = 1 << 10;
        const SURFACE_EFFECTS  = 1 << 11;
        const MOTION_EFFECTS   = 1 << 12;
        const SESSION_HOOKS    = 1 << 13;
        const CONFIG_STORAGE   = 1 << 14;
        const CLI_FLAGS        = 1 << 15;
        const NETWORK_IO       = 1 << 16;
        const FILESYSTEM_READ  = 1 << 17;
        const TERMINAL_BAR_UI  = 1 << 18;
        const PANE_OVERLAY_UI  = 1 << 19;
        const WORKSPACE_VIEW   = 1 << 20;
        const ROW_HIGHLIGHTER  = 1 << 21;
        const ENV_ISOLATION    = 1 << 22;
        const FILE_DROP        = 1 << 23;
        const SERVICES         = 1 << 24;
    }
}

impl PluginCapabilities {
    /// Returns concise human-readable badge labels for every capability bit set.
    pub fn badge_labels(self) -> Vec<&'static str> {
        const TABLE: &[(PluginCapabilities, &str)] = &[
            (PluginCapabilities::TRANSPORT, "Transport"),
            (PluginCapabilities::QUICK_CONNECT, "Quick Connect"),
            (PluginCapabilities::COMMANDS, "Commands"),
            (PluginCapabilities::KEYBINDINGS, "Keybindings"),
            (PluginCapabilities::TITLEBAR_UI, "Titlebar"),
            (PluginCapabilities::SIDEBAR_UI, "Sidebar"),
            (PluginCapabilities::STATUS_BAR_UI, "Status Bar"),
            (PluginCapabilities::WORKSPACE_LAYOUT, "Layout"),
            (PluginCapabilities::OVERLAY_UI, "Overlay"),
            (PluginCapabilities::SETTINGS_UI, "Settings"),
            (PluginCapabilities::THEME_PROVIDER, "Themes"),
            (PluginCapabilities::SURFACE_EFFECTS, "Surface"),
            (PluginCapabilities::MOTION_EFFECTS, "Motion"),
            (PluginCapabilities::SESSION_HOOKS, "Hooks"),
            (PluginCapabilities::CONFIG_STORAGE, "Config"),
            (PluginCapabilities::CLI_FLAGS, "CLI"),
            (PluginCapabilities::NETWORK_IO, "Network"),
            (PluginCapabilities::FILESYSTEM_READ, "Filesystem"),
            (PluginCapabilities::TERMINAL_BAR_UI, "Terminal Bar"),
            (PluginCapabilities::PANE_OVERLAY_UI, "Pane Overlay"),
            (PluginCapabilities::WORKSPACE_VIEW, "Workspace View"),
            (PluginCapabilities::ROW_HIGHLIGHTER, "Highlighter"),
            (PluginCapabilities::ENV_ISOLATION, "Env Isolation"),
            (PluginCapabilities::FILE_DROP, "File Drop"),
            (PluginCapabilities::SERVICES, "Services"),
        ];
        TABLE
            .iter()
            .filter_map(|(cap, label)| self.contains(*cap).then_some(*label))
            .collect()
    }
}

/// Static plugin metadata declared by every [`crate::PawshPlugin`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginManifest {
    pub id: PluginId,
    pub name: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    pub author: &'static str,
    pub category: PluginCategory,
    pub capabilities: PluginCapabilities,
    /// Optional soft dependencies activated before this plugin if they are enabled.
    pub optional_dependencies: &'static [&'static str],
    /// Default enabled state when not explicitly listed in `config.toml`.
    pub enabled_by_default: bool,
}

/// Runtime lifecycle state of a registered plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluginState {
    Registered,
    Inactive,
    Active,
    Faulted,
}

impl PluginState {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Registered => "Registered",
            Self::Inactive => "Disabled",
            Self::Active => "Active",
            Self::Faulted => "Faulted",
        }
    }
}

/// Read-only runtime descriptor rendered in Core's Preferences -> Plugins tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginDescriptor {
    pub manifest: PluginManifest,
    pub state: PluginState,
    pub enabled: bool,
    pub fault_reason: Option<String>,
}
