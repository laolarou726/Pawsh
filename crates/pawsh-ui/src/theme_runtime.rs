//! Cached GPUI theme runtime converting [`ThemePalette`] + [`SurfaceStyle`] into
//! pre-computed Z0–Z5 surface tokens, quiet flagship native chrome tokens, and an
//! O(1) `[Hsla; 256]` xterm color lookup table tagged with a monotonic `theme_gen`.

use crate::i18n::LocalizedTextExt;
use crate::motion::MotionPolicy;
use gpui_kit::{BoxShadow, Hsla, SharedString, rgba, transparent_black};
use pawsh_components::{DensityMetrics, DensityMode, Elevation, UiScale};
use pawsh_core::{
    BackdropMode, ColorSpec, ConnectionState, CoreKey, I18nSnapshot, PackedColor, RgbColor,
    SurfaceStyle, ThemePalette, ThemeTone, relative_luminance, resolve_xterm_256,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

static NEXT_THEME_GEN: AtomicU64 = AtomicU64::new(1);

/// Converts a [`pawsh_core::RgbColor`] with `alpha` (`0.0..=1.0`) into a GPUI [`Hsla`].
#[inline]
pub fn rgb_to_hsla(color: RgbColor, alpha: f32) -> Hsla {
    rgba(color.to_rgba_u32(alpha)).into()
}

/// Returns a WCAG AA (`>= 4.5:1`) foreground text/icon color for elements rendered directly over
/// a solid `accent` background.
///
/// Uses crisp white on dark/mid accents whose WCAG 2.1 [`relative_luminance`] yields `>= 4.5:1`
/// contrast against white, and switches to deep black ink on bright accents (yellow, cyan, lime,
/// pastel OS colors) so every possible 24-bit sRGB system accent meets `>= 4.5:1`.
#[inline]
pub fn accent_foreground_rgb(accent: RgbColor) -> RgbColor {
    let lum = relative_luminance(accent);
    if (1.05 / (lum + 0.05)) >= 4.5 {
        RgbColor::WHITE
    } else {
        RgbColor::BLACK
    }
}

/// Computes a deterministic non-zero 64-bit generation fingerprint covering ONLY the palette
/// colors and terminal canvas opacity that affect cached terminal cell rows.
///
/// Chrome-only mutations (`chrome_opacity`, `blur_radius`, `terminal_padding`, `ui_scale`,
/// `ui_density`, `focus_glow`, `dim_unfocused_panes`) leave this value unchanged so dragging
/// chrome opacity or blur sliders causes zero terminal row-cache flushes.
fn compute_terminal_theme_gen(
    palette: &ThemePalette,
    ansi_rgb: &[RgbColor; 16],
    eff_window_opacity: f32,
) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    #[inline]
    fn mix_u32(h: &mut u64, v: u32) {
        for b in v.to_le_bytes() {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(FNV_PRIME);
        }
    }
    #[inline]
    fn mix_rgb(h: &mut u64, c: RgbColor) {
        mix_u32(
            h,
            u32::from(c.r) | (u32::from(c.g) << 8) | (u32::from(c.b) << 16),
        );
    }

    let mut h = FNV_OFFSET;
    mix_u32(
        &mut h,
        u32::from(palette.is_light) | (u32::from(palette.high_contrast) << 1),
    );
    mix_u32(&mut h, eff_window_opacity.to_bits());
    let c = &palette.colors;
    mix_rgb(&mut h, c.term_bg);
    mix_rgb(&mut h, c.term_fg);
    mix_rgb(&mut h, c.cursor);
    mix_rgb(&mut h, c.cursor_text);
    mix_rgb(&mut h, c.selection_bg);
    mix_rgb(&mut h, c.selection_fg);
    mix_rgb(&mut h, c.accent);
    mix_rgb(&mut h, c.success);
    mix_rgb(&mut h, c.warning);
    mix_rgb(&mut h, c.danger);
    for &rgb in ansi_rgb {
        mix_rgb(&mut h, rgb);
    }
    h.max(1)
}

/// Cached GPUI color palette derived from the active [`ThemePalette`] and [`SurfaceStyle`].
///
/// Wrapped in `Arc<ResolvedTheme>` on the workbench and pane views so per-frame terminal
/// painting performs **zero** palette recomputation and **O(1)** 256-color lookups.
#[derive(Clone, Debug)]
pub struct ResolvedTheme {
    /// Monotonically increasing generation counter covering full chrome + kit + backdrop changes.
    pub theme_gen: u64,
    /// Deterministic non-zero fingerprint covering ONLY terminal cell colors & canvas opacity
    /// (unchanged across chrome opacity, blur radius, padding, scale, and density tweaks).
    pub terminal_theme_gen: u64,
    pub palette: ThemePalette,
    pub surface_style: SurfaceStyle,

    /// Effective terminal canvas opacity after applying [`BackdropMode`] rules.
    pub eff_window_opacity: f32,
    /// Effective chrome opacity after applying [`BackdropMode`] rules.
    pub eff_chrome_opacity: f32,

    // Core tokens
    pub window_bg: Hsla,
    pub chrome_bg: Hsla,
    pub surface: Hsla,
    pub elevated: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    /// High-contrast foreground (`>= 4.5:1` WCAG AA) for text/icons rendered on solid `accent` bg.
    pub accent_fg: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
    pub term_bg: Hsla,
    pub term_fg: Hsla,
    pub cursor: Hsla,
    pub cursor_text: Hsla,
    pub selection_bg: Hsla,
    pub selection_fg: Hsla,

    // Z2–Z5 layered surface tokens
    pub titlebar_bg: Hsla,
    pub sidebar_bg: Hsla,
    pub tab_active_bg: Hsla,
    pub tab_hover_bg: Hsla,
    pub pane_header_bg: Hsla,
    pub status_bar_bg: Hsla,
    pub popover_bg: Hsla,
    pub modal_bg: Hsla,
    pub modal_scrim: Hsla,

