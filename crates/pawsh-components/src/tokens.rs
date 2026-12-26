//! Decoupled design tokens, semantic tones, elevation shadows, and builder ergonomics
//! shared across all [`crate`] components.
//!
//! Zero coupling to `pawsh-core`, `pawsh-config`, or `pawsh-plugin-api` — depends strictly
//! on GPUI color/geometry primitives and [`pawsh_motion::MotionPolicy`].

use crate::a11y::hsla_contrast_ratio;
pub use crate::acrylic::BackdropQualityTier;
use crate::density::{DensityMetrics, DensityMode};
pub use crate::scale::{BASE_UI_REM_PX, UiScale, ui_rem};
use gpui_kit::{BoxShadow, Global, Hsla, Rgba, Window, point, px, rgba};
use pawsh_motion::{MotionPolicy, MotionTokens};
use std::rc::Rc;

/// Computes WCAG 2.1 relative luminance (`0.0..=1.0`) for an [`Hsla`] color by converting to sRGB.
#[inline]
#[must_use]
pub fn hsla_relative_luminance(color: Hsla) -> f32 {
    let rgb = Rgba::from(color);
    let linearize = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linearize(rgb.r) + 0.7152 * linearize(rgb.g) + 0.0722 * linearize(rgb.b)
}

/// Composites semi-transparent `fg` over `bg` (treated as an opaque backdrop) using Porter-Duff
/// source-over blending in sRGB space, returning an opaque [`Hsla`] color.
#[inline]
#[must_use]
pub fn composite_hsla_over(fg: Hsla, bg: Hsla) -> Hsla {
    let fg_rgb = Rgba::from(fg);
    let bg_rgb = Rgba::from(bg);
    let a = fg_rgb.a.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    Rgba {
        r: (fg_rgb.r * a + bg_rgb.r * inv).clamp(0.0, 1.0),
        g: (fg_rgb.g * a + bg_rgb.g * inv).clamp(0.0, 1.0),
        b: (fg_rgb.b * a + bg_rgb.b * inv).clamp(0.0, 1.0),
        a: 1.0,
    }
    .into()
}

/// Scales `color`'s existing alpha channel multiplicatively by `factor` (`0.0..=1.0`).
///
/// Prefer this over [`Hsla::alpha`] whenever attenuating a color token that may already carry
/// translucency (such as `control_hover`, `control_bg`, `accent_subtle`, or `border_subtle`),
/// because `Hsla::alpha` replaces the alpha channel outright rather than scaling it.
#[inline]
#[must_use]
pub fn scale_hsla_alpha(color: Hsla, factor: f32) -> Hsla {
    color.alpha((color.a * factor.clamp(0.0, 1.0)).clamp(0.0, 1.0))
}

/// Returns crisp WCAG AA (`>= 4.5:1`) foreground ink (`#FFFFFF` or `#0B0E14`) over solid `bg`.
#[inline]
#[must_use]
pub fn contrast_fg_for(bg: Hsla) -> Hsla {
    let lum = hsla_relative_luminance(bg);
    if (1.05 / (lum + 0.05)) >= 4.5 {
        rgba(0xFFFFFFFF).into()
    } else {
        rgba(0x0B0E14FF).into()
    }
}

/// Selects the highest-priority foreground color that satisfies `min_ratio` contrast against both
/// opaque `bg_surface` and `bg_canvas`: `preferred` -> `fallback` -> pure white or pure black.
#[inline]
#[must_use]
pub(crate) fn ensure_readable_fg(
    preferred: Hsla,
    fallback: Hsla,
    bg_surface: Hsla,
    bg_canvas: Hsla,
    min_ratio: f32,
) -> Hsla {
    let meets = |fg: Hsla| {
        let fg_on_surface = composite_hsla_over(fg, bg_surface);
        let fg_on_canvas = composite_hsla_over(fg, bg_canvas);
        hsla_contrast_ratio(fg_on_surface, bg_surface) >= min_ratio
            && hsla_contrast_ratio(fg_on_canvas, bg_canvas) >= min_ratio
    };
    if meets(preferred) {
        return preferred;
    }
    if meets(fallback) {
        return fallback;
    }
    let white: Hsla = rgba(0xFFFFFFFF).into();
    let black: Hsla = rgba(0x000000FF).into();
    let white_min =
        hsla_contrast_ratio(white, bg_surface).min(hsla_contrast_ratio(white, bg_canvas));
    let black_min =
        hsla_contrast_ratio(black, bg_surface).min(hsla_contrast_ratio(black, bg_canvas));
    if white_min >= black_min { white } else { black }
}

