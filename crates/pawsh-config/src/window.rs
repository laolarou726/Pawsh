//! Core window management and Quake drop-down settings persisted under `[window]` in `config.toml`.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use std::fmt;

/// Screen edge from which the Quake drop-down terminal window appears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuakeEdge {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

impl QuakeEdge {
    pub const ALL: [Self; 4] = [Self::Top, Self::Bottom, Self::Left, Self::Right];

    /// Cycles to the next screen edge (`Top -> Bottom -> Left -> Right -> Top`).
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Left,
            Self::Left => Self::Right,
            Self::Right => Self::Top,
        }
    }
}

/// Controls when the tab bar / titlebar is visible while Quake visor mode is active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuakeTabBarMode {
    /// Always display the tab bar / titlebar (default).
    #[default]
    Always,
    /// Show the tab bar only when two or more tabs are open.
    MultipleTabs,
    /// Always hide the tab bar for maximum terminal space.
    Hidden,
}

impl QuakeTabBarMode {
    pub const ALL: [Self; 3] = [Self::Always, Self::MultipleTabs, Self::Hidden];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Always => 0,
            Self::MultipleTabs => 1,
            Self::Hidden => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::MultipleTabs,
            2 => Self::Hidden,
            _ => Self::Always,
        }
    }

    #[inline]
    pub const fn shows_for_tab_count(self, tab_count: usize) -> bool {
        match self {
            Self::Always => true,
            Self::MultipleTabs => tab_count > 1,
            Self::Hidden => false,
        }
    }
}

/// Controls how much detail the status bar displays while Quake visor mode is active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuakeStatusBarMode {
    /// Display full session details, dimensions, and plugin status segments (default).
    #[default]
    Full,
    /// Compact status bar hiding dimensions, detail text, and plugin status segments.
    Minimal,
    /// Hide the status bar completely.
    Hidden,
}

impl QuakeStatusBarMode {
    pub const ALL: [Self; 3] = [Self::Full, Self::Minimal, Self::Hidden];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Full => 0,
            Self::Minimal => 1,
            Self::Hidden => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Minimal,
            2 => Self::Hidden,
            _ => Self::Full,
        }
    }

    #[inline]
    pub const fn is_visible(self) -> bool {
        !matches!(self, Self::Hidden)
    }

    #[inline]
    pub const fn is_minimal(self) -> bool {
        matches!(self, Self::Minimal)
    }
}

/// One-click layout presets for Quake drop-down visor mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuakeLayoutPreset {
    Standard,
    BottomTabs,
    Minimal,
    Zen,
}

impl QuakeLayoutPreset {
    pub const ALL: [Self; 4] = [Self::Standard, Self::BottomTabs, Self::Minimal, Self::Zen];

    /// Returns the concrete [`QuakeLayoutSettings`] represented by this preset.
    #[inline]
    pub const fn layout(self) -> QuakeLayoutSettings {
        match self {
            Self::Standard => QuakeLayoutSettings {
                swap_bars: false,
                compact_bars: false,
                tab_bar_mode: QuakeTabBarMode::Always,
                status_bar_mode: QuakeStatusBarMode::Full,
                hide_window_controls: false,
                hide_toolbar_actions: false,
                hide_sidebars: false,
                hide_accessory_bars: false,
            },
            Self::BottomTabs => QuakeLayoutSettings {
                swap_bars: true,
                compact_bars: true,
                tab_bar_mode: QuakeTabBarMode::Always,
                status_bar_mode: QuakeStatusBarMode::Minimal,
                hide_window_controls: true,
                hide_toolbar_actions: false,
                hide_sidebars: false,
                hide_accessory_bars: false,
            },
            Self::Minimal => QuakeLayoutSettings {
                swap_bars: false,
                compact_bars: true,
                tab_bar_mode: QuakeTabBarMode::MultipleTabs,
                status_bar_mode: QuakeStatusBarMode::Minimal,
                hide_window_controls: true,
                hide_toolbar_actions: true,
                hide_sidebars: true,
                hide_accessory_bars: true,
            },
            Self::Zen => QuakeLayoutSettings {
                swap_bars: false,
                compact_bars: true,
                tab_bar_mode: QuakeTabBarMode::Hidden,
                status_bar_mode: QuakeStatusBarMode::Hidden,
                hide_window_controls: true,
                hide_toolbar_actions: true,
                hide_sidebars: true,
                hide_accessory_bars: true,
            },
        }
    }
}