    // Hairlines, specular highlights, focus rings, dimming & scrollbars
    pub hairline_border: Hsla,
    pub elevated_border: Hsla,
    pub overlay_border: Hsla,
    pub specular_rim: Hsla,
    pub focus_ring: Hsla,
    pub focus_glow: Hsla,
    pub unfocused_pane_veil: Hsla,
    pub scrollbar_thumb: Hsla,
    pub scrollbar_thumb_hover: Hsla,

    // Quiet flagship native chrome tokens
    pub subtle_border: Hsla,
    pub divider_hairline: Hsla,
    pub control_bg: Hsla,
    pub control_hover_bg: Hsla,
    pub control_active_bg: Hsla,
    pub tab_inactive_text: Hsla,
    pub pill_bg: Hsla,
    pub accent_subtle_bg: Hsla,
    pub elevation_shadow_alpha: f32,

    /// Precomputed decoupled design token sheet consumed by [`pawsh_components`].
    pub components: pawsh_components::ComponentTheme,

    // Pre-resolved 16-color and full 256-color xterm lookup tables (O(1) hot-path indexing)
    pub ansi: [Hsla; 16],
    pub ansi_rgb: [RgbColor; 16],
    pub ansi256: [Hsla; 256],
}

impl ResolvedTheme {
    /// Returns a shared static Core opaque dark `Arc<ResolvedTheme>` used when both
    /// `pawsh.themes` and `pawsh.window_effects` are disabled (zero per-frame allocation).
    pub fn core_default() -> Arc<Self> {
        static DEFAULT: OnceLock<Arc<ResolvedTheme>> = OnceLock::new();
        Arc::clone(DEFAULT.get_or_init(|| {
            Arc::new(Self::resolve(
                &ThemePalette::core_default(),
                &SurfaceStyle::core_opaque(),
            ))
        }))
    }

    /// Returns a shared static Core opaque light `Arc<ResolvedTheme>` for follow-system light mode
    /// when `pawsh.themes` is disabled (zero per-frame allocation).
    pub fn core_light_default() -> Arc<Self> {
        static LIGHT_DEFAULT: OnceLock<Arc<ResolvedTheme>> = OnceLock::new();
        Arc::clone(LIGHT_DEFAULT.get_or_init(|| {
            Arc::new(Self::resolve(
                &ThemePalette::core_light_default(),
                &SurfaceStyle::core_opaque(),
            ))
        }))
    }

    /// Returns the shared static Core opaque default `Arc<ResolvedTheme>` matching `tone`.
    #[inline]
    pub fn core_default_for_tone(tone: ThemeTone) -> Arc<Self> {
        match tone {
            ThemeTone::Dark => Self::core_default(),
            ThemeTone::Light => Self::core_light_default(),
        }
    }

    /// Returns a shared static Core high-contrast dark `Arc<ResolvedTheme>`.
    pub fn core_high_contrast_dark_default() -> Arc<Self> {
        static HC_DARK: OnceLock<Arc<ResolvedTheme>> = OnceLock::new();
        Arc::clone(HC_DARK.get_or_init(|| {
            Arc::new(Self::resolve(
                &ThemePalette::core_high_contrast_dark(),
                &SurfaceStyle::core_opaque(),
            ))
        }))
    }

    /// Returns a shared static Core high-contrast light `Arc<ResolvedTheme>`.
    pub fn core_high_contrast_light_default() -> Arc<Self> {
        static HC_LIGHT: OnceLock<Arc<ResolvedTheme>> = OnceLock::new();
        Arc::clone(HC_LIGHT.get_or_init(|| {
            Arc::new(Self::resolve(
                &ThemePalette::core_high_contrast_light(),
                &SurfaceStyle::core_opaque(),
            ))
        }))
    }

    /// Returns the shared static Core default `Arc<ResolvedTheme>` matching `(tone, high_contrast)`.
    #[inline]
    pub fn core_default_for(tone: ThemeTone, high_contrast: bool) -> Arc<Self> {
        match (tone, high_contrast) {
            (ThemeTone::Dark, false) => Self::core_default(),
            (ThemeTone::Light, false) => Self::core_light_default(),
            (ThemeTone::Dark, true) => Self::core_high_contrast_dark_default(),
            (ThemeTone::Light, true) => Self::core_high_contrast_light_default(),
        }
    }

    /// Returns a cloned [`ResolvedTheme`] carrying the requested overall `ui_scale` factor
    /// (`0.75..=2.0`) and a fresh `theme_gen` so `sync_gpui_kit_theme` updates `KitTheme` sizing.
    #[must_use]
    pub fn with_ui_scale(&self, ui_scale: f32) -> Self {
        self.with_ui_preferences(ui_scale, self.components.compact)
    }

    /// Returns a cloned [`ResolvedTheme`] carrying the requested [`pawsh_config::UiDensity`].
    #[must_use]
    pub fn with_density(&self, density: pawsh_config::UiDensity) -> Self {
        self.with_ui_preferences(self.components.ui_scale, density.is_compact())
    }