/// Shared click callback type used by interactive components.
pub type ClickHandler = Rc<dyn Fn(&mut Window, &mut gpui_kit::App)>;

/// Fluent `.when(cond, f)` and `.when_some(opt, f)` helper for GPUI builder chains.
pub trait WhenExt: Sized {
    /// Applies `f` to `self` when `condition` is `true`.
    #[inline]
    fn when(self, condition: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if condition { f(self) } else { self }
    }

    /// Applies `f` to `self` when `option` is `Some(value)`.
    #[inline]
    fn when_some<T>(self, option: Option<T>, f: impl FnOnce(Self, T) -> Self) -> Self {
        if let Some(value) = option {
            f(self, value)
        } else {
            self
        }
    }
}

impl<T> WhenExt for T {}

/// Surface elevation tier controlling background fill and shadow depth.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Elevation {
    /// Flush recessed or inline container (no drop shadow).
    #[default]
    Flat,
    /// Subtle control elevation (active tab, toggle knob, elevated card).
    Control,
    /// Floating Z4 overlay (popover, tooltip, toast, completion menu).
    Popover,
    /// Blocking Z5 sheet / modal dialog.
    Modal,
}

/// Standard component sizing scale aligned to the `4px` spatial grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ControlSize {
    /// Compact micro control (`22px` height, `10.5px` font).
    Xs,
    /// Dense toolbar / inline control (`26px` height, `11.5px` font).
    Sm,
    /// Standard form / action control (`30px` height, `12px` font).
    #[default]
    Md,
    /// Prominent primary / wizard control (`34px` height, `12.5px` font).
    Lg,
}

impl ControlSize {
    /// Logical height in pixels.
    #[inline]
    #[must_use]
    pub const fn height_px(self) -> f32 {
        match self {
            Self::Xs => 22.0,
            Self::Sm => 26.0,
            Self::Md => 30.0,
            Self::Lg => 34.0,
        }
    }

    /// Horizontal padding in pixels.
    #[inline]
    #[must_use]
    pub const fn padding_x_px(self) -> f32 {
        match self {
            Self::Xs => 6.0,
            Self::Sm => 9.0,
            Self::Md => 12.0,
            Self::Lg => 16.0,
        }
    }

    /// Text size in logical pixels.
    #[inline]
    #[must_use]
    pub const fn font_size_px(self) -> f32 {
        match self {
            Self::Xs => 10.5,
            Self::Sm => 11.5,
            Self::Md => 12.0,
            Self::Lg => 12.5,
        }
    }

    /// Icon size in logical pixels.
    #[inline]
    #[must_use]
    pub const fn icon_size_px(self) -> f32 {
        match self {
            Self::Xs => 12.0,
            Self::Sm => 14.0,
            Self::Md => 15.0,
            Self::Lg => 16.0,
        }
    }

    /// Corner radius in logical pixels.
    #[inline]
    #[must_use]
    pub const fn radius_px(self) -> f32 {
        match self {
            Self::Xs => 5.0,
            Self::Sm => 6.0,
            Self::Md => 7.0,
            Self::Lg => 8.0,
        }
    }
}

/// Semantic visual intent for badges, banners, buttons, cards, status dots, and toasts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tone {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

