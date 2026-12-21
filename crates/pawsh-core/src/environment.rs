//! Visual Environment Isolation descriptors (`prod`, `staging`, `dev`, `testing`, `sandbox`,
//! or custom tags) used to tint top-bars, highlight borders, and render subtle watermarks so
//! operators never confuse production hosts with development terminals.

use crate::color::RgbColor;
use serde::{Deserialize, Serialize};

/// Visual styling applied to a window/pane whose active session carries a matching environment tag.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvironmentVisualStyle {
    /// Canonical lowercase slug (e.g. `"prod"`, `"staging"`, `"dev"`, `"testing"`, `"sandbox"`).
    pub id: String,
    /// Short uppercase badge label shown in titlebar/headers (e.g. `"PRODUCTION"`).
    pub label: String,
    /// Optional RGB wash blended onto the window top bar.
    pub titlebar_tint: Option<RgbColor>,
    /// Opacity of `titlebar_tint` (`0.0..=0.65`).
    pub titlebar_tint_alpha: f32,
    /// Optional highlighted border color around the window/pane.
    pub border_color: Option<RgbColor>,
    /// Border thickness in logical pixels (`0.0..=6.0`).
    pub border_width_px: f32,
    /// Optional subtle non-interactive watermark rendered inside the terminal viewport.
    pub watermark_text: Option<String>,
    /// Watermark opacity (`0.0..=0.20`, kept subtle to preserve terminal contrast).
    pub watermark_opacity: f32,
    /// Optional accent color for tab pills carrying this environment tag.
    pub tab_accent: Option<RgbColor>,
    /// Safety guard: prompts before broadcasting commands into sessions tagged with this environment.
    pub require_broadcast_confirm: bool,
}

impl Default for EnvironmentVisualStyle {
    fn default() -> Self {
        Self::dev()
    }
}

impl EnvironmentVisualStyle {
    pub const MAX_TITLEBAR_TINT_ALPHA: f32 = 0.65;
    pub const MAX_BORDER_WIDTH_PX: f32 = 6.0;
    pub const MAX_WATERMARK_OPACITY: f32 = 0.20;

    /// High-visibility red Production isolation preset with broadcast confirmation guard.
    pub fn prod() -> Self {
        Self {
            id: "prod".to_string(),
            label: "PRODUCTION".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0xDC2626)),
            titlebar_tint_alpha: 0.26,
            border_color: Some(RgbColor::from_u32(0xEF4444)),
            border_width_px: 2.0,
            watermark_text: Some("PRODUCTION".to_string()),
            watermark_opacity: 0.055,
            tab_accent: Some(RgbColor::from_u32(0xF87171)),
            require_broadcast_confirm: true,
        }
    }

    /// Amber Staging isolation preset.
    pub fn staging() -> Self {
        Self {
            id: "staging".to_string(),
            label: "STAGING".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0xD97706)),
            titlebar_tint_alpha: 0.20,
            border_color: Some(RgbColor::from_u32(0xF59E0B)),
            border_width_px: 1.5,
            watermark_text: Some("STAGING".to_string()),
            watermark_opacity: 0.045,
            tab_accent: Some(RgbColor::from_u32(0xFBBF24)),
            require_broadcast_confirm: false,
        }
    }

    /// Emerald Development preset.
    pub fn dev() -> Self {
        Self {
            id: "dev".to_string(),
            label: "DEV".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0x059669)),
            titlebar_tint_alpha: 0.14,
            border_color: Some(RgbColor::from_u32(0x10B981)),
            border_width_px: 1.0,
            watermark_text: Some("DEV".to_string()),
            watermark_opacity: 0.035,
            tab_accent: Some(RgbColor::from_u32(0x34D399)),
            require_broadcast_confirm: false,
        }
    }

    /// Violet Testing / QA preset.
    pub fn testing() -> Self {
        Self {
            id: "testing".to_string(),
            label: "TESTING".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0x7C3AED)),
            titlebar_tint_alpha: 0.16,
            border_color: Some(RgbColor::from_u32(0x8B5CF6)),
            border_width_px: 1.0,
            watermark_text: Some("TESTING".to_string()),
            watermark_opacity: 0.04,
            tab_accent: Some(RgbColor::from_u32(0xA78BFA)),
            require_broadcast_confirm: false,
        }
    }

    /// Cyan Sandbox / Ephemeral preset.
    pub fn sandbox() -> Self {
        Self {
            id: "sandbox".to_string(),
            label: "SANDBOX".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0x0891B2)),
            titlebar_tint_alpha: 0.15,
            border_color: Some(RgbColor::from_u32(0x06B6D4)),
            border_width_px: 1.0,
            watermark_text: Some("SANDBOX".to_string()),
            watermark_opacity: 0.035,
            tab_accent: Some(RgbColor::from_u32(0x22D3EE)),
            require_broadcast_confirm: false,
        }
    }

    /// Returns all 5 built-in environment isolation presets in canonical order.
    pub fn builtin_presets() -> Vec<Self> {
        vec![
            Self::prod(),
            Self::staging(),
            Self::dev(),
            Self::testing(),
            Self::sandbox(),
        ]
    }

    /// Resolves a built-in preset by canonical ID or common alias (`"production"`, `"stage"`, `"qa"`, etc.).
    pub fn preset(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "prod" | "production" | "prd" => Some(Self::prod()),
            "staging" | "stage" | "stg" => Some(Self::staging()),
            "dev" | "development" => Some(Self::dev()),
            "testing" | "test" | "qa" => Some(Self::testing()),
            "sandbox" | "sbx" | "lab" => Some(Self::sandbox()),
            _ => None,
        }
    }

    /// Returns a copy with opacities and border widths clamped to legible bounds.
    pub fn clamped(&self) -> Self {
        let mut next = self.clone();
        next.titlebar_tint_alpha = clamp_finite(
            self.titlebar_tint_alpha,
            0.20,
            0.0,
            Self::MAX_TITLEBAR_TINT_ALPHA,
        );
        next.border_width_px =
            clamp_finite(self.border_width_px, 1.5, 0.0, Self::MAX_BORDER_WIDTH_PX);
        next.watermark_opacity = clamp_finite(
            self.watermark_opacity,
            0.04,
            0.0,
            Self::MAX_WATERMARK_OPACITY,
        );
        next
    }
}