/// Customizable UI chrome layout overrides applied strictly while Quake visor mode is active.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct QuakeLayoutSettings {
    /// Swap the tab bar / titlebar and status bar positions (status bar on top, tabs on bottom).
    pub swap_bars: bool,
    /// Use compact bar heights (`30px` tab bar / `22px` status bar) inside Quake mode.
    pub compact_bars: bool,
    /// Controls whether the tab bar is always shown, shown only with 2+ tabs, or hidden.
    pub tab_bar_mode: QuakeTabBarMode,
    /// Controls whether the status bar shows full info, minimal info, or is hidden.
    pub status_bar_mode: QuakeStatusBarMode,
    /// Hide OS window control buttons and brand emblem in the Quake titlebar.
    pub hide_window_controls: bool,
    /// Hide non-essential titlebar toolbar actions (left/right plugin buttons, update pill, etc.).
    pub hide_toolbar_actions: bool,
    /// Hide left sidebars and right drawers while in Quake mode.
    pub hide_sidebars: bool,
    /// Hide top and bottom terminal accessory bars (e.g. telemetry, broadcast) while in Quake mode.
    pub hide_accessory_bars: bool,
}

impl QuakeLayoutSettings {
    /// Returns the matching [`QuakeLayoutPreset`] when these settings match a built-in preset.
    #[inline]
    pub fn matching_preset(&self) -> Option<QuakeLayoutPreset> {
        QuakeLayoutPreset::ALL
            .into_iter()
            .find(|preset| *self == preset.layout())
    }
}

/// Target monitor selection for the Quake drop-down terminal window.
///
/// Serializes cleanly as scalar TOML values:
/// - `"active"` -> [`Self::Active`]
/// - `"primary"` -> [`Self::Primary`]
/// - `0`, `1`, ... -> [`Self::Index`]
/// - `"HDMI-1"` (any other display name) -> [`Self::Named`]
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum QuakeMonitor {
    /// Follow the display currently containing the mouse cursor / active window.
    #[default]
    Active,
    /// Always appear on the primary OS display.
    Primary,
    /// Pin to a specific zero-based monitor index.
    Index(usize),
    /// Pin to a specific monitor identified by OS display name.
    Named(String),
}

impl QuakeMonitor {
    /// Returns a normalized copy (blank or `"active"`/`"primary"` names collapse to enum variants).
    pub fn sanitized(&self) -> Self {
        match self {
            Self::Active => Self::Active,
            Self::Primary => Self::Primary,
            Self::Index(idx) => Self::Index(*idx),
            Self::Named(name) => {
                let trimmed = name.trim();
                if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("active") {
                    Self::Active
                } else if trimmed.eq_ignore_ascii_case("primary") {
                    Self::Primary
                } else {
                    Self::Named(trimmed.to_string())
                }
            }
        }
    }
}

impl Serialize for QuakeMonitor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.sanitized() {
            Self::Active => serializer.serialize_str("active"),
            Self::Primary => serializer.serialize_str("primary"),
            Self::Index(idx) => serializer.serialize_u64(idx as u64),
            Self::Named(name) => serializer.serialize_str(&name),
        }
    }
}

