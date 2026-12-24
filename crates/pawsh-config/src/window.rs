//! Core window management and Quake drop-down settings persisted under `[window]` in `config.toml`.

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// Screen edge from which the Quake drop-down terminal window appears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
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

/// Configuration for the Quake-style global hotkey drop-down terminal (`[window.quake]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
            monitor: self.monitor.sanitized(),
            layout: self.layout.clone(),
        }
    }
}

/// Persisted core window management settings (`[window]` in `config.toml`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSettings {
    /// Keep Pawsh windows pinned above regular desktop windows (default `false`).
    pub always_on_top: bool,
    /// Hide/minimize Pawsh to the OS system tray or menu bar instead of taskbar (default `false`).
    pub minimize_to_tray: bool,
    /// Global hotkey Quake drop-down window settings (`[window.quake]`).
    pub quake: QuakeSettings,
}

impl WindowSettings {
    /// Returns a sanitized copy with nested [`QuakeSettings`] clamped.
    pub fn clamped(&self) -> Self {
        Self {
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
        assert_eq!(def.quake.monitor, QuakeMonitor::Active);

        for monitor in [
            QuakeMonitor::Active,
            QuakeMonitor::Primary,
            QuakeMonitor::Index(2),
            QuakeMonitor::Named("Built-in Retina Display".to_string()),
        ] {
            let cfg = AppConfig {
                window: WindowSettings {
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
        assert_eq!(
            legacy_quake.window.quake.layout,
            QuakeLayoutSettings::default()
        );
    }

    #[test]
    fn legacy_config_without_window_section_uses_defaults() {
        let cfg: AppConfig = toml::from_str("[terminal]\nfont_size = 14.0\n").unwrap();
        assert_eq!(cfg.window, WindowSettings::default());
    }
}
