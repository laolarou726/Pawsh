//! Live GPUI theme runtime converting [`pawsh_config::Theme`] + [`pawsh_config::AcrylicSettings`]
//! into pre-computed Z0–Z5 glass tokens, quiet flagship native chrome tokens (Zed/Linear/Ghostty
//! aesthetic), and resolved 16/256/truecolor terminal palette colors for 0ms live updates.

use gpui::{Hsla, Rgba, rgba, transparent_black};
use pawsh_config::{AcrylicSettings, BackdropMode, Theme};
use pawsh_core::{ColorSpec, RgbColor, color::resolve_xterm_256};

/// Converts a [`pawsh_core::RgbColor`] with `alpha` (`0.0..=1.0`) into a GPUI [`Rgba`].
#[inline]
pub fn rgb_to_gpui(color: RgbColor, alpha: f32) -> Rgba {
    rgba(color.to_rgba_u32(alpha))
}

/// Converts a [`pawsh_core::RgbColor`] with `alpha` (`0.0..=1.0`) into a GPUI [`Hsla`].
#[inline]
pub fn rgb_to_hsla(color: RgbColor, alpha: f32) -> Hsla {
    rgb_to_gpui(color, alpha).into()
}

/// Resolved GPUI color palette derived from the active [`Theme`] and [`AcrylicSettings`],
/// combining the Z0–Z5 acrylic compositing stack (`docs/design-spec.md` §1) with quiet,
/// low-noise flagship native surface tokens.
#[derive(Clone, Debug)]
pub struct ResolvedTheme {
    pub theme: Theme,
    pub acrylic: AcrylicSettings,

    /// Effective terminal canvas opacity after applying [`BackdropMode`] rules.
    pub eff_window_opacity: f32,
    /// Effective frosted chrome opacity after applying [`BackdropMode`] rules.
    pub eff_chrome_opacity: f32,

    // Core tokens (preserved for full backward compatibility across UI modules)
    pub window_bg: Hsla,
    pub chrome_bg: Hsla,
    pub surface: Hsla,
    pub elevated: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
    pub term_bg: Hsla,
    pub term_fg: Hsla,
    pub cursor: Hsla,
    pub cursor_text: Hsla,
    pub selection_bg: Hsla,
    pub selection_fg: Hsla,

    // Z2–Z5 layered glass surface tokens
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

    // Refined quiet flagship native tokens (Zed / Linear / Ghostty aesthetic)
    /// Ultra-quiet 7% hairline border replacing loud structural boxes on chrome surfaces.
    pub subtle_border: Hsla,
    /// Crisp low-noise 1px separator between sidebar, titlebar, panes, and status bar.
    pub divider_hairline: Hsla,
    /// Quiet resting translucent control fill (buttons, recessed inputs) with no heavy outline.
    pub control_bg: Hsla,
    /// Subtle hover fill for toolbar buttons, sidebar items, and tab controls.
    pub control_hover_bg: Hsla,
    /// Active/pressed frosted control surface.
    pub control_active_bg: Hsla,
    /// Harmonized secondary text color for inactive tabs and subtle chrome labels.
    pub tab_inactive_text: Hsla,
    /// Quiet recessed surface for keyboard hints, badges, and status pills.
    pub pill_bg: Hsla,
    /// Soft accent wash for selected chips, active sidebar toggles, and active items.
    pub accent_subtle_bg: Hsla,
    /// Calibrated shadow opacity multiplier for floating Z4/Z5 surfaces (`0.38` dark / `0.12` light).
    pub elevation_shadow_alpha: f32,

    // Pre-resolved 16-color ANSI palette (indices 0..=15)
    pub ansi: [Hsla; 16],
    pub ansi_rgb: [RgbColor; 16],
}

