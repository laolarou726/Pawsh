//! Persistent configuration schema and curated color presets for `pawsh.tabs`.

use crate::i18n::TabsKey;
use pawsh_core::SessionWatermark;
use serde::{Deserialize, Serialize};

/// Visual indicator rendered on unfocused tabs that have received background terminal output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateHintStyle {
    /// Subtle glowing accent dot on the unfocused tab pill.
    #[default]
    Dot,
    /// Accent dot paired with a soft top/border accent highlight.
    Ring,
    /// Compact unread pill badge on the unfocused tab.
    Badge,
    /// Disable unfocused tab activity hints entirely.
    Off,
}

impl UpdateHintStyle {
    pub const ALL: [Self; 4] = [Self::Off, Self::Dot, Self::Ring, Self::Badge];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Dot => 1,
            Self::Ring => 2,
            Self::Badge => 3,
        }
    }

    #[inline]
    pub const fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Off,
            2 => Self::Ring,
            3 => Self::Badge,
            _ => Self::Dot,
        }
    }

    #[inline]
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Curated Chrome-inspired color swatch usable for tabs, tab groups, and session watermarks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabColorPreset {
    pub id: &'static str,
    pub hex: &'static str,
    pub label_key: &'static str,
}

impl TabColorPreset {
    /// Typed i18n message key for this preset swatch's display label.
    #[inline]
    pub const fn message_key(&self) -> TabsKey {
        match self.id.as_bytes() {
            b"blue" => TabsKey::ColorBlue,
            b"indigo" => TabsKey::ColorIndigo,
            b"violet" => TabsKey::ColorViolet,
            b"rose" => TabsKey::ColorRose,
            b"amber" => TabsKey::ColorAmber,
            b"emerald" => TabsKey::ColorEmerald,
            b"cyan" => TabsKey::ColorCyan,
            _ => TabsKey::ColorSlate,
        }
    }
}

pub const TAB_COLOR_PRESETS: &[TabColorPreset] = &[
    TabColorPreset {
        id: "blue",
        hex: "#3B82F6",
        label_key: "tabs.color.blue",
    },
    TabColorPreset {
        id: "indigo",
        hex: "#6366F1",
        label_key: "tabs.color.indigo",
    },
    TabColorPreset {
        id: "violet",
        hex: "#8B5CF6",
        label_key: "tabs.color.violet",
    },
    TabColorPreset {
        id: "rose",
        hex: "#F43F5E",
        label_key: "tabs.color.rose",
    },
    TabColorPreset {
        id: "amber",
        hex: "#F59E0B",
        label_key: "tabs.color.amber",
    },
    TabColorPreset {
        id: "emerald",
        hex: "#10B981",
        label_key: "tabs.color.emerald",
    },
    TabColorPreset {
        id: "cyan",
        hex: "#06B6D4",
        label_key: "tabs.color.cyan",
    },
    TabColorPreset {
        id: "slate",
        hex: "#64748B",
        label_key: "tabs.color.slate",
    },
];

/// Serializable configuration for `pawsh.tabs` persisted under `[plugins.settings."pawsh.tabs"]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabsConfig {
    pub update_hint_style: UpdateHintStyle,
    pub animate_tabs: bool,
    pub compact_pinned_tabs: bool,
    pub show_sidebar_button: bool,
    pub sidebar_open_by_default: bool,
    pub sidebar_width: f32,
    pub default_watermark_opacity: f32,
    pub default_watermark_scale: f32,
    pub default_watermark_color: Option<String>,
}

impl Default for TabsConfig {
    fn default() -> Self {
        Self {
            update_hint_style: UpdateHintStyle::Dot,
            animate_tabs: true,
            compact_pinned_tabs: true,
            show_sidebar_button: true,
            sidebar_open_by_default: false,
            sidebar_width: Self::DEFAULT_SIDEBAR_WIDTH,
            default_watermark_opacity: SessionWatermark::DEFAULT_OPACITY,
            default_watermark_scale: SessionWatermark::DEFAULT_FONT_SCALE,
            default_watermark_color: None,
        }
    }
}

impl TabsConfig {
    pub const MIN_SIDEBAR_WIDTH: f32 = 196.0;
    pub const MAX_SIDEBAR_WIDTH: f32 = 380.0;
    pub const DEFAULT_SIDEBAR_WIDTH: f32 = 248.0;

    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self.clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }

    pub fn clamped(&self) -> Self {
        let mut next = self.clone();
        next.sidebar_width = clamp_finite(
            self.sidebar_width,
            Self::DEFAULT_SIDEBAR_WIDTH,
            Self::MIN_SIDEBAR_WIDTH,
            Self::MAX_SIDEBAR_WIDTH,
        );
        next.default_watermark_opacity = clamp_finite(
            self.default_watermark_opacity,
            SessionWatermark::DEFAULT_OPACITY,
            0.0,
            SessionWatermark::MAX_OPACITY,
        );
        next.default_watermark_scale = clamp_finite(
            self.default_watermark_scale,
            SessionWatermark::DEFAULT_FONT_SCALE,
            SessionWatermark::MIN_FONT_SCALE,
            SessionWatermark::MAX_FONT_SCALE,
        );
        next.default_watermark_color = self.default_watermark_color.as_ref().and_then(|c| {
            let trimmed = c.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        });
        next
    }
}

#[inline]
fn clamp_finite(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback.clamp(min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrips_and_clamps_bounds() {
        let cfg = TabsConfig {
            update_hint_style: UpdateHintStyle::Ring,
            animate_tabs: false,
            compact_pinned_tabs: false,
            show_sidebar_button: true,
            sidebar_open_by_default: true,
            sidebar_width: 999.0,
            default_watermark_opacity: 4.0,
            default_watermark_scale: f32::NAN,
            default_watermark_color: Some("  #3B82F6 ".to_string()),
        };
        let toml_val = cfg.to_toml();
        let parsed = TabsConfig::from_toml(Some(&toml_val));
        assert_eq!(parsed.update_hint_style, UpdateHintStyle::Ring);
        assert!(!parsed.animate_tabs);
        assert_eq!(parsed.sidebar_width, TabsConfig::MAX_SIDEBAR_WIDTH);
        assert_eq!(
            parsed.default_watermark_opacity,
            SessionWatermark::MAX_OPACITY
        );
        assert_eq!(
            parsed.default_watermark_scale,
            SessionWatermark::DEFAULT_FONT_SCALE
        );
        assert_eq!(parsed.default_watermark_color.as_deref(), Some("#3B82F6"));
    }
}