/// Pure, app-agnostic UI color, radius, and elevation token sheet consumed by all components.
///
/// Implements [`gpui_kit::Global`] for standalone applications that want a global theme, while all
/// component constructors accept `&ComponentTheme` explicitly so multi-theme windows (such as a
/// live theme-preview OOBE wizard) work simultaneously without global state collisions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComponentTheme {
    pub is_light: bool,

    // Surface layers
    pub bg: Hsla,
    pub surface: Hsla,
    pub elevated: Hsla,
    pub modal_bg: Hsla,
    pub popover_bg: Hsla,
    pub scrim: Hsla,

    // Foreground & semantic colors
    pub text: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    /// WCAG AA (`>= 4.5:1`) ink rendered on top of solid [`Self::accent`].
    pub accent_fg: Hsla,
    pub accent_subtle: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,

    // Borders & specular highlights
    pub border_subtle: Hsla,
    pub border_divider: Hsla,
    pub border_overlay: Hsla,
    pub specular_rim: Hsla,
    pub focus_ring: Hsla,

    // Quiet interactive control fills
    pub control_bg: Hsla,
    pub control_hover: Hsla,
    pub control_active: Hsla,
    pub pill_bg: Hsla,

    // Elevation & geometry tokens
    pub shadow_alpha: f32,
    pub radius_xs: f32,
    pub radius_sm: f32,
    pub radius_md: f32,
    pub radius_lg: f32,

    // In-app frosted acrylic backdrop blur tokens
    pub acrylic_blur: bool,
    pub blur_radius: f32,

    /// Overall UI scale factor (`0.75..=2.0`, default `1.0`) synchronized with `window.rem_size()`.
    pub ui_scale: f32,
    /// High-contrast accessibility mode (solid borders, no shadows, opaque fills, crisp focus rings).
    pub high_contrast: bool,
    /// Compact high-density spacing mode (`UiDensity::Compact`).
    pub compact: bool,
    /// Precomputed density geometry tokens synced with [`Self::compact`] via [`Self::with_density`].
    pub metrics: DensityMetrics,
}

impl Global for ComponentTheme {}

impl Default for ComponentTheme {
    fn default() -> Self {
        Self::dark_default()
    }
}

impl ComponentTheme {
    /// Clean standalone dark theme (usable outside Pawsh in tests, previews, and standalone apps).
    #[must_use]
    pub fn dark_default() -> Self {
        let accent: Hsla = rgba(0x5B9CF6FF).into();
        let white_ink: Hsla = rgba(0xFFFFFFFF).into();
        Self {
            is_light: false,
            bg: rgba(0x0D1117FF).into(),
            surface: rgba(0x131922FF).into(),
            elevated: rgba(0x1B2330FF).into(),
            modal_bg: rgba(0x151B25FA).into(),
            popover_bg: rgba(0x171E29FA).into(),
            scrim: rgba(0x00000070).into(),
            text: rgba(0xE6EDF3FF).into(),
            text_muted: rgba(0x8B949EFF).into(),
            accent,
            accent_fg: rgba(0x0B0E14FF).into(),
            accent_subtle: accent.alpha(0.15),
            success: rgba(0x3FB950FF).into(),
            warning: rgba(0xD29922FF).into(),
            danger: rgba(0xF85149FF).into(),
            border_subtle: white_ink.alpha(0.10),
            border_divider: white_ink.alpha(0.10),
            border_overlay: rgba(0x30363DB8).into(),
            specular_rim: white_ink.alpha(0.055),
            focus_ring: accent.alpha(0.72),
            control_bg: white_ink.alpha(0.055),
            control_hover: white_ink.alpha(0.10),
            control_active: white_ink.alpha(0.15),
            pill_bg: white_ink.alpha(0.075),
            shadow_alpha: 0.38,
            radius_xs: DensityMetrics::COMFORTABLE.radius_xs,
            radius_sm: DensityMetrics::COMFORTABLE.radius_sm,
            radius_md: DensityMetrics::COMFORTABLE.radius_md,
            radius_lg: DensityMetrics::COMFORTABLE.radius_lg,
            acrylic_blur: false,
            blur_radius: 0.0,
            ui_scale: 1.0,
            high_contrast: false,
            compact: false,
            metrics: DensityMetrics::COMFORTABLE,
        }
    }

