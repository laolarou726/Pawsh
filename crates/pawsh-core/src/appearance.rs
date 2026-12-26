//! Shared per-profile, per-host, and environment-isolation terminal appearance overrides
//! and deterministic inheritance resolution (`P2.3`).
//!
//! Lives in `pawsh-core` (Layer 0) so `pawsh-config`, `pawsh-term`, `pawsh-ssh`, `pawsh-ui`,
//! `pawsh-app`, and all plugins share one exact schema with zero circular dependencies.

use crate::color::RgbColor;
use crate::environment::EnvironmentVisualStyle;
use crate::fs::{env_home_dir, expand_tilde_with_home};
use crate::num::clamp_finite;
use crate::terminal::CursorShape;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Scaling and alignment mode for a per-profile or per-host terminal background image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundImageFit {
    #[default]
    Cover,
    Contain,
    Fill,
    Tile,
    Center,
}

impl BackgroundImageFit {
    pub const ALL: [Self; 5] = [
        Self::Cover,
        Self::Contain,
        Self::Fill,
        Self::Tile,
        Self::Center,
    ];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Cover => 0,
            Self::Contain => 1,
            Self::Fill => 2,
            Self::Tile => 3,
            Self::Center => 4,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Contain,
            2 => Self::Fill,
            3 => Self::Tile,
            4 => Self::Center,
            _ => Self::Cover,
        }
    }
}

/// Canonicalizes an optional `f32` into a total-equality bit pattern (`-0.0 -> +0.0`,
/// any `NaN` -> `f32::NAN.to_bits()`) so [`AppearanceOverrides`] can implement `Eq` soundly.
#[inline]
fn canonical_opt_f32_bits(value: Option<f32>) -> Option<u32> {
    value.map(|v| {
        if v.is_nan() {
            f32::NAN.to_bits()
        } else if v == 0.0 {
            0.0_f32.to_bits()
        } else {
            v.to_bits()
        }
    })
}

/// Optional per-profile or per-host appearance overrides layered on top of global settings.
///
/// Every `None` field cleanly inherits the live global setting, so updating a global setting
/// (such as font size or active theme) immediately updates every open pane that did not
/// explicitly override that field while preserving explicit overrides.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceOverrides {
    /// Optional theme ID or display name override (e.g. `"tokyo-night"`, `"dracula"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// Optional primary terminal font family override (prepended ahead of global fallbacks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    /// Optional terminal font size override in points (`9.0..=32.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    /// Optional terminal line height multiplier override (`1.00..=1.80`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
    /// Optional cursor shape override (`block`, `bar`, `underline`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_shape: Option<CursorShape>,
    /// Optional cursor blink toggle override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_blink: Option<bool>,
    /// Optional terminal canvas opacity override (`0.0..=1.0`, forced to `1.0` under High Contrast).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    /// Optional pane background image file path (supports leading `~` expansion via `pawsh_core::fs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_image: Option<String>,
    /// Optional pane background image opacity (`0.0..=1.0`; defaults to `0.35` when image is set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_image_opacity: Option<f32>,
    /// Optional pane background image scaling mode (`cover`, `contain`, `fill`, `tile`, `center`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_image_fit: Option<BackgroundImageFit>,
}

impl PartialEq for AppearanceOverrides {
    fn eq(&self, other: &Self) -> bool {
        self.theme == other.theme
            && self.font_family == other.font_family
            && canonical_opt_f32_bits(self.font_size) == canonical_opt_f32_bits(other.font_size)
            && canonical_opt_f32_bits(self.line_height) == canonical_opt_f32_bits(other.line_height)
            && self.cursor_shape == other.cursor_shape
            && self.cursor_blink == other.cursor_blink
            && canonical_opt_f32_bits(self.opacity) == canonical_opt_f32_bits(other.opacity)
            && self.background_image == other.background_image
            && canonical_opt_f32_bits(self.background_image_opacity)
                == canonical_opt_f32_bits(other.background_image_opacity)
            && self.background_image_fit == other.background_image_fit
    }
}