    /// Returns a cloned [`ResolvedTheme`] applying a per-pane terminal canvas opacity
    /// (`0.0..=1.0`; forced to `1.0` on High Contrast themes) and recomputing `term_bg`
    /// and `terminal_theme_gen` without disturbing global chrome tokens.
    #[must_use]
    pub fn with_pane_terminal_opacity(&self, opacity: f32) -> Self {
        if self.palette.high_contrast {
            return self.clone();
        }
        let clamped = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            self.eff_window_opacity
        };
        if (self.eff_window_opacity - clamped).abs() < 0.0005 {
            return self.clone();
        }
        let mut next = self.clone();
        next.eff_window_opacity = clamped;
        next.term_bg = rgb_to_hsla(next.palette.colors.term_bg, clamped);
        next.terminal_theme_gen =
            compute_terminal_theme_gen(&next.palette, &next.ansi_rgb, next.eff_window_opacity);
        next.theme_gen = NEXT_THEME_GEN.fetch_add(1, Ordering::Relaxed);
        next
    }

    /// Returns a cloned [`ResolvedTheme`] blending a subtle RGB tint onto the terminal
    /// viewport background (`term_bg`), strictly suppressed on High Contrast themes and
    /// automatically attenuated if needed so `term_fg` vs `term_bg` contrast stays legible.
    #[must_use]
    pub fn with_pane_bg_tint(&self, tint_rgb: RgbColor, alpha: f32) -> Self {
        if self.palette.high_contrast || !alpha.is_finite() || alpha <= 0.001 {
            return self.clone();
        }
        let base_bg = self.palette.colors.term_bg;
        let base_fg = self.palette.colors.term_fg;
        let base_ratio = pawsh_core::contrast_ratio(base_fg, base_bg);
        let min_ratio = base_ratio.min(4.5);

        let mut eff_alpha = alpha.clamp(
            0.0,
            pawsh_core::EnvironmentVisualStyle::MAX_TERMINAL_BG_TINT_ALPHA,
        );
        let mut tinted = base_bg.lerp(tint_rgb, eff_alpha);
        while eff_alpha > 0.005 && pawsh_core::contrast_ratio(base_fg, tinted) < min_ratio {
            eff_alpha *= 0.7;
            tinted = base_bg.lerp(tint_rgb, eff_alpha);
        }
        if tinted == base_bg {
            return self.clone();
        }

        let mut next = self.clone();
        next.palette.colors.term_bg = tinted;
        next.term_bg = rgb_to_hsla(tinted, next.eff_window_opacity);
        next.terminal_theme_gen =
            compute_terminal_theme_gen(&next.palette, &next.ansi_rgb, next.eff_window_opacity);
        next.theme_gen = NEXT_THEME_GEN.fetch_add(1, Ordering::Relaxed);
        next
    }

    /// Returns the sanitized overall UI scale factor wrapped in [`UiScale`].
    #[inline]
    #[must_use]
    pub fn ui_scale(&self) -> UiScale {
        self.components.scale()
    }

    /// Subtle semantic danger surface fill tint calibrated for light, dark, and high-contrast modes.
    #[inline]
    #[must_use]
    pub fn danger_tint(&self) -> Hsla {
        self.components.danger_tint()
    }

    /// Semantic danger border color calibrated for light, dark, and high-contrast modes.
    #[inline]
    #[must_use]
    pub fn danger_border(&self) -> Hsla {
        self.components.danger_border()
    }

    /// Subtle semantic warning surface fill tint calibrated for light, dark, and high-contrast modes.
    #[inline]
    #[must_use]
    pub fn warning_tint(&self) -> Hsla {
        self.components.warning_tint()
    }

    /// Semantic warning border color calibrated for light, dark, and high-contrast modes.
    #[inline]
    #[must_use]
    pub fn warning_border(&self) -> Hsla {
        self.components.warning_border()
    }

    /// Policy- and high-contrast-aware elevation shadow (returns empty `Vec` when `shadow_alpha <= 0.0`).
    #[inline]
    #[must_use]
    pub fn elevation_shadow(&self, elevation: Elevation, policy: &MotionPolicy) -> Vec<BoxShadow> {
        self.components.elevation_shadow(elevation, policy)
    }

    /// Returns a cloned [`ResolvedTheme`] carrying both `ui_scale` (`0.75..=2.0`) and `compact`
    /// density settings, incrementing `theme_gen` whenever either changes.
    #[must_use]
    pub fn with_ui_preferences(&self, ui_scale: f32, compact: bool) -> Self {
        let clamped = UiScale::new(ui_scale).factor();
        let mut next = self.clone();
        let scale_changed = (next.components.ui_scale - clamped).abs() > 0.0005;
        let density_changed = next.components.compact != compact;
        if scale_changed || density_changed {
            next.components.ui_scale = clamped;
            if density_changed {
                next.components = next
                    .components
                    .with_density(DensityMode::from_compact(compact));
            }
            next.theme_gen = NEXT_THEME_GEN.fetch_add(1, Ordering::Relaxed);
        }
        next
    }

    /// Computes all Z0–Z5 surface tokens, quiet native chrome tokens, and the `[Hsla; 256]` LUT.
    pub fn resolve(palette: &ThemePalette, surface_style: &SurfaceStyle) -> Self {
        let high_contrast = palette.high_contrast;
        let mut surface_style = surface_style.clamped();
        if high_contrast {
            surface_style.backdrop_mode = BackdropMode::Opaque;
            surface_style.window_opacity = 1.0;
            surface_style.chrome_opacity = 1.0;
            surface_style.blur_radius = 0.0;
        }
        let (eff_window_opacity, eff_chrome_opacity) = match surface_style.backdrop_mode {
            BackdropMode::Opaque => (1.0, 1.0),
            BackdropMode::Acrylic => (surface_style.window_opacity, surface_style.chrome_opacity),
            BackdropMode::Transparent => (
                surface_style.window_opacity,
                surface_style
                    .chrome_opacity
                    .max(SurfaceStyle::TRANSPARENT_CHROME_OPACITY_FLOOR),
            ),
        };

        let c = &palette.colors;
        let is_light = palette.is_light;
        let opaque_mode = high_contrast || surface_style.backdrop_mode == BackdropMode::Opaque;

        let harmonized_chrome_rgb = if high_contrast {
            c.surface
        } else {
            c.surface.lerp(c.bg, 0.28)
        };
        let z2_alpha = eff_chrome_opacity;
        let z3_alpha = if opaque_mode {
            1.0
        } else {
            (eff_chrome_opacity + 0.08).clamp(0.55, 0.94)
        };
        let z4_alpha = if opaque_mode {
            1.0
        } else {
            (eff_chrome_opacity + 0.14).clamp(0.88, 0.96)
        };
        let z5_alpha = if opaque_mode { 1.0 } else { 0.96 };

        let neutral_ink = if is_light {
            RgbColor::new(24, 28, 42)
        } else {
            RgbColor::WHITE
        };
        let (
            subtle_border,
            divider_hairline,
            control_bg,
            control_hover_bg,
            control_active_bg,
            pill_bg,
            accent_subtle_bg,
            tab_inactive_text,
            elevation_shadow_alpha,
            hairline_border,
            elevated_border,
            overlay_border,
            specular_rim,
            focus_ring,
            selection_bg,
            scrollbar_thumb,
            scrollbar_thumb_hover,
        ) = if high_contrast {
            (
                rgb_to_hsla(c.border, 0.85),
                rgb_to_hsla(c.border, 0.90),
                rgb_to_hsla(c.surface, 1.0),
                rgb_to_hsla(c.elevated, 1.0),
                rgb_to_hsla(c.accent, if is_light { 0.22 } else { 0.26 }),
                rgb_to_hsla(c.elevated, 1.0),
                rgb_to_hsla(c.accent, if is_light { 0.16 } else { 0.22 }),
                rgb_to_hsla(c.text_muted, 1.0),
                0.0,
                rgb_to_hsla(c.border, 0.92),
                rgb_to_hsla(c.border, 0.96),
                rgb_to_hsla(c.border, 1.0),
                rgb_to_hsla(c.border, 0.65),
                rgb_to_hsla(c.accent, 1.0),
                rgb_to_hsla(c.selection_bg, 0.92),
                rgb_to_hsla(c.border, 0.78),
                rgb_to_hsla(c.accent, 0.95),
            )
        } else {
            let hairline_alpha = if is_light { 0.55 } else { 0.42 };
            let specular_alpha = if is_light { 0.62 } else { 0.10 };
            let focus_ring_alpha = if surface_style.focus_glow {
                if is_light { 0.65 } else { 0.72 }
            } else {
                0.48
            };
            let ov_border = if surface_style.backdrop_mode == BackdropMode::Acrylic {
                if is_light {
                    rgb_to_hsla(c.border.lerp(RgbColor::new(24, 28, 42), 0.14), 0.68)
                } else {
                    rgb_to_hsla(c.border.lerp(RgbColor::WHITE, 0.16), 0.62)
                }
            } else {
                rgb_to_hsla(c.border, if is_light { 0.78 } else { 0.72 })
            };
            (
                rgb_to_hsla(neutral_ink, if is_light { 0.11 } else { 0.10 }),
                rgb_to_hsla(neutral_ink, if is_light { 0.12 } else { 0.10 }),
                rgb_to_hsla(neutral_ink, if is_light { 0.045 } else { 0.055 }),
                rgb_to_hsla(neutral_ink, if is_light { 0.085 } else { 0.10 }),
                rgb_to_hsla(neutral_ink, if is_light { 0.13 } else { 0.15 }),
                rgb_to_hsla(neutral_ink, if is_light { 0.065 } else { 0.075 }),
                rgb_to_hsla(c.accent, if is_light { 0.13 } else { 0.15 }),
                rgb_to_hsla(c.text_muted, if is_light { 0.90 } else { 0.86 }),
                if is_light { 0.12 } else { 0.38 },
                rgb_to_hsla(c.border, hairline_alpha),
                rgb_to_hsla(c.border, if is_light { 0.65 } else { 0.55 }),
                ov_border,
                rgb_to_hsla(RgbColor::WHITE, specular_alpha),
                rgb_to_hsla(c.accent, focus_ring_alpha),
                rgb_to_hsla(c.selection_bg, 0.65),
                rgb_to_hsla(c.text_muted, if is_light { 0.38 } else { 0.30 }),
                rgb_to_hsla(c.text_muted, if is_light { 0.62 } else { 0.56 }),
            )
        };
        let accent_fg = rgb_to_hsla(accent_foreground_rgb(c.accent), 1.0);
        let focus_glow_color = if surface_style.focus_glow && !high_contrast {
            rgb_to_hsla(c.accent, if is_light { 0.12 } else { 0.15 })
        } else {
            transparent_black()
        };
        let modal_scrim = if is_light {
            rgb_to_hsla(
                RgbColor::new(24, 28, 42),
                if high_contrast { 0.40 } else { 0.24 },
            )
        } else {
            rgb_to_hsla(RgbColor::BLACK, if high_contrast { 0.70 } else { 0.44 })
        };
        let unfocused_pane_veil = if surface_style.dim_unfocused_panes && !high_contrast {
            if is_light {
                rgb_to_hsla(neutral_ink, 0.045)
            } else {
                rgb_to_hsla(c.bg, 0.10)
            }
        } else {
            transparent_black()
        };

        let ansi_rgb = palette.ansi.as_array();
        let ansi = ansi_rgb.map(|rgb| rgb_to_hsla(rgb, 1.0));
        let ansi256 = std::array::from_fn(|idx| {
            if idx < 16 {
                ansi[idx]
            } else {
                let code = u8::try_from(idx).unwrap_or(u8::MAX);
                rgb_to_hsla(resolve_xterm_256(code, &ansi_rgb), 1.0)
            }
        });

        let chrome_bg = rgb_to_hsla(harmonized_chrome_rgb, z2_alpha);
        let theme_gen = NEXT_THEME_GEN.fetch_add(1, Ordering::Relaxed);

        let window_bg = rgb_to_hsla(c.bg, eff_window_opacity);
        let surface = rgb_to_hsla(c.surface, z2_alpha);
        let elevated = rgb_to_hsla(c.elevated, z3_alpha);
        let text = rgb_to_hsla(c.text, 1.0);
        let text_muted = rgb_to_hsla(c.text_muted, 1.0);
        let accent = rgb_to_hsla(c.accent, 1.0);
        let success = rgb_to_hsla(c.success, 1.0);
        let warning = rgb_to_hsla(c.warning, 1.0);
        let danger = rgb_to_hsla(c.danger, 1.0);
        let popover_bg = rgb_to_hsla(c.surface, z4_alpha);
        let modal_bg = rgb_to_hsla(c.surface, z5_alpha);

        let components = pawsh_components::ComponentTheme {
            is_light,
            bg: window_bg,
            surface,
            elevated,
            modal_bg,
            popover_bg,
            scrim: modal_scrim,
            text,
            text_muted,
            accent,
            accent_fg,
            accent_subtle: accent_subtle_bg,
            success,
            warning,
            danger,
            border_subtle: subtle_border,
            border_divider: divider_hairline,
            border_overlay: overlay_border,
            specular_rim,
            focus_ring,
            control_bg,
            control_hover: control_hover_bg,
            control_active: control_active_bg,
            pill_bg,
            shadow_alpha: elevation_shadow_alpha,
            radius_xs: DensityMetrics::COMFORTABLE.radius_xs,
            radius_sm: DensityMetrics::COMFORTABLE.radius_sm,
            radius_md: DensityMetrics::COMFORTABLE.radius_md,
            radius_lg: DensityMetrics::COMFORTABLE.radius_lg,
            acrylic_blur: !high_contrast && surface_style.backdrop_mode == BackdropMode::Acrylic,
            blur_radius: if !high_contrast && surface_style.backdrop_mode == BackdropMode::Acrylic {
                surface_style.blur_radius
            } else {
                0.0
            },
            ui_scale: 1.0,
            high_contrast,
            compact: false,
            metrics: DensityMetrics::COMFORTABLE,
        };

        let terminal_theme_gen = compute_terminal_theme_gen(palette, &ansi_rgb, eff_window_opacity);

        Self {
            theme_gen,
            terminal_theme_gen,
            palette: palette.clone(),
            surface_style,
            eff_window_opacity,
            eff_chrome_opacity,

            window_bg,
            chrome_bg,
            surface,
            elevated,
            border: hairline_border,
            text,
            text_muted,
            accent,
            accent_fg,
            success,
            warning,
            danger,
            term_bg: rgb_to_hsla(c.term_bg, eff_window_opacity),
            term_fg: rgb_to_hsla(c.term_fg, 1.0),
            cursor: rgb_to_hsla(c.cursor, 1.0),
            cursor_text: rgb_to_hsla(c.cursor_text, 1.0),
            selection_bg,
            selection_fg: rgb_to_hsla(c.selection_fg, 1.0),

            titlebar_bg: chrome_bg,
            sidebar_bg: rgb_to_hsla(
                harmonized_chrome_rgb,
                if opaque_mode {
                    1.0
                } else {
                    (z2_alpha - 0.02).max(0.40)
                },
            ),
            tab_active_bg: if opaque_mode {
                rgb_to_hsla(c.elevated, 1.0)
            } else {
                rgb_to_hsla(c.elevated, (z3_alpha - 0.06).clamp(0.45, 0.88))
            },
            tab_hover_bg: control_hover_bg,
            pane_header_bg: rgb_to_hsla(c.surface, z2_alpha),
            status_bar_bg: chrome_bg,
            popover_bg,
            modal_bg,
            modal_scrim,

            hairline_border,
            elevated_border,
            overlay_border,
            specular_rim,
            focus_ring,
            focus_glow: focus_glow_color,
            unfocused_pane_veil,
            scrollbar_thumb,
            scrollbar_thumb_hover,

            subtle_border,
            divider_hairline,
            control_bg,
            control_hover_bg,
            control_active_bg,
            tab_inactive_text,
            pill_bg,
            accent_subtle_bg,
            elevation_shadow_alpha,
            components,

            ansi,
            ansi_rgb,
            ansi256,
        }
    }

    /// O(1) packed terminal color resolution using the pre-resolved `[Hsla; 256]` LUT.
    #[inline]
    pub fn resolve_packed_color(
        &self,
        packed: PackedColor,
        is_fg: bool,
        is_bold: bool,
        bold_as_bright: bool,
    ) -> Hsla {
        match packed.tag() {
            PackedColor::TAG_DEFAULT_FG => {
                if is_fg {
                    self.term_fg
                } else {
                    self.term_bg
                }
            }
            PackedColor::TAG_DEFAULT_BG => self.term_bg,
            PackedColor::TAG_INDEXED => {
                let idx = (packed.raw_bits() & 0xFF) as u8;
                let effective = if is_fg && is_bold && bold_as_bright && idx < 8 {
                    idx + 8
                } else {
                    idx
                };
                self.ansi256[effective as usize]
            }
            PackedColor::TAG_RGB => {
                rgb_to_hsla(RgbColor::from_u32(packed.raw_bits() & 0x00FF_FFFF), 1.0)
            }
            _ => self.term_fg,
        }
    }

    /// O(1) packed color resolution with optional SGR `DIM` attenuation.
    #[inline]
    pub fn resolve_packed_color_with_dim(
        &self,
        packed: PackedColor,
        is_fg: bool,
        is_bold: bool,
        bold_as_bright: bool,
        is_dim: bool,
    ) -> Hsla {
        let mut color = self.resolve_packed_color(packed, is_fg, is_bold, bold_as_bright);
        if is_dim {
            color.a *= 0.62;
        }
        color
    }

    /// Resolves a symbolic [`ColorSpec`] using the O(1) `[Hsla; 256]` LUT.
    #[inline]
    pub fn resolve_cell_color(
        &self,
        spec: ColorSpec,
        is_fg: bool,
        is_bold: bool,
        bold_as_bright: bool,
    ) -> Hsla {
        self.resolve_packed_color(PackedColor::from(spec), is_fg, is_bold, bold_as_bright)
    }

    /// Resolves a symbolic [`ColorSpec`] and optionally applies SGR `DIM` attenuation.
    #[inline]
    pub fn resolve_cell_color_with_dim(
        &self,
        spec: ColorSpec,
        is_fg: bool,
        is_bold: bool,
        bold_as_bright: bool,
        is_dim: bool,
    ) -> Hsla {
        self.resolve_packed_color_with_dim(
            PackedColor::from(spec),
            is_fg,
            is_bold,
            bold_as_bright,
            is_dim,
        )
    }
}