impl<'de> Deserialize<'de> for QuakeMonitor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MonitorVisitor;

        impl Visitor<'_> for MonitorVisitor {
            type Value = QuakeMonitor;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "\"active\", \"primary\", a non-negative monitor index, or a display name",
                )
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                let idx =
                    usize::try_from(v).map_err(|_| E::custom("monitor index out of range"))?;
                Ok(QuakeMonitor::Index(idx))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                if v < 0 {
                    return Err(E::custom("monitor index must be non-negative"));
                }
                let idx =
                    usize::try_from(v).map_err(|_| E::custom("monitor index out of range"))?;
                Ok(QuakeMonitor::Index(idx))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                let trimmed = v.trim();
                if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("active") {
                    Ok(QuakeMonitor::Active)
                } else if trimmed.eq_ignore_ascii_case("primary") {
                    Ok(QuakeMonitor::Primary)
                } else if let Ok(idx) = trimmed.parse::<usize>() {
                    Ok(QuakeMonitor::Index(idx))
                } else {
                    Ok(QuakeMonitor::Named(trimmed.to_string()))
                }
            }
        }

        deserializer.deserialize_any(MonitorVisitor)
    }
}

impl JsonSchema for QuakeMonitor {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("QuakeMonitor")
    }

    fn schema_id() -> Cow<'static, str> {
        Cow::Borrowed(concat!(module_path!(), "::QuakeMonitor"))
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Target monitor for Quake drop-down window: \"active\", \"primary\", a non-negative monitor index, or an OS display name.",
            "oneOf": [
                {
                    "type": "string",
                    "enum": ["active", "primary"]
                },
                {
                    "type": "integer",
                    "minimum": 0
                },
                {
                    "type": "string",
                    "minLength": 1
                }
            ]
        })
    }
}

/// Configuration for the Quake-style global hotkey drop-down terminal (`[window.quake]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct QuakeSettings {
    /// Enable the global Quake drop-down window mode (default `false`).
    pub enabled: bool,
    /// Global shortcut chord toggling the drop-down window (default `"ctrl-`"`).
    pub hotkey: String,
    /// Screen edge from which the drop-down window slides in (default [`QuakeEdge::Top`]).
    pub edge: QuakeEdge,
    /// Window span percentage along the drop-down axis (`15..=100`, default `45`).
    pub height_percent: u8,
    /// Window span percentage along the cross-axis, centered (`30..=100`, default `100`).
    pub width_percent: u8,
    /// Inset margin in logical pixels from the monitor work area edges (`0..=48`, default `0`).
    pub edge_margin_px: u8,
    /// Automatically hide the Quake window when it loses OS focus (default `true`).
    pub hide_on_blur: bool,
    /// Hide the macOS Dock icon while Quake visor mode is active (macOS only; default `false`).
    pub hide_dock_icon: bool,
    /// Target monitor (`"active"`, `"primary"`, monitor index, or OS display name).
    pub monitor: QuakeMonitor,
    /// UI chrome layout overrides applied while this window is in Quake visor mode.
    pub layout: QuakeLayoutSettings,
}

impl Default for QuakeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hotkey: Self::DEFAULT_HOTKEY.to_string(),
            edge: QuakeEdge::Top,
            height_percent: Self::DEFAULT_HEIGHT_PERCENT,
            width_percent: Self::DEFAULT_WIDTH_PERCENT,
            edge_margin_px: 0,
            hide_on_blur: true,
            hide_dock_icon: false,
            monitor: QuakeMonitor::Active,
            layout: QuakeLayoutSettings::default(),
        }
    }
}

impl QuakeSettings {
    pub const MIN_HEIGHT_PERCENT: u8 = 15;
    pub const MAX_HEIGHT_PERCENT: u8 = 100;
    pub const DEFAULT_HEIGHT_PERCENT: u8 = 45;
    pub const MIN_WIDTH_PERCENT: u8 = 30;
    pub const MAX_WIDTH_PERCENT: u8 = 100;
    pub const DEFAULT_WIDTH_PERCENT: u8 = 100;
    pub const MAX_EDGE_MARGIN_PX: u8 = 48;
    pub const DEFAULT_HOTKEY: &'static str = "ctrl-`";