    /// Clean standalone light theme.
    #[must_use]
    pub fn light_default() -> Self {
        let accent: Hsla = rgba(0x2563EBFF).into();
        let dark_ink: Hsla = rgba(0x181C2AFF).into();
        Self {
            is_light: true,
            bg: rgba(0xF6F8FAFF).into(),
            surface: rgba(0xFFFFFFFF).into(),
            elevated: rgba(0xF0F3F7FF).into(),
            modal_bg: rgba(0xFFFFFFFA).into(),
            popover_bg: rgba(0xFFFFFFFA).into(),
            scrim: rgba(0x181C2A3D).into(),
            text: rgba(0x1F2328FF).into(),
            text_muted: rgba(0x59636EFF).into(),
            accent,
            accent_fg: rgba(0xFFFFFFFF).into(),
            accent_subtle: accent.alpha(0.13),
            success: rgba(0x1A7F37FF).into(),
            warning: rgba(0x9A6700FF).into(),
            danger: rgba(0xCF222EFF).into(),
            border_subtle: dark_ink.alpha(0.11),
            border_divider: dark_ink.alpha(0.12),
            border_overlay: rgba(0xD0D7DEC7).into(),
            specular_rim: rgba(0xFFFFFF80).into(),
            focus_ring: accent.alpha(0.65),
            control_bg: dark_ink.alpha(0.045),
            control_hover: dark_ink.alpha(0.085),
            control_active: dark_ink.alpha(0.13),
            pill_bg: dark_ink.alpha(0.065),
            shadow_alpha: 0.12,
            radius_xs: DensityMetrics::COMFORTABLE.radius_xs,
            radius_sm: DensityMetrics::COMFORTABLE.radius_sm,
            radius_md: DensityMetrics::COMFORTABLE.radius_md,
            radius_lg: DensityMetrics::COMFORTABLE.radius_lg,
            acrylic_blur: false,
            blur_radius: 0.0,
            ui_scale: 1.0,
            high_contrast: false,
            compact: false,
            metrics: DensityMetrics::COMFORTABLE,
        }
    }

    /// Clean standalone high-contrast dark theme (WCAG AAA, opaque surfaces, zero shadows).
    #[must_use]
    pub fn high_contrast_dark_default() -> Self {
        let accent: Hsla = rgba(0x5CE1FFFF).into();
        let border: Hsla = rgba(0xA3BDD9FF).into();
        Self {
            is_light: false,
            bg: rgba(0x000000FF).into(),
            surface: rgba(0x0A0A0AFF).into(),
            elevated: rgba(0x161616FF).into(),
            modal_bg: rgba(0x0A0A0AFF).into(),
            popover_bg: rgba(0x0A0A0AFF).into(),
            scrim: rgba(0x000000B3).into(),
            text: rgba(0xFFFFFFFF).into(),
            text_muted: rgba(0xD8E2F0FF).into(),
            accent,
            accent_fg: rgba(0x000000FF).into(),
            accent_subtle: accent.alpha(0.22),
            success: rgba(0x4ADE80FF).into(),
            warning: rgba(0xFFE042FF).into(),
            danger: rgba(0xFF7070FF).into(),
            border_subtle: border.alpha(0.85),
            border_divider: border.alpha(0.90),
            border_overlay: border,
            specular_rim: border.alpha(0.65),
            focus_ring: accent,
            control_bg: rgba(0x0A0A0AFF).into(),
            control_hover: rgba(0x161616FF).into(),
            control_active: accent.alpha(0.26),
            pill_bg: rgba(0x161616FF).into(),
            shadow_alpha: 0.0,
            radius_xs: DensityMetrics::COMFORTABLE.radius_xs,
            radius_sm: DensityMetrics::COMFORTABLE.radius_sm,
            radius_md: DensityMetrics::COMFORTABLE.radius_md,
            radius_lg: DensityMetrics::COMFORTABLE.radius_lg,
            acrylic_blur: false,
            blur_radius: 0.0,
            ui_scale: 1.0,
            high_contrast: true,
            compact: false,
            metrics: DensityMetrics::COMFORTABLE,
        }
    }