/// Computes a contrast-aware hairline border for circular color swatches so bright swatches
/// stay visible on Light surfaces and deep dark swatches stay visible on Dark surfaces.
#[inline]
#[must_use]
pub fn swatch_dot_border(swatch_rgb: RgbColor, theme: &ResolvedTheme) -> Hsla {
    if theme.palette.high_contrast {
        return theme.elevated_border;
    }
    let lum = relative_luminance(swatch_rgb);
    if theme.palette.is_light {
        let alpha = if lum > 0.65 { 0.34 } else { 0.16 };
        rgb_to_hsla(RgbColor::new(15, 23, 42), alpha)
    } else {
        let alpha = if lum < 0.08 { 0.34 } else { 0.16 };
        rgb_to_hsla(RgbColor::WHITE, alpha)
    }
}

/// Resolves the semantic 6px status dot color for any [`ConnectionState`].
pub fn status_dot_color(state: &ConnectionState, theme: &ResolvedTheme) -> Hsla {
    match state {
        ConnectionState::Connected => theme.success,
        ConnectionState::Connecting
        | ConnectionState::Authenticating
        | ConnectionState::Reconnecting { .. } => theme.warning,
        ConnectionState::Failed { .. } | ConnectionState::Disconnected { reason: Some(_) } => {
            theme.danger
        }
        ConnectionState::Disconnected { reason: None } => theme.text_muted,
    }
}