    /// Returns a clamped copy with valid height/width/margin bounds, non-empty hotkey, and sanitized monitor.
    pub fn clamped(&self) -> Self {
        let trimmed = self.hotkey.trim();
        let hotkey = if trimmed.is_empty() {
            Self::DEFAULT_HOTKEY.to_string()
        } else {
            trimmed.to_string()
        };
        Self {
            enabled: self.enabled,
            hotkey,
            edge: self.edge,
            height_percent: self
                .height_percent
                .clamp(Self::MIN_HEIGHT_PERCENT, Self::MAX_HEIGHT_PERCENT),
            width_percent: self
                .width_percent
                .clamp(Self::MIN_WIDTH_PERCENT, Self::MAX_WIDTH_PERCENT),
            edge_margin_px: self.edge_margin_px.min(Self::MAX_EDGE_MARGIN_PX),
            hide_on_blur: self.hide_on_blur,
            hide_dock_icon: self.hide_dock_icon,
            monitor: self.monitor.sanitized(),
            layout: self.layout.clone(),
        }
    }
}

/// Strategy used to determine the initial window size when launching Pawsh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowStartupSizeMode {
    /// Memorize and reuse the last normal window size (and maximized state) across launches,
    /// falling back to `startup_width` × `startup_height` until a size is recorded.
    #[default]
    RememberLast,
    /// Always open at the customized `startup_width` × `startup_height` logical dimensions.
    Custom,
    /// Always open maximized (using `startup_width` × `startup_height` as the restore size).
    Maximized,
}

impl WindowStartupSizeMode {
    pub const ALL: [Self; 3] = [Self::RememberLast, Self::Custom, Self::Maximized];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::RememberLast => 0,
            Self::Custom => 1,
            Self::Maximized => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Custom,
            2 => Self::Maximized,
            _ => Self::RememberLast,
        }
    }
}

const fn default_startup_width() -> u16 {
    WindowSettings::DEFAULT_STARTUP_WIDTH
}

const fn default_startup_height() -> u16 {
    WindowSettings::DEFAULT_STARTUP_HEIGHT
}

/// Persisted core window management settings (`[window]` in `config.toml`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WindowSettings {
    /// Strategy for determining the initial window size on launch
    /// (`remember_last`, `custom`, or `maximized`; default `remember_last`).
    pub startup_size_mode: WindowStartupSizeMode,
    /// Customized starting window width in logical pixels (`720..=7680`, default `1240`).
    #[serde(default = "default_startup_width")]
    pub startup_width: u16,
    /// Customized starting window height in logical pixels (`480..=4320`, default `780`).
    #[serde(default = "default_startup_height")]
    pub startup_height: u16,
    /// Automatically memorized last normal window width in logical pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remembered_width: Option<u16>,
    /// Automatically memorized last normal window height in logical pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remembered_height: Option<u16>,
    /// Automatically memorized maximized state from the last session.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remembered_maximized: bool,
    /// Keep Pawsh windows pinned above regular desktop windows (default `false`).
    pub always_on_top: bool,
    /// Hide/minimize Pawsh to the OS system tray or menu bar instead of taskbar (default `false`).
    pub minimize_to_tray: bool,
    /// Global hotkey Quake drop-down window settings (`[window.quake]`).
    pub quake: QuakeSettings,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            startup_size_mode: WindowStartupSizeMode::default(),
            startup_width: Self::DEFAULT_STARTUP_WIDTH,
            startup_height: Self::DEFAULT_STARTUP_HEIGHT,
            remembered_width: None,
            remembered_height: None,
            remembered_maximized: false,
            always_on_top: false,
            minimize_to_tray: false,
            quake: QuakeSettings::default(),
        }
    }
}

impl WindowSettings {
    pub const MIN_STARTUP_WIDTH: u16 = 720;
    pub const MAX_STARTUP_WIDTH: u16 = 7680;
    pub const DEFAULT_STARTUP_WIDTH: u16 = 1240;

    pub const MIN_STARTUP_HEIGHT: u16 = 480;
    pub const MAX_STARTUP_HEIGHT: u16 = 4320;
    pub const DEFAULT_STARTUP_HEIGHT: u16 = 780;