    /// Clean standalone high-contrast light theme (WCAG AAA, opaque surfaces, zero shadows).
    #[must_use]
    pub fn high_contrast_light_default() -> Self {
        let accent: Hsla = rgba(0x0044CCFF).into();
        let border: Hsla = rgba(0x1F2328FF).into();
        Self {
            is_light: true,
            bg: rgba(0xFFFFFFFF).into(),
            surface: rgba(0xF4F5F7FF).into(),
            elevated: rgba(0xE5E7EBFF).into(),
            modal_bg: rgba(0xF4F5F7FF).into(),
            popover_bg: rgba(0xF4F5F7FF).into(),
            scrim: rgba(0x00000066).into(),
            text: rgba(0x000000FF).into(),
            text_muted: rgba(0x24292FFF).into(),
            accent,
            accent_fg: rgba(0xFFFFFFFF).into(),
            accent_subtle: accent.alpha(0.16),
            success: rgba(0x006122FF).into(),
            warning: rgba(0x784400FF).into(),
            danger: rgba(0xB30000FF).into(),
            border_subtle: border.alpha(0.85),
            border_divider: border.alpha(0.90),
            border_overlay: border,
            specular_rim: border.alpha(0.65),
            focus_ring: accent,
            control_bg: rgba(0xF4F5F7FF).into(),
            control_hover: rgba(0xE5E7EBFF).into(),
            control_active: accent.alpha(0.22),
            pill_bg: rgba(0xE5E7EBFF).into(),
            shadow_alpha: 0.0,
            radius_xs: DensityMetrics::COMFORTABLE.radius_xs,
            radius_sm: DensityMetrics::COMFORTABLE.radius_sm,
            radius_md: DensityMetrics::COMFORTABLE.radius_md,
            radius_lg: DensityMetrics::COMFORTABLE.radius_lg,
            acrylic_blur: false,
            blur_radius: 0.0,
            ui_scale: 1.0,
            high_contrast: true,
            compact: false,
            metrics: DensityMetrics::COMFORTABLE,
        }
    }

    /// Returns a copy of this theme configured for `mode`, atomically updating [`Self::metrics`],
    /// [`Self::compact`], and `radius_{xs,sm,md,lg}` in one place.
    #[inline]
    #[must_use]
    pub const fn with_density(mut self, mode: DensityMode) -> Self {
        let metrics = DensityMetrics::for_mode(mode);
        self.compact = mode.is_compact();
        self.metrics = metrics;
        self.radius_xs = metrics.radius_xs;
        self.radius_sm = metrics.radius_sm;
        self.radius_md = metrics.radius_md;
        self.radius_lg = metrics.radius_lg;
        self
    }

    /// Returns the active typed [`DensityMode`].
    #[inline]
    #[must_use]
    pub const fn density(&self) -> DensityMode {
        self.metrics.mode
    }

    /// Returns `true` when compact high-density spacing is active.
    #[inline]
    #[must_use]
    pub const fn is_compact(&self) -> bool {
        self.compact
    }

    /// Returns `true` when high-contrast accessibility styling is active.
    #[inline]
    #[must_use]
    pub const fn is_high_contrast(&self) -> bool {
        self.high_contrast
    }

    /// Returns the sanitized overall UI scale as a typed [`UiScale`] (`0.75..=2.0`).
    #[inline]
    #[must_use]
    pub fn scale(&self) -> UiScale {
        UiScale::new(self.ui_scale)
    }

    /// Subtle semantic danger surface fill tint calibrated for light, dark, and high-contrast modes.
    #[inline]
    #[must_use]
    pub fn danger_tint(&self) -> Hsla {
        self.tone_colors(Tone::Danger).0
    }

    /// Semantic danger border color calibrated for light, dark, and high-contrast modes.
    #[inline]
    #[must_use]
    pub fn danger_border(&self) -> Hsla {
        self.tone_colors(Tone::Danger).2
    }

    /// Subtle semantic warning surface fill tint calibrated for light, dark, and high-contrast modes.
    #[inline]
    #[must_use]
    pub fn warning_tint(&self) -> Hsla {
        self.tone_colors(Tone::Warning).0
    }

    /// Semantic warning border color calibrated for light, dark, and high-contrast modes.
    #[inline]
    #[must_use]
    pub fn warning_border(&self) -> Hsla {
        self.tone_colors(Tone::Warning).2
    }