/// Human-readable short status label for status bars and session lists.
pub fn status_label(state: &ConnectionState) -> String {
    match state {
        ConnectionState::Connected => "Connected".to_string(),
        ConnectionState::Connecting => "Connecting…".to_string(),
        ConnectionState::Authenticating => "Authenticating…".to_string(),
        ConnectionState::Reconnecting { attempt } => format!("Reconnecting (#{attempt})…"),
        ConnectionState::Disconnected { reason: Some(r) } => format!("Disconnected · {r}"),
        ConnectionState::Disconnected { reason: None } => "Disconnected".to_string(),
        ConnectionState::Failed { error } => {
            if error.chars().count() > 36 {
                let truncated: String = error.chars().take(36).collect();
                format!("Error · {truncated}…")
            } else {
                format!("Error · {error}")
            }
        }
    }
}

/// Zero-allocation (for static connection states) localized status label as a GPUI [`SharedString`].
pub fn status_label_shared(state: &ConnectionState, i18n: &I18nSnapshot) -> SharedString {
    match state {
        ConnectionState::Connected => i18n.msg(CoreKey::StatusConnected).into_shared(),
        ConnectionState::Connecting => i18n.msg(CoreKey::StatusConnecting).into_shared(),
        ConnectionState::Authenticating => i18n.msg(CoreKey::StatusAuthenticating).into_shared(),
        ConnectionState::Reconnecting { attempt } => {
            SharedString::from(i18n.fmt(CoreKey::status_reconnecting(*attempt)))
        }
        ConnectionState::Disconnected { reason: Some(r) } => {
            SharedString::from(format!("{} · {r}", i18n.msg(CoreKey::StatusDisconnected)))
        }
        ConnectionState::Disconnected { reason: None } => {
            i18n.msg(CoreKey::StatusDisconnected).into_shared()
        }
        ConnectionState::Failed { error } => {
            if error.chars().count() > 36 {
                let truncated: String = error.chars().take(36).collect();
                let msg = format!("{truncated}…");
                SharedString::from(i18n.fmt(CoreKey::status_error(&msg)))
            } else {
                SharedString::from(i18n.fmt(CoreKey::status_error(error)))
            }
        }
    }
}