impl ResolvedTheme {
    /// Computes all Z0–Z5 glass surface tokens, quiet native chrome tokens, and ANSI colors.
    pub fn resolve(theme: &Theme, acrylic: &AcrylicSettings) -> Self {
        let acrylic = acrylic.clamped();
        let (eff_window_opacity, eff_chrome_opacity) = match acrylic.backdrop_mode {
            BackdropMode::Opaque => (1.0, 1.0),
            BackdropMode::Acrylic => (acrylic.window_opacity, acrylic.chrome_opacity),
            BackdropMode::Transparent => {
                (acrylic.window_opacity, acrylic.chrome_opacity.max(0.72))
            }
        };

        let c = &theme.colors;
        let is_light = theme.is_light;
        let opaque_mode = acrylic.backdrop_mode == BackdropMode::Opaque;

        // Blend titlebar & sidebar harmoniously with window base so chrome feels part of the same glass sheet.
        let harmonized_chrome_rgb = c.surface.lerp(c.bg, 0.28);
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

        // Quiet refined hairline & specular alphas
        let neutral_ink = if is_light {
            RgbColor::new(24, 28, 42)
        } else {
            RgbColor::WHITE
        };
        let subtle_border = rgb_to_hsla(neutral_ink, if is_light { 0.09 } else { 0.07 });
        let divider_hairline = rgb_to_hsla(neutral_ink, if is_light { 0.11 } else { 0.08 });
        let control_bg = rgb_to_hsla(neutral_ink, if is_light { 0.04 } else { 0.045 });
        let control_hover_bg = rgb_to_hsla(neutral_ink, if is_light { 0.08 } else { 0.09 });
        let control_active_bg = rgb_to_hsla(neutral_ink, if is_light { 0.12 } else { 0.14 });
        let pill_bg = rgb_to_hsla(neutral_ink, if is_light { 0.06 } else { 0.065 });
        let accent_subtle_bg = rgb_to_hsla(c.accent, if is_light { 0.13 } else { 0.15 });
        let tab_inactive_text = rgb_to_hsla(c.text_muted, if is_light { 0.90 } else { 0.86 });
        let elevation_shadow_alpha = if is_light { 0.12 } else { 0.38 };

        let hairline_alpha = if is_light { 0.55 } else { 0.42 };
        let specular_alpha = if is_light { 0.50 } else { 0.055 };
        let focus_ring_alpha = if acrylic.focus_glow {
            if is_light { 0.65 } else { 0.72 }
        } else {
            0.48
        };
        let focus_glow_color = if acrylic.focus_glow {
            rgb_to_hsla(c.accent, if is_light { 0.12 } else { 0.15 })
        } else {
            transparent_black()
        };
        let modal_scrim = if is_light {
            rgb_to_hsla(RgbColor::new(24, 28, 42), 0.24)
        } else {
            rgb_to_hsla(RgbColor::BLACK, 0.44)
        };
        let unfocused_pane_veil = if acrylic.dim_unfocused_panes {
            rgb_to_hsla(c.bg, 0.08)
        } else {
            transparent_black()
        };

        let ansi_rgb = theme.ansi.as_array();
        let ansi = ansi_rgb.map(|rgb| rgb_to_hsla(rgb, 1.0));

        let chrome_bg = rgb_to_hsla(harmonized_chrome_rgb, z2_alpha);
        let hairline_border = rgb_to_hsla(c.border, hairline_alpha);

        Self {
            theme: theme.clone(),
            acrylic,
            eff_window_opacity,
            eff_chrome_opacity,

            window_bg: rgb_to_hsla(c.bg, eff_window_opacity),
            chrome_bg,
            surface: rgb_to_hsla(c.surface, z2_alpha),
            elevated: rgb_to_hsla(c.elevated, z3_alpha),
            border: hairline_border,
            text: rgb_to_hsla(c.text, 1.0),
            text_muted: rgb_to_hsla(c.text_muted, 1.0),
            accent: rgb_to_hsla(c.accent, 1.0),
            success: rgb_to_hsla(c.success, 1.0),
            warning: rgb_to_hsla(c.warning, 1.0),
            danger: rgb_to_hsla(c.danger, 1.0),
            term_bg: rgb_to_hsla(c.term_bg, eff_window_opacity),
            term_fg: rgb_to_hsla(c.term_fg, 1.0),
            cursor: rgb_to_hsla(c.cursor, 1.0),
            cursor_text: rgb_to_hsla(c.cursor_text, 1.0),
            selection_bg: rgb_to_hsla(c.selection_bg, 0.65),
            selection_fg: rgb_to_hsla(c.selection_fg, 1.0),

            titlebar_bg: chrome_bg,
            sidebar_bg: rgb_to_hsla(harmonized_chrome_rgb, (z2_alpha - 0.02).max(0.40)),
            tab_active_bg: if opaque_mode {
                rgb_to_hsla(c.elevated, 1.0)
            } else {
                rgb_to_hsla(c.elevated, (z3_alpha - 0.06).clamp(0.45, 0.88))
            },
            tab_hover_bg: control_hover_bg,
            pane_header_bg: rgb_to_hsla(c.surface, z2_alpha),
            status_bar_bg: chrome_bg,
            popover_bg: rgb_to_hsla(c.surface, z4_alpha),
            modal_bg: rgb_to_hsla(c.surface, z5_alpha),
            modal_scrim,

            hairline_border,
            elevated_border: rgb_to_hsla(c.border, if is_light { 0.65 } else { 0.55 }),
            overlay_border: rgb_to_hsla(c.border, if is_light { 0.78 } else { 0.72 }),
            specular_rim: rgb_to_hsla(RgbColor::WHITE, specular_alpha),
            focus_ring: rgb_to_hsla(c.accent, focus_ring_alpha),
            focus_glow: focus_glow_color,
            unfocused_pane_veil,
            scrollbar_thumb: rgb_to_hsla(c.text_muted, 0.30),
            scrollbar_thumb_hover: rgb_to_hsla(c.text_muted, 0.56),

            subtle_border,
            divider_hairline,
            control_bg,
            control_hover_bg,
            control_active_bg,
            tab_inactive_text,
            pill_bg,
            accent_subtle_bg,
            elevation_shadow_alpha,

            ansi,
            ansi_rgb,
        }
    }

