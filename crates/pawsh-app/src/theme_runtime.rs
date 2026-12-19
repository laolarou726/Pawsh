//! Live GPUI theme runtime converting [`pawsh_config::Theme`] + [`pawsh_config::AcrylicSettings`]
//! into pre-computed `gpui::Hsla` / `gpui::Rgba` colors for instant zero-restart updates.

use gpui::{Hsla, Rgba, rgba};
use pawsh_config::{AcrylicSettings, BackdropMode, Theme};
use pawsh_core::RgbColor;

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

/// Resolved GPUI color palette derived from the active [`Theme`] and [`AcrylicSettings`].
#[derive(Clone, Debug)]
pub struct ResolvedTheme {
    pub theme: Theme,
    pub acrylic: AcrylicSettings,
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
    pub selection_bg: Hsla,
}

impl ResolvedTheme {
    pub fn resolve(theme: &Theme, acrylic: &AcrylicSettings) -> Self {
        let acrylic = acrylic.clamped();
        let (win_alpha, chrome_alpha) = match acrylic.backdrop_mode {
            BackdropMode::Opaque => (1.0, 1.0),
            BackdropMode::Acrylic | BackdropMode::Transparent => {
                (acrylic.window_opacity, acrylic.chrome_opacity)
            }
        };

        let c = &theme.colors;
        Self {
            theme: theme.clone(),
            acrylic,
            window_bg: rgb_to_hsla(c.bg, win_alpha),
            chrome_bg: rgb_to_hsla(c.surface, chrome_alpha),
            surface: rgb_to_hsla(c.surface, (chrome_alpha + 0.08).min(1.0)),
            elevated: rgb_to_hsla(c.elevated, (chrome_alpha + 0.14).min(1.0)),
            border: rgb_to_hsla(c.border, if theme.is_light { 0.45 } else { 0.55 }),
            text: rgb_to_hsla(c.text, 1.0),
            text_muted: rgb_to_hsla(c.text_muted, 1.0),
            accent: rgb_to_hsla(c.accent, 1.0),
            success: rgb_to_hsla(c.success, 1.0),
            warning: rgb_to_hsla(c.warning, 1.0),
            danger: rgb_to_hsla(c.danger, 1.0),
            term_bg: rgb_to_hsla(c.term_bg, win_alpha),
            term_fg: rgb_to_hsla(c.term_fg, 1.0),
            cursor: rgb_to_hsla(c.cursor, 1.0),
            selection_bg: rgb_to_hsla(c.selection_bg, 0.55),
        }
    }
}
