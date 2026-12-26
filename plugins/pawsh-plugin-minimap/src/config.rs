//! Persisted configuration schema for `pawsh.minimap` (`[plugins.settings."pawsh.minimap"]`).

use pawsh_core::ScrollbarMode;
use serde::{Deserialize, Serialize};

const fn default_true() -> bool {
    true
}

/// User preferences for terminal scrollbar style & GPU minimap overview.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MinimapConfig {
    /// Active scrollbar mode (`Standard` or `Minimap`).
    pub mode: ScrollbarMode,
    /// Minimap rail width in logical pixels (`48.0..=112.0`, default `72.0`).
    pub width_px: f32,
    /// Minimap visual opacity (`0.25..=1.0`, default `0.85`).
    pub opacity: f32,
    /// Render search match markers along the minimap track when Console Search is active.
    #[serde(default = "default_true")]
    pub show_search_markers: bool,
    /// Render OSC 133 prompt mark ticks along the minimap rail.
    #[serde(default = "default_true")]
    pub show_prompt_markers: bool,
    /// When `true`, reserves right-edge space so terminal columns wrap before the minimap rail;
    /// when `false`, paints the minimap as a translucent overlay without altering column width.
    #[serde(default = "default_true")]
    pub reserve_space: bool,
}

impl Default for MinimapConfig {
    fn default() -> Self {
        Self {
            mode: ScrollbarMode::Standard,
            width_px: Self::DEFAULT_WIDTH_PX,
            opacity: Self::DEFAULT_OPACITY,
            show_search_markers: true,
            show_prompt_markers: true,
            reserve_space: true,
        }
    }
}

impl MinimapConfig {
    pub const MIN_WIDTH_PX: f32 = 48.0;
    pub const MAX_WIDTH_PX: f32 = 112.0;
    pub const DEFAULT_WIDTH_PX: f32 = 72.0;

    pub const MIN_OPACITY: f32 = 0.25;
    pub const MAX_OPACITY: f32 = 1.0;
    pub const DEFAULT_OPACITY: f32 = 0.85;

    pub fn clamped(self) -> Self {
        Self {
            mode: self.mode,
            width_px: if self.width_px.is_finite() {
                self.width_px.clamp(Self::MIN_WIDTH_PX, Self::MAX_WIDTH_PX)
            } else {
                Self::DEFAULT_WIDTH_PX
            },
            opacity: if self.opacity.is_finite() {
                self.opacity.clamp(Self::MIN_OPACITY, Self::MAX_OPACITY)
            } else {
                Self::DEFAULT_OPACITY
            },
            show_search_markers: self.show_search_markers,
            show_prompt_markers: self.show_prompt_markers,
            reserve_space: self.reserve_space,
        }
    }

    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        raw.and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn to_toml(self) -> toml::Value {
        toml::Value::try_from(self.clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimap_config_defaults_clamps_and_roundtrips() {
        let def = MinimapConfig::from_toml(None);
        assert_eq!(def.mode, ScrollbarMode::Standard);
        assert!((def.width_px - 72.0).abs() < 0.01);
        assert!((def.opacity - 0.85).abs() < 0.01);
        assert!(def.show_search_markers);
        assert!(def.show_prompt_markers);
        assert!(def.reserve_space);

        let extreme = MinimapConfig {
            mode: ScrollbarMode::Minimap,
            width_px: 500.0,
            opacity: 0.01,
            show_search_markers: false,
            show_prompt_markers: false,
            reserve_space: false,
        }
        .clamped();
        assert_eq!(extreme.width_px, MinimapConfig::MAX_WIDTH_PX);
        assert_eq!(extreme.opacity, MinimapConfig::MIN_OPACITY);

        let reloaded = MinimapConfig::from_toml(Some(&extreme.to_toml()));
        assert_eq!(reloaded, extreme);
    }
}