impl Eq for AppearanceOverrides {}

fn sanitize_opt_string(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .map(ToString::to_string)
}

fn clamp_opt_f32(raw: Option<f32>, min: f32, max: f32) -> Option<f32> {
    raw.filter(|v| v.is_finite()).map(|v| v.clamp(min, max))
}

impl AppearanceOverrides {
    pub const MIN_FONT_SIZE: f32 = 9.0;
    pub const MAX_FONT_SIZE: f32 = 32.0;

    pub const MIN_LINE_HEIGHT: f32 = 1.00;
    pub const MAX_LINE_HEIGHT: f32 = 1.80;

    pub const MIN_OPACITY: f32 = 0.0;
    pub const MAX_OPACITY: f32 = 1.0;

    pub const DEFAULT_BACKGROUND_IMAGE_OPACITY: f32 = 0.35;

    /// Returns a sanitized copy with trimmed strings, blank/control strings stripped to `None`,
    /// and all numeric bounds clamped to valid ranges.
    #[must_use]
    pub fn clamped(&self) -> Self {
        let background_image = sanitize_opt_string(self.background_image.as_deref());
        let background_image_opacity = clamp_opt_f32(
            self.background_image_opacity,
            Self::MIN_OPACITY,
            Self::MAX_OPACITY,
        );
        Self {
            theme: sanitize_opt_string(self.theme.as_deref()),
            font_family: sanitize_opt_string(self.font_family.as_deref()),
            font_size: clamp_opt_f32(self.font_size, Self::MIN_FONT_SIZE, Self::MAX_FONT_SIZE),
            line_height: clamp_opt_f32(
                self.line_height,
                Self::MIN_LINE_HEIGHT,
                Self::MAX_LINE_HEIGHT,
            ),
            cursor_shape: self.cursor_shape,
            cursor_blink: self.cursor_blink,
            opacity: clamp_opt_f32(self.opacity, Self::MIN_OPACITY, Self::MAX_OPACITY),
            background_image,
            background_image_opacity,
            background_image_fit: self.background_image_fit,
        }
    }