/// Per-session visual watermark override (e.g. configured from a tab's context menu).
///
/// When present with `enabled == false`, explicitly suppresses any fallback
/// [`EnvironmentVisualStyle`] watermark for that session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionWatermark {
    pub enabled: bool,
    pub text: String,
    pub color: Option<RgbColor>,
    /// Opacity in `0.0..=0.35` (kept subtle so terminal text remains crisp).
    pub opacity: f32,
    /// Relative scale multiplier applied to the base watermark font size (`0.5..=2.5`).
    pub font_scale: f32,
}

impl Default for SessionWatermark {
    fn default() -> Self {
        Self {
            enabled: false,
            text: String::new(),
            color: None,
            opacity: Self::DEFAULT_OPACITY,
            font_scale: Self::DEFAULT_FONT_SCALE,
        }
    }
}

impl SessionWatermark {
    pub const DEFAULT_OPACITY: f32 = 0.06;
    pub const MAX_OPACITY: f32 = 0.35;
    pub const DEFAULT_FONT_SCALE: f32 = 1.0;
    pub const MIN_FONT_SCALE: f32 = 0.5;
    pub const MAX_FONT_SCALE: f32 = 2.5;

    /// Returns a copy with opacity and font scale clamped to safe visual bounds.
    pub fn clamped(&self) -> Self {
        let mut next = self.clone();
        next.opacity = clamp_finite(self.opacity, Self::DEFAULT_OPACITY, 0.0, Self::MAX_OPACITY);
        next.font_scale = clamp_finite(
            self.font_scale,
            Self::DEFAULT_FONT_SCALE,
            Self::MIN_FONT_SCALE,
            Self::MAX_FONT_SCALE,
        );
        next
    }

    /// Returns `true` when the watermark is enabled, has non-blank text, and visible opacity.
    #[inline]
    pub fn is_visible(&self) -> bool {
        self.enabled && !self.text.trim().is_empty() && self.opacity > 0.001
    }
}

#[inline]
fn clamp_finite(v: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback.clamp(min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_environment_presets_resolve_and_clamp() {
        assert_eq!(EnvironmentVisualStyle::builtin_presets().len(), 5);
        let prod = EnvironmentVisualStyle::preset("PRODUCTION").unwrap();
        assert_eq!(prod.id, "prod");
        assert!(prod.require_broadcast_confirm);
        assert_eq!(EnvironmentVisualStyle::preset("stg").unwrap().id, "staging");
        assert_eq!(EnvironmentVisualStyle::preset("qa").unwrap().id, "testing");
        assert!(EnvironmentVisualStyle::preset("unknown").is_none());

        let mut extreme = prod;
        extreme.titlebar_tint_alpha = 9.0;
        extreme.border_width_px = -5.0;
        extreme.watermark_opacity = f32::NAN;
        let c = extreme.clamped();
        assert_eq!(
            c.titlebar_tint_alpha,
            EnvironmentVisualStyle::MAX_TITLEBAR_TINT_ALPHA
        );
        assert_eq!(c.border_width_px, 0.0);
        assert!((c.watermark_opacity - 0.04).abs() < 1e-6);
    }

    #[test]
    fn session_watermark_defaults_and_clamping() {
        let default_wm = SessionWatermark::default();
        assert!(!default_wm.enabled);
        assert!(!default_wm.is_visible());
        assert!((default_wm.opacity - SessionWatermark::DEFAULT_OPACITY).abs() < 1e-6);
        assert!((default_wm.font_scale - SessionWatermark::DEFAULT_FONT_SCALE).abs() < 1e-6);

        let extreme = SessionWatermark {
            enabled: true,
            text: "PROD-DB".to_string(),
            color: Some(RgbColor::from_u32(0xEF4444)),
            opacity: 5.0,
            font_scale: f32::NAN,
        };
        let clamped = extreme.clamped();
        assert!(clamped.is_visible());
        assert!((clamped.opacity - SessionWatermark::MAX_OPACITY).abs() < 1e-6);
        assert!((clamped.font_scale - SessionWatermark::DEFAULT_FONT_SCALE).abs() < 1e-6);

        let tiny_scale = SessionWatermark {
            enabled: true,
            text: "   ".to_string(),
            color: None,
            opacity: -1.0,
            font_scale: 0.1,
        }
        .clamped();
        assert!(!tiny_scale.is_visible());
        assert_eq!(tiny_scale.opacity, 0.0);
        assert!((tiny_scale.font_scale - SessionWatermark::MIN_FONT_SCALE).abs() < 1e-6);
    }
}