/// Resolves an optional semantic/hex color tag to `Hsla`.
pub fn resolve_color_tag(tag: Option<&str>, theme: &ResolvedTheme) -> Option<Hsla> {
    let raw = tag?.trim();
    if raw.is_empty() {
        return None;
    }
    match raw.to_ascii_lowercase().as_str() {
        "accent" | "blue" => Some(theme.accent),
        "success" | "green" => Some(theme.success),
        "warning" | "yellow" | "amber" => Some(theme.warning),
        "danger" | "red" => Some(theme.danger),
        "magenta" | "purple" => Some(rgb_to_hsla(theme.palette.ansi.magenta, 1.0)),
        "cyan" => Some(rgb_to_hsla(theme.palette.ansi.cyan, 1.0)),
        _ => RgbColor::from_hex(raw).ok().map(|c| rgb_to_hsla(c, 1.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_theme_populates_256_lut_and_increments_gen() {
        let a = ResolvedTheme::resolve(&ThemePalette::core_default(), &SurfaceStyle::core_opaque());
        let b = ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::acrylic_default(),
        );
        assert!(b.theme_gen > a.theme_gen);
        assert_eq!(a.eff_window_opacity, 1.0);
        assert!(!a.components.acrylic_blur);
        assert_eq!(a.components.blur_radius, 0.0);
        assert!(b.components.acrylic_blur);
        assert!(b.components.blur_radius > 0.0);
        assert_eq!(a.ansi256[1], a.ansi[1]);
        assert_eq!(
            a.resolve_packed_color(PackedColor::indexed(1), true, true, true),
            a.ansi[9]
        );
        assert_eq!(
            a.resolve_packed_color(PackedColor::indexed(196), true, false, true),
            rgb_to_hsla(RgbColor::new(255, 0, 0), 1.0)
        );
    }

    #[test]
    fn status_label_truncates_multibyte_utf8_safely() {
        let multi =
            "连接失败：主机密钥验证错误——服务器返回了非预期指纹信息—请立即检查网络环境并确认安全";
        let label = status_label(&ConnectionState::Failed {
            error: multi.to_string(),
        });
        assert!(label.starts_with("Error · "));
        assert!(label.ends_with('…'));
        assert_eq!(label.chars().count(), "Error · ".chars().count() + 36 + 1);
    }

    #[test]
    fn core_default_for_tone_returns_cached_light_and_dark_themes() {
        let dark_a = ResolvedTheme::core_default_for_tone(ThemeTone::Dark);
        let dark_b = ResolvedTheme::core_default();
        assert!(Arc::ptr_eq(&dark_a, &dark_b));
        assert!(!dark_a.palette.is_light);

        let light_a = ResolvedTheme::core_default_for_tone(ThemeTone::Light);
        let light_b = ResolvedTheme::core_light_default();
        assert!(Arc::ptr_eq(&light_a, &light_b));
        assert!(light_a.palette.is_light);
        assert_ne!(dark_a.theme_gen, light_a.theme_gen);
    }

    #[test]
    fn status_label_shared_formats_en_and_zh_cn() {
        let reg = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En);
        let en = reg.snapshot();
        assert_eq!(
            status_label_shared(&ConnectionState::Connected, &en).as_ref(),
            "Connected"
        );
        assert_eq!(
            status_label_shared(&ConnectionState::Reconnecting { attempt: 3 }, &en).as_ref(),
            "Reconnecting (#3)…"
        );

        reg.set_locale(pawsh_core::Locale::ZhCn);
        let zh = reg.snapshot();
        assert_eq!(
            status_label_shared(&ConnectionState::Connected, &zh).as_ref(),
            "已连接"
        );
        assert!(
            status_label_shared(&ConnectionState::Reconnecting { attempt: 2 }, &zh).contains('2')
        );
    }

    #[test]
    fn accent_fg_adapts_and_meets_wcag_aa_for_any_system_accent() {
        use pawsh_core::contrast_ratio;

        // Dark and mid accents -> white button text
        for dark_or_mid in [
            RgbColor::BLACK,
            RgbColor::from_u32(0x0078D4), // Windows default blue
            RgbColor::from_u32(0x2563EB), // Core Light blue
            RgbColor::from_u32(0x6D28D9), // Deep purple
            RgbColor::from_u32(0x991B1B), // Crimson
        ] {
            let fg = accent_foreground_rgb(dark_or_mid);
            assert_eq!(fg, RgbColor::WHITE, "expected white fg for {dark_or_mid}");
            assert!(contrast_ratio(fg, dark_or_mid) >= 4.5);
        }

        // Bright yellow/cyan/pastel accents -> dark ink button text
        for bright in [
            RgbColor::WHITE,
            RgbColor::from_u32(0xFFCC00), // macOS Yellow
            RgbColor::from_u32(0xFFFF00),
            RgbColor::from_u32(0x22D3EE), // Bright cyan
            RgbColor::from_u32(0x34C759), // macOS Green
            RgbColor::from_u32(0x5B9CF6), // Core Dark blue
        ] {
            let fg = accent_foreground_rgb(bright);
            assert_eq!(fg, RgbColor::BLACK, "expected dark fg for {bright}");
            assert!(contrast_ratio(fg, bright) >= 4.5);
        }

        // Dense 3D RGB cube sweep verifying >= 4.5:1 invariant across the entire color gamut
        for r in (0u8..=255).step_by(17) {
            for g in (0u8..=255).step_by(17) {
                for b in (0u8..=255).step_by(17) {
                    let c = RgbColor::new(r, g, b);
                    let fg = accent_foreground_rgb(c);
                    let ratio = contrast_ratio(fg, c);
                    assert!(
                        ratio >= 4.5,
                        "contrast ratio {ratio:.3} < 4.5 for accent {c} with fg {fg}"
                    );
                }
            }
        }

        // ResolvedTheme::resolve populates `accent_fg` consistently
        let yellow_palette = ThemePalette::core_default().with_accent(RgbColor::from_u32(0xFFCC00));
        let resolved_yellow = ResolvedTheme::resolve(&yellow_palette, &SurfaceStyle::core_opaque());
        assert_eq!(resolved_yellow.accent_fg, rgb_to_hsla(RgbColor::BLACK, 1.0));

        let blue_palette =
            ThemePalette::core_light_default().with_accent(RgbColor::from_u32(0x0078D4));
        let resolved_blue = ResolvedTheme::resolve(&blue_palette, &SurfaceStyle::core_opaque());
        assert_eq!(resolved_blue.accent_fg, rgb_to_hsla(RgbColor::WHITE, 1.0));
        assert_eq!(resolved_blue.components.accent, resolved_blue.accent);
        assert_eq!(resolved_blue.components.accent_fg, resolved_blue.accent_fg);
        assert!(resolved_blue.components.is_light);
    }

    #[test]
    fn high_contrast_theme_forces_opaque_and_ui_preferences_updates_density() {
        let hc_dark = ResolvedTheme::resolve(
            &ThemePalette::core_high_contrast_dark(),
            &SurfaceStyle::acrylic_default(),
        );
        assert_eq!(hc_dark.surface_style.backdrop_mode, BackdropMode::Opaque);
        assert_eq!(hc_dark.eff_window_opacity, 1.0);
        assert_eq!(hc_dark.eff_chrome_opacity, 1.0);
        assert!(!hc_dark.components.acrylic_blur);
        assert_eq!(hc_dark.components.blur_radius, 0.0);
        assert!(hc_dark.components.high_contrast);
        assert_eq!(hc_dark.elevation_shadow_alpha, 0.0);
        assert!(hc_dark.subtle_border.a >= 0.85);
        assert!(hc_dark.divider_hairline.a >= 0.90);

        let compact = hc_dark.with_ui_preferences(1.25, true);
        assert!(compact.theme_gen > hc_dark.theme_gen);
        assert!((compact.components.ui_scale - 1.25).abs() < 1e-4);
        assert!(compact.components.compact);
        assert_eq!(compact.components.radius_sm, 5.0);

        let comfortable = compact.with_ui_preferences(compact.components.ui_scale, false);
        assert!(comfortable.theme_gen > compact.theme_gen);
        assert!(!comfortable.components.compact);
        assert_eq!(comfortable.components.radius_sm, 6.0);

        // High-contrast mode allocates zero shadows through ResolvedTheme.
        let ultra = MotionPolicy::ultra();
        assert_eq!(hc_dark.elevation_shadow(Elevation::Modal, &ultra).len(), 0);
        assert_eq!(
            hc_dark.elevation_shadow(Elevation::Popover, &ultra).len(),
            0
        );
        assert_eq!(
            hc_dark.elevation_shadow(Elevation::Control, &ultra).len(),
            0
        );
        assert_eq!(
            swatch_dot_border(RgbColor::WHITE, &hc_dark),
            hc_dark.elevated_border
        );

        // Normal themes produce contrast-aware swatch borders and tier-capped elevation shadows
        // (Full: 2 passes, BalancedLite [animated_shadows=false]: 1 pass, Flat [LowEnd]: 0 passes).
        let dark = ResolvedTheme::core_default();
        let light = ResolvedTheme::core_light_default();
        let mut balanced_lite = MotionPolicy::balanced();
        balanced_lite.animated_shadows = false;
        assert_eq!(dark.elevation_shadow(Elevation::Modal, &ultra).len(), 2);
        assert_eq!(
            dark.elevation_shadow(Elevation::Modal, &balanced_lite)
                .len(),
            1
        );
        assert_eq!(
            dark.elevation_shadow(Elevation::Modal, &MotionPolicy::low_end())
                .len(),
            0
        );
        assert!(
            swatch_dot_border(RgbColor::BLACK, &dark).a
                > swatch_dot_border(RgbColor::WHITE, &dark).a
        );
        assert!(
            swatch_dot_border(RgbColor::WHITE, &light).a
                > swatch_dot_border(RgbColor::BLACK, &light).a
        );
    }

    #[test]
    fn terminal_theme_gen_stays_stable_across_chrome_opacity_blur_and_ui_preferences() {
        let palette = ThemePalette::core_default();
        let base_style = SurfaceStyle::acrylic_default();
        let base = ResolvedTheme::resolve(&palette, &base_style);
        assert_ne!(base.terminal_theme_gen, 0);

        // Chrome-only tweaks bump `theme_gen` (chrome/kit) while preserving `terminal_theme_gen`.
        let chrome_tweaked = ResolvedTheme::resolve(
            &palette,
            &SurfaceStyle {
                chrome_opacity: 0.65,
                blur_radius: 12.0,
                terminal_padding: 18.0,
                focus_glow: false,
                dim_unfocused_panes: false,
                ..base_style
            },
        );
        assert!(chrome_tweaked.theme_gen > base.theme_gen);
        assert_eq!(chrome_tweaked.terminal_theme_gen, base.terminal_theme_gen);

        // Scale and density preferences keep `terminal_theme_gen` invariant.
        let scaled = base.with_ui_preferences(1.5, true);
        assert!(scaled.theme_gen > base.theme_gen);
        assert_eq!(scaled.terminal_theme_gen, base.terminal_theme_gen);

        // Changing terminal window opacity or palette colors invalidates `terminal_theme_gen`.
        let diff_win_opacity = ResolvedTheme::resolve(
            &palette,
            &SurfaceStyle {
                window_opacity: 0.60,
                ..base_style
            },
        );
        assert_ne!(diff_win_opacity.terminal_theme_gen, base.terminal_theme_gen);

        let diff_palette = ResolvedTheme::resolve(&ThemePalette::core_light_default(), &base_style);
        assert_ne!(diff_palette.terminal_theme_gen, base.terminal_theme_gen);
    }

    #[test]
    fn pane_opacity_and_bg_tint_honor_high_contrast_and_update_terminal_theme_gen() {
        let dark = ResolvedTheme::core_default();
        let translucent = dark.with_pane_terminal_opacity(0.72);
        assert!((translucent.eff_window_opacity - 0.72).abs() < 0.001);
        assert!((translucent.term_bg.a - 0.72).abs() < 0.01);
        assert_ne!(translucent.terminal_theme_gen, dark.terminal_theme_gen);

        let tinted = dark.with_pane_bg_tint(RgbColor::from_u32(0xDC2626), 0.10);
        assert_ne!(tinted.palette.colors.term_bg, dark.palette.colors.term_bg);
        assert!(
            pawsh_core::contrast_ratio(
                tinted.palette.colors.term_fg,
                tinted.palette.colors.term_bg
            ) >= 4.5
        );
        assert_ne!(tinted.terminal_theme_gen, dark.terminal_theme_gen);

        // High Contrast themes MUST ignore both translucency and background tint washes.
        let hc_dark = ResolvedTheme::core_high_contrast_dark_default();
        let hc_op = hc_dark.with_pane_terminal_opacity(0.60);
        assert!((hc_op.eff_window_opacity - 1.0).abs() < 0.001);
        assert_eq!(hc_op.terminal_theme_gen, hc_dark.terminal_theme_gen);

        let hc_tinted = hc_dark.with_pane_bg_tint(RgbColor::from_u32(0xDC2626), 0.15);
        assert_eq!(
            hc_tinted.palette.colors.term_bg,
            hc_dark.palette.colors.term_bg
        );
        assert_eq!(hc_tinted.terminal_theme_gen, hc_dark.terminal_theme_gen);
    }
}