    /// Curated starting window size presets `(width, height)` in logical pixels.
    pub const STARTUP_SIZE_PRESETS: [(u16, u16); 5] = [
        (1024, 640),
        (1240, 780),
        (1440, 900),
        (1600, 1000),
        (1920, 1080),
    ];

    /// Clamps a logical pixel width into the supported starting window range.
    #[inline]
    pub const fn clamp_width(width: u16) -> u16 {
        if width < Self::MIN_STARTUP_WIDTH {
            Self::MIN_STARTUP_WIDTH
        } else if width > Self::MAX_STARTUP_WIDTH {
            Self::MAX_STARTUP_WIDTH
        } else {
            width
        }
    }

    /// Clamps a logical pixel height into the supported starting window range.
    #[inline]
    pub const fn clamp_height(height: u16) -> u16 {
        if height < Self::MIN_STARTUP_HEIGHT {
            Self::MIN_STARTUP_HEIGHT
        } else if height > Self::MAX_STARTUP_HEIGHT {
            Self::MAX_STARTUP_HEIGHT
        } else {
            height
        }
    }

    /// Resolves the effective `(width, height, start_maximized)` used when opening a window.
    #[inline]
    #[must_use]
    pub fn resolved_startup_size(&self) -> (u16, u16, bool) {
        let clamped = self.clamped();
        match clamped.startup_size_mode {
            WindowStartupSizeMode::RememberLast => {
                let w = clamped.remembered_width.unwrap_or(clamped.startup_width);
                let h = clamped.remembered_height.unwrap_or(clamped.startup_height);
                (w, h, clamped.remembered_maximized)
            }
            WindowStartupSizeMode::Custom => (clamped.startup_width, clamped.startup_height, false),
            WindowStartupSizeMode::Maximized => {
                (clamped.startup_width, clamped.startup_height, true)
            }
        }
    }

    /// Updates the memorized normal window dimensions and maximized state.
    ///
    /// Returns `true` when any remembered field actually changed.
    pub fn record_remembered_size(&mut self, width: u16, height: u16, maximized: bool) -> bool {
        let w = Some(Self::clamp_width(width));
        let h = Some(Self::clamp_height(height));
        if self.remembered_width == w
            && self.remembered_height == h
            && self.remembered_maximized == maximized
        {
            return false;
        }
        self.remembered_width = w;
        self.remembered_height = h;
        self.remembered_maximized = maximized;
        true
    }

    /// Clears any memorized window size/maximized state, returning `true` if anything was cleared.
    pub fn clear_remembered_size(&mut self) -> bool {
        let had = self.remembered_width.is_some()
            || self.remembered_height.is_some()
            || self.remembered_maximized;
        self.remembered_width = None;
        self.remembered_height = None;
        self.remembered_maximized = false;
        had
    }