    /// Returns `true` when every override field is unset (or blank after clamping).
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        let c = self.clamped();
        c.theme.is_none()
            && c.font_family.is_none()
            && c.font_size.is_none()
            && c.line_height.is_none()
            && c.cursor_shape.is_none()
            && c.cursor_blink.is_none()
            && c.opacity.is_none()
            && c.background_image.is_none()
            && c.background_image_opacity.is_none()
            && c.background_image_fit.is_none()
    }

    /// Returns `None` if all fields are unset after sanitization, or `Some(clamped)` otherwise.
    #[must_use]
    pub fn normalized(&self) -> Option<Self> {
        let c = self.clamped();
        if c.theme.is_none()
            && c.font_family.is_none()
            && c.font_size.is_none()
            && c.line_height.is_none()
            && c.cursor_shape.is_none()
            && c.cursor_blink.is_none()
            && c.opacity.is_none()
            && c.background_image.is_none()
            && c.background_image_opacity.is_none()
            && c.background_image_fit.is_none()
        {
            None
        } else {
            Some(c)
        }
    }

    /// Counts how many primary appearance attributes are actively overridden.
    #[must_use]
    pub fn override_count(&self) -> usize {
        let c = self.clamped();
        usize::from(c.theme.is_some())
            + usize::from(c.font_family.is_some())
            + usize::from(c.font_size.is_some())
            + usize::from(c.line_height.is_some())
            + usize::from(c.cursor_shape.is_some())
            + usize::from(c.cursor_blink.is_some())
            + usize::from(c.opacity.is_some())
            + usize::from(c.background_image.is_some())
    }

    /// Resolves `self.background_image` into an expanded [`PathBuf`] (expanding leading `~`
    /// via `pawsh_core::fs::env_home_dir`).
    #[must_use]
    pub fn resolved_background_image_path(&self) -> Option<PathBuf> {
        let home = env_home_dir();
        self.resolved_background_image_path_with_home(home.as_deref())
    }

    /// Resolves `self.background_image` using an explicit `home_dir` for deterministic `~` expansion.
    #[must_use]
    pub fn resolved_background_image_path_with_home(
        &self,
        home_dir: Option<&Path>,
    ) -> Option<PathBuf> {
        let raw = sanitize_opt_string(self.background_image.as_deref())?;
        Some(expand_tilde_with_home(Path::new(&raw), home_dir))
    }

    /// Layers `self` on top of `base`, preferring `self`'s fields whenever `Some`.
    #[must_use]
    pub fn merged_over(&self, base: &Self) -> Self {
        let top = self.clamped();
        let low = base.clamped();
        Self {
            theme: top.theme.or(low.theme),
            font_family: top.font_family.or(low.font_family),
            font_size: top.font_size.or(low.font_size),
            line_height: top.line_height.or(low.line_height),
            cursor_shape: top.cursor_shape.or(low.cursor_shape),
            cursor_blink: top.cursor_blink.or(low.cursor_blink),
            opacity: top.opacity.or(low.opacity),
            background_image: top.background_image.or(low.background_image),
            background_image_opacity: top
                .background_image_opacity
                .or(low.background_image_opacity),
            background_image_fit: top.background_image_fit.or(low.background_image_fit),
        }
    }

    /// Resolves effective terminal appearance from `global` baseline and `self` overrides
    /// without any environment-isolation layer.
    #[must_use]
    pub fn resolve(&self, global: &GlobalAppearanceBaseline) -> ResolvedAppearance {
        self.resolve_with_env_and_home(global, None, env_home_dir().as_deref())
    }

    /// Resolves effective terminal appearance following strict precedence:
    /// `global` < `self` (profile / SSH host overrides) < `env_style` (optional env-isolation
    /// auto-theme & subtle background tint).
    ///
    /// When `global.high_contrast` is `true` (OS or manual High Contrast theme active),
    /// env-isolation theme switches, background tint washes, and translucency are suppressed
    /// so WCAG AAA contrast is never degraded.
    #[must_use]
    pub fn resolve_with_env(
        &self,
        global: &GlobalAppearanceBaseline,
        env_style: Option<&EnvironmentVisualStyle>,
    ) -> ResolvedAppearance {
        self.resolve_with_env_and_home(global, env_style, env_home_dir().as_deref())
    }

    /// Deterministic variant of [`Self::resolve_with_env`] accepting an explicit `home_dir` for
    /// `~` expansion (used in unit tests).
    #[must_use]
    pub fn resolve_with_env_and_home(
        &self,
        global: &GlobalAppearanceBaseline,
        env_style: Option<&EnvironmentVisualStyle>,
        home_dir: Option<&Path>,
    ) -> ResolvedAppearance {
        let ov = self.clamped();

        // Layer 1 (global) -> Layer 2 (profile/SSH override)
        let mut theme_id = ov
            .theme
            .clone()
            .unwrap_or_else(|| global.theme_id.trim().to_string());
        let mut theme_overridden = ov.theme.is_some();

        let (font_family, font_family_overridden) = match ov.font_family {
            Some(ref fam) => (fam.clone(), true),
            None => (global.font_family.clone(), false),
        };

        let font_size = ov.font_size.unwrap_or_else(|| {
            clamp_finite(
                global.font_size,
                13.5,
                Self::MIN_FONT_SIZE,
                Self::MAX_FONT_SIZE,
            )
        });
        let line_height = ov.line_height.unwrap_or_else(|| {
            clamp_finite(
                global.line_height,
                1.28,
                Self::MIN_LINE_HEIGHT,
                Self::MAX_LINE_HEIGHT,
            )
        });
        let cursor_shape = ov.cursor_shape.unwrap_or(global.cursor_shape);
        let cursor_blink = ov.cursor_blink.unwrap_or(global.cursor_blink);

        let raw_opacity = ov.opacity.unwrap_or_else(|| {
            clamp_finite(global.opacity, 1.0, Self::MIN_OPACITY, Self::MAX_OPACITY)
        });
        let (opacity, opacity_overridden) = if global.high_contrast {
            (1.0, false)
        } else {
            (raw_opacity, ov.opacity.is_some())
        };

        let (background_image, background_image_overridden) = match ov.background_image {
            Some(ref raw) => (Some(expand_tilde_with_home(Path::new(raw), home_dir)), true),
            None => (
                global
                    .background_image
                    .as_deref()
                    .and_then(|s| sanitize_opt_string(Some(s)))
                    .map(|raw| expand_tilde_with_home(Path::new(&raw), home_dir)),
                false,
            ),
        };

        let background_image_opacity = ov.background_image_opacity.unwrap_or_else(|| {
            if background_image_overridden {
                Self::DEFAULT_BACKGROUND_IMAGE_OPACITY
            } else {
                clamp_finite(
                    global.background_image_opacity,
                    Self::DEFAULT_BACKGROUND_IMAGE_OPACITY,
                    Self::MIN_OPACITY,
                    Self::MAX_OPACITY,
                )
            }
        });
        let background_image_fit = ov
            .background_image_fit
            .unwrap_or(global.background_image_fit);

        // Layer 3 (env-isolation auto-theme & subtle background tint)
        // Strictly suppressed under High Contrast to preserve WCAG AAA contrast.
        let mut bg_tint: Option<RgbColor> = None;
        let mut bg_tint_alpha: f32 = 0.0;
        let mut env_theme_applied = false;

        if !global.high_contrast
            && let Some(env) = env_style
        {
            let env = env.clamped();
            if let Some(env_theme) = sanitize_opt_string(env.terminal_theme_id.as_deref()) {
                theme_id = env_theme;
                theme_overridden = true;
                env_theme_applied = true;
            }
            if let Some(tint_rgb) = env.terminal_bg_tint
                && env.terminal_bg_tint_alpha > 0.001
            {
                bg_tint = Some(tint_rgb);
                bg_tint_alpha = env.terminal_bg_tint_alpha;
            }
        }

        ResolvedAppearance {
            theme_id,
            theme_overridden,
            env_theme_applied,
            font_family,
            font_family_overridden,
            font_size,
            line_height,
            cursor_shape,
            cursor_blink,
            opacity,
            opacity_overridden,
            background_image,
            background_image_overridden,
            background_image_opacity,
            background_image_fit,
            bg_tint,
            bg_tint_alpha,
        }
    }
}