    /// Resolves a terminal cell [`ColorSpec`] into a GPUI [`Hsla`] color using the active theme.
    #[inline]
    pub fn resolve_cell_color(
        &self,
        spec: &ColorSpec,
        is_fg: bool,
        is_bold: bool,
        bold_as_bright: bool,
    ) -> Hsla {
        match *spec {
            ColorSpec::DefaultFg => {
                if is_fg {
                    self.term_fg
                } else {
                    self.term_bg
                }
            }
            ColorSpec::DefaultBg => self.term_bg,
            ColorSpec::Indexed(idx) => {
                let effective_idx = if is_fg && is_bold && bold_as_bright && idx < 8 {
                    idx + 8
                } else {
                    idx
                };
                if effective_idx < 16 {
                    self.ansi[effective_idx as usize]
                } else {
                    rgb_to_hsla(resolve_xterm_256(effective_idx, &self.ansi_rgb), 1.0)
                }
            }
            ColorSpec::Rgb(rgb) => rgb_to_hsla(rgb, 1.0),
        }
    }

    /// Resolves a foreground/background cell color and optionally applies SGR `DIM` attenuation.
    #[inline]
    pub fn resolve_cell_color_with_dim(
        &self,
        spec: &ColorSpec,
        is_fg: bool,
        is_bold: bool,
        bold_as_bright: bool,
        is_dim: bool,
    ) -> Hsla {
        let mut color = self.resolve_cell_color(spec, is_fg, is_bold, bold_as_bright);
        if is_dim {
            color.a *= 0.62;
        }
        color
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_modes_follow_design_spec_opacity_formulas() {
        let theme = Theme::pawsh_obsidian();

        let opaque = ResolvedTheme::resolve(
            &theme,
            &AcrylicSettings {
                backdrop_mode: BackdropMode::Opaque,
                window_opacity: 0.60,
                chrome_opacity: 0.55,
                ..Default::default()
            },
        );
        assert_eq!(opaque.eff_window_opacity, 1.0);
        assert_eq!(opaque.eff_chrome_opacity, 1.0);
        assert!((opaque.term_bg.a - 1.0).abs() < 0.01);

        let transparent = ResolvedTheme::resolve(
            &theme,
            &AcrylicSettings {
                backdrop_mode: BackdropMode::Transparent,
                window_opacity: 0.65,
                chrome_opacity: 0.50,
                ..Default::default()
            },
        );
        assert_eq!(transparent.eff_window_opacity, 0.65);
        assert_eq!(transparent.eff_chrome_opacity, 0.72);
        // Quiet native tokens remain low-noise
        assert!(transparent.subtle_border.a < 0.12);
        assert!(transparent.control_bg.a < 0.08);
    }

    #[test]
    fn resolve_cell_color_handles_ansi_bold_as_bright_256_and_rgb() {
        let theme = Theme::pawsh_obsidian();
        let resolved = ResolvedTheme::resolve(&theme, &AcrylicSettings::default());

        let normal_red = resolved.resolve_cell_color(&ColorSpec::Indexed(1), true, false, true);
        let bright_red = resolved.resolve_cell_color(&ColorSpec::Indexed(1), true, true, true);
        assert_eq!(normal_red, resolved.ansi[1]);
        assert_eq!(bright_red, resolved.ansi[9]);

        let bold_no_bright = resolved.resolve_cell_color(&ColorSpec::Indexed(1), true, true, false);
        assert_eq!(bold_no_bright, resolved.ansi[1]);

        let c196 = resolved.resolve_cell_color(&ColorSpec::Indexed(196), true, false, true);
        assert_eq!(c196, rgb_to_hsla(RgbColor::new(255, 0, 0), 1.0));

        let custom = RgbColor::new(0x12, 0x34, 0x56);
        let rgb = resolved.resolve_cell_color(&ColorSpec::Rgb(custom), true, false, true);
        assert_eq!(rgb, rgb_to_hsla(custom, 1.0));

        let dimmed =
            resolved.resolve_cell_color_with_dim(&ColorSpec::DefaultFg, true, false, true, true);
        assert!((dimmed.a - 0.62).abs() < 0.01);
    }
}