    /// Returns a sanitized copy with starting/remembered dimensions and nested [`QuakeSettings`] clamped.
    pub fn clamped(&self) -> Self {
        Self {
            startup_size_mode: self.startup_size_mode,
            startup_width: Self::clamp_width(self.startup_width),
            startup_height: Self::clamp_height(self.startup_height),
            remembered_width: self.remembered_width.map(Self::clamp_width),
            remembered_height: self.remembered_height.map(Self::clamp_height),
            remembered_maximized: self.remembered_maximized,
            always_on_top: self.always_on_top,
            minimize_to_tray: self.minimize_to_tray,
            quake: self.quake.clamped(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppConfig;

    #[test]
    fn window_and_quake_settings_defaults_and_toml_roundtrip() {
        let def = WindowSettings::default();
        assert!(!def.always_on_top);
        assert!(!def.minimize_to_tray);
        assert!(!def.quake.enabled);
        assert_eq!(def.quake.hotkey, QuakeSettings::DEFAULT_HOTKEY);
        assert_eq!(def.quake.edge, QuakeEdge::Top);
        assert_eq!(def.quake.height_percent, 45);
        assert!(def.quake.hide_on_blur);
        assert!(!def.quake.hide_dock_icon);
        assert_eq!(def.quake.monitor, QuakeMonitor::Active);

        for monitor in [
            QuakeMonitor::Active,
            QuakeMonitor::Primary,
            QuakeMonitor::Index(2),
            QuakeMonitor::Named("Built-in Retina Display".to_string()),
        ] {
            let cfg = AppConfig {
                window: WindowSettings {
                    startup_size_mode: WindowStartupSizeMode::Custom,
                    startup_width: 1440,
                    startup_height: 900,
                    remembered_width: Some(1360),
                    remembered_height: Some(820),
                    remembered_maximized: true,
                    always_on_top: true,
                    minimize_to_tray: true,
                    quake: QuakeSettings {
                        enabled: true,
                        hotkey: "alt-space".to_string(),
                        edge: QuakeEdge::Right,
                        height_percent: 60,
                        width_percent: 80,
                        edge_margin_px: 12,
                        hide_on_blur: false,
                        hide_dock_icon: true,
                        monitor,
                        layout: QuakeLayoutSettings {
                            swap_bars: true,
                            compact_bars: true,
                            tab_bar_mode: QuakeTabBarMode::MultipleTabs,
                            status_bar_mode: QuakeStatusBarMode::Minimal,
                            hide_window_controls: true,
                            hide_toolbar_actions: true,
                            hide_sidebars: true,
                            hide_accessory_bars: false,
                        },
                    },
                },
                ..AppConfig::default()
            };
            let encoded = toml::to_string_pretty(&cfg).unwrap();
            let decoded: AppConfig = toml::from_str(&encoded).unwrap();
            assert_eq!(decoded.window, cfg.window);
        }
    }

    #[test]
    fn quake_settings_clamps_height_and_blank_hotkey() {
        let low = QuakeSettings {
            hotkey: "   ".to_string(),
            height_percent: 2,
            width_percent: 10,
            edge_margin_px: 0,
            monitor: QuakeMonitor::Named("  primary ".to_string()),
            ..QuakeSettings::default()
        }
        .clamped();
        assert_eq!(low.hotkey, QuakeSettings::DEFAULT_HOTKEY);
        assert_eq!(low.height_percent, QuakeSettings::MIN_HEIGHT_PERCENT);
        assert_eq!(low.width_percent, QuakeSettings::MIN_WIDTH_PERCENT);
        assert_eq!(low.edge_margin_px, 0);
        assert_eq!(low.monitor, QuakeMonitor::Primary);

        let high = QuakeSettings {
            height_percent: 250,
            width_percent: 180,
            edge_margin_px: 200,
            ..QuakeSettings::default()
        }
        .clamped();
        assert_eq!(high.height_percent, QuakeSettings::MAX_HEIGHT_PERCENT);
        assert_eq!(high.width_percent, QuakeSettings::MAX_WIDTH_PERCENT);
        assert_eq!(high.edge_margin_px, QuakeSettings::MAX_EDGE_MARGIN_PX);
    }

    #[test]
    fn quake_layout_presets_modes_and_legacy_config_compat() {
        assert_eq!(QuakeEdge::Top.next(), QuakeEdge::Bottom);
        assert_eq!(QuakeEdge::Bottom.next(), QuakeEdge::Left);
        assert_eq!(QuakeEdge::Left.next(), QuakeEdge::Right);
        assert_eq!(QuakeEdge::Right.next(), QuakeEdge::Top);

        assert!(QuakeTabBarMode::Always.shows_for_tab_count(0));
        assert!(QuakeTabBarMode::Always.shows_for_tab_count(1));
        assert!(!QuakeTabBarMode::MultipleTabs.shows_for_tab_count(1));
        assert!(QuakeTabBarMode::MultipleTabs.shows_for_tab_count(2));
        assert!(!QuakeTabBarMode::Hidden.shows_for_tab_count(5));

        assert!(QuakeStatusBarMode::Full.is_visible());
        assert!(!QuakeStatusBarMode::Full.is_minimal());
        assert!(QuakeStatusBarMode::Minimal.is_visible());
        assert!(QuakeStatusBarMode::Minimal.is_minimal());
        assert!(!QuakeStatusBarMode::Hidden.is_visible());

        for preset in QuakeLayoutPreset::ALL {
            let layout = preset.layout();
            assert_eq!(layout.matching_preset(), Some(preset));
        }

        let mut custom = QuakeLayoutPreset::Standard.layout();
        custom.swap_bars = true;
        assert_eq!(custom.matching_preset(), None);

        let legacy_quake: AppConfig = toml::from_str(
            "[window.quake]\nenabled = true\nedge = \"bottom\"\nheight_percent = 40\n",
        )
        .unwrap();
        assert!(legacy_quake.window.quake.enabled);
        assert_eq!(legacy_quake.window.quake.edge, QuakeEdge::Bottom);
        assert_eq!(legacy_quake.window.quake.height_percent, 40);
        assert_eq!(legacy_quake.window.quake.width_percent, 100);
        assert_eq!(legacy_quake.window.quake.edge_margin_px, 0);
        assert!(!legacy_quake.window.quake.hide_dock_icon);
        assert_eq!(
            legacy_quake.window.quake.layout,
            QuakeLayoutSettings::default()
        );
    }

    #[test]
    fn legacy_config_without_window_section_uses_defaults() {
        let cfg: AppConfig = toml::from_str("[terminal]\nfont_size = 14.0\n").unwrap();
        assert_eq!(cfg.window, WindowSettings::default());
        assert_eq!(
            cfg.window.resolved_startup_size(),
            (
                WindowSettings::DEFAULT_STARTUP_WIDTH,
                WindowSettings::DEFAULT_STARTUP_HEIGHT,
                false
            )
        );
    }

    #[test]
    fn startup_window_size_modes_clamping_and_memorization() {
        let mut ws = WindowSettings::default();
        assert_eq!(ws.startup_size_mode, WindowStartupSizeMode::RememberLast);
        assert_eq!(ws.resolved_startup_size(), (1240, 780, false));

        // Recording a resized window updates remembered dimensions and resolves immediately.
        assert!(ws.record_remembered_size(1520, 910, false));
        assert!(!ws.record_remembered_size(1520, 910, false));
        assert_eq!(ws.resolved_startup_size(), (1520, 910, false));

        // Maximized state is preserved while keeping normal restore dimensions.
        assert!(ws.record_remembered_size(1520, 910, true));
        assert_eq!(ws.resolved_startup_size(), (1520, 910, true));

        // Custom mode ignores memorized size and always starts windowed at startup_width x height.
        ws.startup_size_mode = WindowStartupSizeMode::Custom;
        ws.startup_width = 1600;
        ws.startup_height = 1000;
        assert_eq!(ws.resolved_startup_size(), (1600, 1000, false));

        // Maximized mode starts maximized with custom restore dimensions.
        ws.startup_size_mode = WindowStartupSizeMode::Maximized;
        assert_eq!(ws.resolved_startup_size(), (1600, 1000, true));

        // Out-of-range dimensions clamp safely to workspace bounds.
        let extreme = WindowSettings {
            startup_size_mode: WindowStartupSizeMode::RememberLast,
            startup_width: 100,
            startup_height: 9999,
            remembered_width: Some(200),
            remembered_height: Some(20000),
            remembered_maximized: false,
            ..WindowSettings::default()
        }
        .clamped();
        assert_eq!(extreme.startup_width, WindowSettings::MIN_STARTUP_WIDTH);
        assert_eq!(extreme.startup_height, WindowSettings::MAX_STARTUP_HEIGHT);
        assert_eq!(
            extreme.remembered_width,
            Some(WindowSettings::MIN_STARTUP_WIDTH)
        );
        assert_eq!(
            extreme.remembered_height,
            Some(WindowSettings::MAX_STARTUP_HEIGHT)
        );

        // Clearing remembered size falls back to custom startup dimensions.
        ws.startup_size_mode = WindowStartupSizeMode::RememberLast;
        assert!(ws.clear_remembered_size());
        assert!(!ws.clear_remembered_size());
        assert_eq!(ws.resolved_startup_size(), (1600, 1000, false));
    }
}