/// Snapshot of live global appearance settings fed into [`AppearanceOverrides::resolve`].
#[derive(Clone, Debug, PartialEq)]
pub struct GlobalAppearanceBaseline {
    pub theme_id: String,
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub cursor_shape: CursorShape,
    pub cursor_blink: bool,
    pub opacity: f32,
    pub background_image: Option<String>,
    pub background_image_opacity: f32,
    pub background_image_fit: BackgroundImageFit,
    /// `true` when OS or manual High Contrast theme is active.
    pub high_contrast: bool,
}

impl Default for GlobalAppearanceBaseline {
    fn default() -> Self {
        Self {
            theme_id: "core-dark".to_string(),
            font_family: "JetBrains Mono".to_string(),
            font_size: 13.5,
            line_height: 1.28,
            cursor_shape: CursorShape::Block,
            cursor_blink: true,
            opacity: 1.0,
            background_image: None,
            background_image_opacity: AppearanceOverrides::DEFAULT_BACKGROUND_IMAGE_OPACITY,
            background_image_fit: BackgroundImageFit::Cover,
            high_contrast: false,
        }
    }
}

/// Fully resolved per-pane terminal appearance computed from
/// `global < profile/SSH overrides < env-isolation`.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedAppearance {
    pub theme_id: String,
    /// `true` when `theme_id` came from a profile/SSH override or env-isolation auto-theme.
    pub theme_overridden: bool,
    /// `true` when `theme_id` was applied by env-isolation automatic theme switching.
    pub env_theme_applied: bool,
    pub font_family: String,
    /// `true` when `font_family` came from a profile/SSH override.
    pub font_family_overridden: bool,
    pub font_size: f32,
    pub line_height: f32,
    pub cursor_shape: CursorShape,
    pub cursor_blink: bool,
    pub opacity: f32,
    /// `true` when `opacity` was explicitly overridden on this profile/host.
    pub opacity_overridden: bool,
    pub background_image: Option<PathBuf>,
    /// `true` when `background_image` came from a profile/SSH override.
    pub background_image_overridden: bool,
    pub background_image_opacity: f32,
    pub background_image_fit: BackgroundImageFit,
    /// Optional subtle background wash RGB from env-isolation (always `None` under High Contrast).
    pub bg_tint: Option<RgbColor>,
    /// Opacity of `bg_tint` (`0.0..=EnvironmentVisualStyle::MAX_TERMINAL_BG_TINT_ALPHA`).
    pub bg_tint_alpha: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_overrides_serde_roundtrip_and_clamping() {
        let raw = AppearanceOverrides {
            theme: Some("  tokyo-night  ".to_string()),
            font_family: Some("  Fira Code ".to_string()),
            font_size: Some(99.0),
            line_height: Some(0.4),
            cursor_shape: Some(CursorShape::Beam),
            cursor_blink: Some(false),
            opacity: Some(1.5),
            background_image: Some("  ~/wallpapers/bg.png  ".to_string()),
            background_image_opacity: Some(-0.2),
            background_image_fit: Some(BackgroundImageFit::Contain),
        };
        let clamped = raw.clamped();
        assert_eq!(clamped.theme.as_deref(), Some("tokyo-night"));
        assert_eq!(clamped.font_family.as_deref(), Some("Fira Code"));
        assert_eq!(clamped.font_size, Some(AppearanceOverrides::MAX_FONT_SIZE));
        assert_eq!(
            clamped.line_height,
            Some(AppearanceOverrides::MIN_LINE_HEIGHT)
        );
        assert_eq!(clamped.cursor_shape, Some(CursorShape::Beam));
        assert_eq!(clamped.cursor_blink, Some(false));
        assert_eq!(clamped.opacity, Some(1.0));
        assert_eq!(
            clamped.background_image.as_deref(),
            Some("~/wallpapers/bg.png")
        );
        assert_eq!(clamped.background_image_opacity, Some(0.0));
        assert_eq!(
            clamped.background_image_fit,
            Some(BackgroundImageFit::Contain)
        );
        assert_eq!(clamped.override_count(), 8);

        let json = serde_json::to_string(&clamped).expect("serialize");
        let decoded: AppearanceOverrides = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded, clamped);
    }

    #[test]
    fn appearance_overrides_empty_and_non_finite_sanitize_cleanly() {
        let blank = AppearanceOverrides {
            theme: Some("   ".to_string()),
            font_family: Some("\t\n".to_string()),
            font_size: Some(f32::NAN),
            line_height: Some(f32::INFINITY),
            opacity: Some(f32::NEG_INFINITY),
            background_image: Some("bad\x07path".to_string()),
            ..AppearanceOverrides::default()
        };
        assert!(blank.is_empty());
        assert_eq!(blank.normalized(), None);

        // Legacy empty JSON object deserializes cleanly to default (all None).
        let legacy: AppearanceOverrides = serde_json::from_str("{}").expect("empty object");
        assert!(legacy.is_empty());
        assert_eq!(serde_json::to_string(&legacy).expect("ser"), "{}");
    }

    #[test]
    fn field_by_field_inheritance_updates_with_live_global_settings() {
        let mut global = GlobalAppearanceBaseline {
            theme_id: "pawsh-obsidian".to_string(),
            font_family: "JetBrains Mono".to_string(),
            font_size: 13.5,
            line_height: 1.28,
            cursor_shape: CursorShape::Block,
            cursor_blink: true,
            opacity: 0.92,
            background_image: None,
            background_image_opacity: 0.35,
            background_image_fit: BackgroundImageFit::Cover,
            high_contrast: false,
        };

        let overrides = AppearanceOverrides {
            theme: Some("dracula".to_string()),
            cursor_shape: Some(CursorShape::Underline),
            background_image: Some("~/bg.png".to_string()),
            ..AppearanceOverrides::default()
        };

        let home = Path::new("/Users/tester");
        let r1 = overrides.resolve_with_env_and_home(&global, None, Some(home));
        assert_eq!(r1.theme_id, "dracula");
        assert!(r1.theme_overridden);
        assert_eq!(r1.font_family, "JetBrains Mono");
        assert!(!r1.font_family_overridden);
        assert!((r1.font_size - 13.5).abs() < 0.001);
        assert!((r1.line_height - 1.28).abs() < 0.001);
        assert_eq!(r1.cursor_shape, CursorShape::Underline);
        assert!(r1.cursor_blink);
        assert!((r1.opacity - 0.92).abs() < 0.001);
        assert!(!r1.opacity_overridden);
        assert_eq!(
            r1.background_image,
            Some(PathBuf::from("/Users/tester/bg.png"))
        );
        assert!(r1.background_image_overridden);

        // Updating live global font_size updates inherited field while keeping overrides intact.
        global.font_size = 16.0;
        global.theme_id = "nord".to_string();
        let r2 = overrides.resolve_with_env_and_home(&global, None, Some(home));
        assert!((r2.font_size - 16.0).abs() < 0.001);
        assert_eq!(r2.theme_id, "dracula");
    }

    #[test]
    fn precedence_global_lt_profile_lt_env_and_high_contrast_safety() {
        let global = GlobalAppearanceBaseline {
            theme_id: "pawsh-obsidian".to_string(),
            font_size: 13.0,
            opacity: 0.90,
            high_contrast: false,
            ..GlobalAppearanceBaseline::default()
        };
        let profile_ov = AppearanceOverrides {
            theme: Some("nord".to_string()),
            font_size: Some(15.0),
            opacity: Some(0.82),
            ..AppearanceOverrides::default()
        };
        let mut prod_env = EnvironmentVisualStyle::prod();
        prod_env.terminal_theme_id = Some("rose-pine".to_string());
        prod_env.terminal_bg_tint = Some(RgbColor::from_u32(0xDC2626));
        prod_env.terminal_bg_tint_alpha = 0.09;

        // 1. Env-isolation overrides profile theme and applies subtle background tint.
        let resolved = profile_ov.resolve_with_env_and_home(&global, Some(&prod_env), None);
        assert_eq!(resolved.theme_id, "rose-pine");
        assert!(resolved.env_theme_applied);
        assert!((resolved.font_size - 15.0).abs() < 0.001);
        assert!((resolved.opacity - 0.82).abs() < 0.001);
        assert_eq!(resolved.bg_tint, Some(RgbColor::from_u32(0xDC2626)));
        assert!((resolved.bg_tint_alpha - 0.09).abs() < 0.001);

        // 2. Hot-disabling env-isolation (`None`) reverts cleanly to profile override.
        let reverted = profile_ov.resolve_with_env_and_home(&global, None, None);
        assert_eq!(reverted.theme_id, "nord");
        assert!(!reverted.env_theme_applied);
        assert_eq!(reverted.bg_tint, None);
        assert_eq!(reverted.bg_tint_alpha, 0.0);

        // 3. Under High Contrast, env theme switch, tint wash, and translucency are suppressed.
        let hc_global = GlobalAppearanceBaseline {
            theme_id: "pawsh-hc-dark".to_string(),
            high_contrast: true,
            ..global
        };
        let hc_resolved = profile_ov.resolve_with_env_and_home(&hc_global, Some(&prod_env), None);
        assert!(!hc_resolved.env_theme_applied);
        assert_eq!(hc_resolved.bg_tint, None);
        assert_eq!(hc_resolved.bg_tint_alpha, 0.0);
        assert!((hc_resolved.opacity - 1.0).abs() < 0.001);
        assert!(!hc_resolved.opacity_overridden);
    }
}
