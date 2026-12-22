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
    /// Automatically hide the Quake window when it loses OS focus (default `true`).
    pub hide_on_blur: bool,
    /// Target monitor (`"active"`, `"primary"`, monitor index, or OS display name).
    pub monitor: QuakeMonitor,
}

impl Default for QuakeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hotkey: Self::DEFAULT_HOTKEY.to_string(),
            edge: QuakeEdge::Top,
            height_percent: Self::DEFAULT_HEIGHT_PERCENT,
            hide_on_blur: true,
            monitor: QuakeMonitor::Active,
        }
    }
}

impl QuakeSettings {
    pub const MIN_HEIGHT_PERCENT: u8 = 15;
    pub const MAX_HEIGHT_PERCENT: u8 = 100;
    pub const DEFAULT_HEIGHT_PERCENT: u8 = 45;
    pub const DEFAULT_HOTKEY: &'static str = "ctrl-`";

    /// Returns a clamped copy with valid height bounds, non-empty hotkey, and sanitized monitor.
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
            hide_on_blur: self.hide_on_blur,
            monitor: self.monitor.sanitized(),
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
                        hide_on_blur: false,
                        monitor,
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
            monitor: QuakeMonitor::Named("  primary ".to_string()),
            ..QuakeSettings::default()
        }
        .clamped();
        assert_eq!(low.hotkey, QuakeSettings::DEFAULT_HOTKEY);
        assert_eq!(low.height_percent, QuakeSettings::MIN_HEIGHT_PERCENT);
        assert_eq!(low.monitor, QuakeMonitor::Primary);

        let high = QuakeSettings {
            height_percent: 250,
            ..QuakeSettings::default()
        }
        .clamped();
        assert_eq!(high.height_percent, QuakeSettings::MAX_HEIGHT_PERCENT);
    }

    #[test]
    fn legacy_config_without_window_section_uses_defaults() {
        let cfg: AppConfig = toml::from_str("[terminal]\nfont_size = 14.0\n").unwrap();
        assert_eq!(cfg.window, WindowSettings::default());
    }
}