    /// Returns a subtle hover tint for solid [`Self::accent`] primary buttons without leaking
    /// translucent backdrop pixels through alpha reduction.
    #[inline]
    #[must_use]
    pub fn accent_hover(&self) -> Hsla {
        let delta = if self.is_light { -0.05 } else { 0.05 };
        Hsla {
            l: (self.accent.l + delta).clamp(0.05, 0.95),
            ..self.accent
        }
    }

    /// Returns a pressed/active tint for solid [`Self::accent`] primary buttons.
    #[inline]
    #[must_use]
    pub fn accent_pressed(&self) -> Hsla {
        let delta = if self.is_light { -0.10 } else { -0.06 };
        Hsla {
            l: (self.accent.l + delta).clamp(0.04, 0.92),
            ..self.accent
        }
    }

    /// Returns a subtle hover fill for tinted accent buttons/chips.
    #[inline]
    #[must_use]
    pub fn accent_subtle_hover(&self) -> Hsla {
        self.accent.alpha(if self.is_light { 0.20 } else { 0.24 })
    }

    /// Returns a subtle pressed fill for tinted accent buttons/chips.
    #[inline]
    #[must_use]
    pub fn accent_subtle_pressed(&self) -> Hsla {
        self.accent.alpha(if self.is_light { 0.26 } else { 0.30 })
    }

    /// Disabled foreground text/icon color calibrated for legibility over dark & light acrylic.
    #[inline]
    #[must_use]
    pub fn disabled_text(&self) -> Hsla {
        self.text_muted.alpha(if self.high_contrast {
            0.74
        } else if self.is_light {
            0.52
        } else {
            0.56
        })
    }

    /// Off-state track background for switches and sliders with reliable light/dark contrast.
    #[inline]
    #[must_use]
    pub fn track_off_bg(&self) -> Hsla {
        if self.high_contrast {
            return self.control_bg;
        }
        if self.is_light {
            let ink: Hsla = rgba(0x181C2AFF).into();
            ink.alpha(0.20)
        } else {
            self.control_active
        }
    }

    /// Resolves `(tint_bg, foreground, border)` for a semantic [`Tone`].
    #[inline]
    #[must_use]
    pub fn tone_colors(&self, tone: Tone) -> (Hsla, Hsla, Hsla) {
        let tint_a = if self.high_contrast {
            if self.is_light { 0.16 } else { 0.22 }
        } else if self.is_light {
            0.12
        } else {
            0.15
        };
        let border_a = if self.high_contrast {
            0.95
        } else if self.is_light {
            0.44
        } else {
            0.48
        };
        match tone {
            Tone::Neutral => (
                self.pill_bg,
                if self.high_contrast {
                    self.text
                } else {
                    self.text_muted
                },
                self.border_subtle,
            ),
            Tone::Accent => (self.accent_subtle, self.accent, self.accent.alpha(border_a)),
            Tone::Success => (
                self.success.alpha(tint_a),
                self.success,
                self.success.alpha(border_a),
            ),
            Tone::Warning => (
                self.warning.alpha(tint_a),
                self.warning,
                self.warning.alpha(border_a),
            ),
            Tone::Danger => (
                self.danger.alpha(tint_a),
                self.danger,
                self.danger.alpha(border_a),
            ),
        }
    }

    /// Resolves the primary semantic color associated with `tone`.
    #[inline]
    #[must_use]
    pub fn tone_color(&self, tone: Tone) -> Hsla {
        match tone {
            Tone::Neutral => self.text_muted,
            Tone::Accent => self.accent,
            Tone::Success => self.success,
            Tone::Warning => self.warning,
            Tone::Danger => self.danger,
        }
    }

    /// Resolves high-contrast foreground ink (`>= 4.5:1` WCAG AA) over a solid semantic color.
    #[inline]
    #[must_use]
    pub fn solid_tone_fg(&self, tone: Tone) -> Hsla {
        match tone {
            Tone::Accent => self.accent_fg,
            Tone::Neutral => self.text,
            Tone::Success => contrast_fg_for(self.success),
            Tone::Warning => contrast_fg_for(self.warning),
            Tone::Danger => contrast_fg_for(self.danger),
        }
    }

