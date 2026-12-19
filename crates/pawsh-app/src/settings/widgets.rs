//! Reusable frosted-glass UI primitives shared across Settings tabs and quick popovers.

use super::state::{SettingsAction, SettingsCallback};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    BoxShadow, Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, point, px,
};
use pawsh_core::RgbColor;

/// Computes the high-legibility Z4 frosted glass fill for the Settings panel and popovers.
pub fn overlay_glass_bg(theme: &ResolvedTheme) -> Hsla {
    let alpha = match theme.acrylic.backdrop_mode {
        pawsh_config::BackdropMode::Opaque => 1.0,
        _ => (theme.acrylic.chrome_opacity + 0.14).clamp(0.88, 0.96),
    };
    rgb_to_hsla(theme.theme.colors.surface, alpha)
}

/// Computes an elevated Z3 control fill for cards, tracks, and inputs inside Settings.
pub fn control_bg(theme: &ResolvedTheme) -> Hsla {
    let alpha = match theme.acrylic.backdrop_mode {
        pawsh_config::BackdropMode::Opaque => 1.0,
        _ => (theme.acrylic.chrome_opacity + 0.12).clamp(0.76, 0.95),
    };
    rgb_to_hsla(theme.theme.colors.elevated, alpha)
}

/// Computes the subtle 1px hairline border color calibrated for dark vs light glass.
pub fn hairline_border(theme: &ResolvedTheme) -> Hsla {
    let alpha = if theme.theme.is_light { 0.85 } else { 0.72 };
    rgb_to_hsla(theme.theme.colors.border, alpha)
}

/// Returns a subtle accent-tinted surface fill for active pills and selected controls.
pub fn accent_soft_bg(theme: &ResolvedTheme) -> Hsla {
    rgb_to_hsla(
        theme.theme.colors.accent,
        if theme.theme.is_light { 0.14 } else { 0.18 },
    )
}

/// Returns the ambient elevation shadow for floating Z4 drawers and popovers.
pub fn overlay_shadow(theme: &ResolvedTheme) -> Vec<BoxShadow> {
    if theme.theme.is_light {
        vec![
            BoxShadow {
                color: rgb_to_hsla(RgbColor::from_u32(0x1E2438), 0.14),
                offset: point(px(-8.0), px(8.0)),
                blur_radius: px(28.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: rgb_to_hsla(RgbColor::from_u32(0x1E2438), 0.06),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(6.0),
                spread_radius: px(0.0),
                inset: false,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: rgb_to_hsla(RgbColor::BLACK, 0.45),
                offset: point(px(-10.0), px(10.0)),
                blur_radius: px(32.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: rgb_to_hsla(RgbColor::BLACK, 0.25),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(8.0),
                spread_radius: px(0.0),
                inset: false,
            },
        ]
    }
}

/// Renders an uppercase `11px` muted section header with optional right-side badge/readout.
pub fn section_header(
    title: impl Into<SharedString>,
    trailing: Option<SharedString>,
    theme: &ResolvedTheme,
) -> Div {
    let mut row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .mb(px(6.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(title.into()),
        );

    if let Some(right_text) = trailing {
        row = row.child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(right_text),
        );
    }
    row
}

/// Renders a crisp compact pill chip (selectable preset stop / option button).
pub fn preset_chip(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    disabled: bool,
    theme: &ResolvedTheme,
    action: SettingsAction,
    on_action: &SettingsCallback,
) -> impl IntoElement {
    let cb = on_action.clone();
    let bg = if active {
        accent_soft_bg(theme)
    } else {
        control_bg(theme)
    };
    let border = if active {
        theme.accent
    } else {
        hairline_border(theme)
    };
    let text = if disabled {
        rgb_to_hsla(theme.theme.colors.text_muted, 0.5)
    } else if active {
        theme.accent
    } else {
        theme.text
    };
    let hover_bg = if active {
        rgb_to_hsla(theme.theme.colors.accent, 0.24)
    } else {
        rgb_to_hsla(theme.theme.colors.elevated, 0.96)
    };

    let mut el = div()
        .id(id.into())
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(11.0))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(text)
        .child(label.into());

    if !disabled {
        el = el
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_, window, cx| {
                cb(action.clone(), window, cx);
            });
    }
    el
}

/// Renders an interactive button (`primary = true` uses accent fill).
pub fn action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    primary: bool,
    theme: &ResolvedTheme,
    action: SettingsAction,
    on_action: &SettingsCallback,
) -> impl IntoElement {
    let cb = on_action.clone();
    let (bg, border, text_color, hover_bg) = if primary {
        (
            accent_soft_bg(theme),
            rgb_to_hsla(theme.theme.colors.accent, 0.65),
            theme.accent,
            rgb_to_hsla(theme.theme.colors.accent, 0.26),
        )
    } else {
        (
            control_bg(theme),
            hairline_border(theme),
            theme.text,
            rgb_to_hsla(theme.theme.colors.elevated, 0.98),
        )
    };

    div()
        .id(id.into())
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text_color)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| {
            cb(action.clone(), window, cx);
        })
        .child(label.into())
}

/// Renders a `-` / `+` fine stepper micro-button.
pub fn step_button(
    id: impl Into<SharedString>,
    glyph: &'static str,
    disabled: bool,
    theme: &ResolvedTheme,
    action: SettingsAction,
    on_action: &SettingsCallback,
) -> impl IntoElement {
    let cb = on_action.clone();
    let hover_bg = rgb_to_hsla(theme.theme.colors.elevated, 0.98);
    let mut el = div()
        .id(id.into())
        .w(px(22.0))
        .h(px(22.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .bg(control_bg(theme))
        .border_1()
        .border_color(hairline_border(theme))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if disabled {
            rgb_to_hsla(theme.theme.colors.text_muted, 0.45)
        } else {
            theme.text
        })
        .child(glyph);

    if !disabled {
        el = el
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_, window, cx| {
                cb(action.clone(), window, cx);
            });
    }
    el
}

/// Renders a labeled boolean switch row with smooth pill toggle.
pub fn toggle_row(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    enabled: bool,
    theme: &ResolvedTheme,
    action: SettingsAction,
    on_action: &SettingsCallback,
) -> impl IntoElement {
    let cb = on_action.clone();
    let track_bg = if enabled {
        theme.accent
    } else {
        rgb_to_hsla(theme.theme.colors.border, 0.85)
    };
    let knob_color = rgb_to_hsla(RgbColor::WHITE, 0.98);
    let row_hover = rgb_to_hsla(theme.theme.colors.elevated, 0.60);

    div()
        .id(id.into())
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .bg(control_bg(theme))
        .border_1()
        .border_color(hairline_border(theme))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .cursor_pointer()
        .hover(move |s| s.bg(row_hover))
        .on_click(move |_, window, cx| {
            cb(action.clone(), window, cx);
        })
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(subtitle.into()),
                ),
        )
        .child(
            div()
                .w(px(34.0))
                .h(px(19.0))
                .rounded(px(999.0))
                .bg(track_bg)
                .p(px(2.0))
                .flex()
                .items_center()
                .when(enabled, |d| d.justify_end())
                .when(!enabled, |d| d.justify_start())
                .child(div().w(px(15.0)).h(px(15.0)).rounded(px(999.0)).bg(knob_color)),
        )
}

/// Helper trait adding `.when(cond, f)` ergonomics for fluent GPUI builder chains.
pub trait WhenExt: Sized {
    fn when(self, condition: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if condition { f(self) } else { self }
    }
}

impl<T> WhenExt for T {}