    /// Shadow ink tinted appropriately for light vs dark palettes.
    #[inline]
    #[must_use]
    pub fn shadow_ink(&self, alpha: f32) -> Hsla {
        let base: Hsla = if self.is_light {
            rgba(0x181C2AFF).into()
        } else {
            rgba(0x000000FF).into()
        };
        base.alpha(alpha.clamp(0.0, 0.85))
    }

    /// Subtle control/tab elevation shadow (empty when high-contrast or `shadow_alpha <= 0.0`).
    #[must_use]
    pub fn control_shadow(&self) -> Vec<BoxShadow> {
        if self.high_contrast || self.shadow_alpha <= 0.0 {
            return Vec::new();
        }
        vec![BoxShadow {
            color: self.shadow_ink(self.shadow_alpha * 0.32),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    }

    /// Soft shadow under floating slider thumbs and toggle knobs (empty in high-contrast mode).
    #[must_use]
    pub fn thumb_shadow(&self) -> Vec<BoxShadow> {
        if self.high_contrast || self.shadow_alpha <= 0.0 {
            return Vec::new();
        }
        let alpha = if self.is_light { 0.20 } else { 0.45 };
        vec![BoxShadow {
            color: Hsla::black().alpha(alpha),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(4.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    }

    /// Subtle focus/hover halo around focused inputs or active slider thumbs using `color`.
    #[must_use]
    pub fn focus_halo_shadow_color(&self, color: Hsla, intensity: f32) -> Vec<BoxShadow> {
        let t = intensity.clamp(0.0, 1.0);
        if t <= 0.01 {
            return Vec::new();
        }
        vec![BoxShadow {
            color: color.alpha(if self.is_light { 0.18 } else { 0.22 } * t),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(2.0 * t),
            inset: false,
        }]
    }

    /// Subtle focus/hover halo around focused inputs or active slider thumbs.
    #[must_use]
    pub fn focus_halo_shadow(&self, intensity: f32) -> Vec<BoxShadow> {
        self.focus_halo_shadow_color(self.accent, intensity)
    }

    /// Policy-aware elevation shadow for popovers, tooltips, and floating panels.
    ///
    /// - `Flat` (`LowEnd` / `Minimal` / `Off` / OS reduced motion / High Contrast) or
    ///   `shadow_alpha <= 0.0`: empty `Vec` (zero allocations, zero `shadow_fragment` GPU work).
    /// - `BalancedLite`: 1 crisp shadow (`blur_radius <= 16px`).
    /// - `Full`: 2 layered shadows (`blur_radius <= 20px`).
    #[must_use]
    pub fn popover_shadow(&self, policy: &MotionPolicy) -> Vec<BoxShadow> {
        if self.high_contrast || self.shadow_alpha <= 0.0 {
            return Vec::new();
        }
        match BackdropQualityTier::from_policy(policy, self.high_contrast) {
            BackdropQualityTier::Flat => Vec::new(),
            BackdropQualityTier::BalancedLite => vec![BoxShadow {
                color: self.shadow_ink(self.shadow_alpha * 0.65),
                offset: point(px(0.0), px(4.0)),
                blur_radius: px(12.0),
                spread_radius: px(0.0),
                inset: false,
            }],
            BackdropQualityTier::Full => vec![
                BoxShadow {
                    color: self.shadow_ink(self.shadow_alpha),
                    offset: point(px(0.0), px(8.0)),
                    blur_radius: px(20.0),
                    spread_radius: px(-2.0),
                    inset: false,
                },
                BoxShadow {
                    color: self.shadow_ink(self.shadow_alpha * 0.45),
                    offset: point(px(0.0), px(2.0)),
                    blur_radius: px(6.0),
                    spread_radius: px(0.0),
                    inset: false,
                },
            ],
        }
    }

    /// Policy-aware deep elevation shadow for Z5 blocking modals.
    ///
    /// - `Flat` (`LowEnd` / `Minimal` / `Off` / OS reduced motion / High Contrast) or
    ///   `shadow_alpha <= 0.0`: empty `Vec` (zero GPU shadow cost).
    /// - `BalancedLite`: 1 shadow (`blur_radius <= 16px`).
    /// - `Full`: 2 shadows capped at `28px` blur (cuts shaded quad area ~3.4× vs legacy 52px).
    #[must_use]
    pub fn modal_shadow(&self, policy: &MotionPolicy) -> Vec<BoxShadow> {
        if self.high_contrast || self.shadow_alpha <= 0.0 {
            return Vec::new();
        }
        match BackdropQualityTier::from_policy(policy, self.high_contrast) {
            BackdropQualityTier::Flat => Vec::new(),
            BackdropQualityTier::BalancedLite => vec![BoxShadow {
                color: self.shadow_ink(self.shadow_alpha * 0.80),
                offset: point(px(0.0), px(6.0)),
                blur_radius: px(16.0),
                spread_radius: px(0.0),
                inset: false,
            }],
            BackdropQualityTier::Full => vec![
                BoxShadow {
                    color: self.shadow_ink(self.shadow_alpha * 1.25),
                    offset: point(px(0.0), px(14.0)),
                    blur_radius: px(28.0),
                    spread_radius: px(-4.0),
                    inset: false,
                },
                BoxShadow {
                    color: self.shadow_ink(self.shadow_alpha * 0.50),
                    offset: point(px(0.0), px(4.0)),
                    blur_radius: px(10.0),
                    spread_radius: px(0.0),
                    inset: false,
                },
            ],
        }
    }

    /// Resolves policy- and high-contrast-aware elevation shadow for `elevation`.
    #[must_use]
    pub fn elevation_shadow(&self, elevation: Elevation, policy: &MotionPolicy) -> Vec<BoxShadow> {
        match elevation {
            Elevation::Flat => Vec::new(),
            Elevation::Control => self.control_shadow(),
            Elevation::Popover => self.popover_shadow(policy),
            Elevation::Modal => self.modal_shadow(policy),
        }
    }
}

/// Builds a per-instance GPUI `.group(...)` name scoped to `prefix` and `id` so hovering one
/// component instance never triggers `.group_hover(...)` styles on sibling instances.
#[inline]
#[must_use]
pub(crate) fn element_group_name(prefix: &str, id: &gpui_kit::ElementId) -> gpui_kit::SharedString {
    gpui_kit::SharedString::from(format!("{prefix}-{id:?}"))
}

/// Resolves the effective [`MotionPolicy`] for a component: explicit override if set,
/// otherwise [`MotionPolicy::from_cx`].
#[inline]
#[must_use]
pub(crate) fn resolve_motion(
    override_policy: Option<MotionPolicy>,
    cx: &gpui_kit::App,
) -> MotionPolicy {
    match override_policy {
        Some(policy) => {
            if cx.reduce_motion() {
                MotionPolicy::instant()
            } else {
                policy
            }
        }
        None => MotionPolicy::from_cx(cx),
    }
}

/// Returns `true` when `with_hover_motion` installs live hover animation listeners for `policy`
/// (already resolved via [`resolve_motion`]). When `false` (`LowEnd`, `Minimal`, `Off`, or OS
/// reduced motion), controls attach a zero-animation-frame GPUI `.hover(...)` fallback instead.
#[inline]
#[must_use]
pub(crate) fn hover_motion_is_animated(policy: &MotionPolicy) -> bool {
    let tokens = MotionTokens::DEFAULT;
    policy.enabled
        && policy.control_transitions
        && (!policy.scale_duration(tokens.hover_enter).is_zero()
            || !policy.scale_duration(tokens.hover_exit).is_zero())
}

/// Standalone helper mirroring `pawsh_ui::overlay_shadow` for full-depth popovers/panels.
#[must_use]
pub fn overlay_shadow(theme: &ComponentTheme) -> Vec<BoxShadow> {
    if theme.high_contrast || theme.shadow_alpha <= 0.0 {
        return Vec::new();
    }
    vec![
        BoxShadow {
            color: theme.shadow_ink(theme.shadow_alpha),
            offset: point(px(0.0), px(12.0)),
            blur_radius: px(28.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: theme.shadow_ink(theme.shadow_alpha * 0.45),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(6.0),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}
