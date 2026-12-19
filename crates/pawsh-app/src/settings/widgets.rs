//! Quiet native macOS / Zed / Linear frosted-glass UI primitives shared across
//! Settings tabs and status-bar popovers.

use super::state::{SettingsAction, SettingsCallback};
use crate::icons::{ICON_SM, IconName, render_icon};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, BoxShadow, Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, point, px, relative,
};
use pawsh_core::RgbColor;

/// Subtle elevation shadow for the Settings slide-over drawer and floating popovers.
pub fn overlay_shadow(theme: &ResolvedTheme) -> Vec<BoxShadow> {
    let base = if theme.theme.is_light {
        RgbColor::from_u32(0x181C2A)
    } else {
        RgbColor::BLACK
    };
    let alpha = theme.elevation_shadow_alpha;
    vec![
        BoxShadow {
            color: rgb_to_hsla(base, alpha),
            offset: point(px(-8.0), px(8.0)),
            blur_radius: px(28.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: rgb_to_hsla(base, alpha * 0.45),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(6.0),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}

/// Crisp soft shadow under floating slider thumbs.
pub fn thumb_shadow(theme: &ResolvedTheme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgb_to_hsla(
            RgbColor::BLACK,
            if theme.theme.is_light { 0.20 } else { 0.45 },
        ),
        offset: point(px(0.0), px(1.0)),
        blur_radius: px(4.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

/// Quiet 1px horizontal section separator using `resolved.divider_hairline`.
pub fn section_divider(theme: &ResolvedTheme) -> Div {
    div()
        .w_full()
        .h(px(1.0))
        .bg(theme.divider_hairline)
        .my(px(2.0))
}

/// Understated `11px` muted section label with optional right-side caption.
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

/// Quiet selectable pill chip (zero thick borders; uses quiet translucent fills).
pub fn quiet_chip(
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
        theme.accent_subtle_bg
    } else {
        theme.control_bg
    };
    let hover_bg = if active {
        rgb_to_hsla(
            theme.theme.colors.accent,
            if theme.theme.is_light { 0.19 } else { 0.22 },
        )
    } else {
        theme.control_hover_bg
    };
    let text = if disabled {
        rgb_to_hsla(theme.theme.colors.text_muted, 0.45)
    } else if active {
        theme.accent
    } else {
        theme.text_muted
    };

    let mut el = div()
        .id(id.into())
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .bg(bg)
        .text_size(px(11.5))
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
            .hover(move |s| s.bg(hover_bg).text_color(if active { theme.accent } else { theme.text }))
            .on_click(move |_, window, cx| {
                cb(action.clone(), window, cx);
            });
    }
    el
}

/// Quiet icon+label inline action button for secondary/primary actions.
pub fn icon_action_button(
    id: impl Into<SharedString>,
    icon: IconName,
    label: impl Into<SharedString>,
    primary: bool,
    theme: &ResolvedTheme,
    action: SettingsAction,
    on_action: &SettingsCallback,
) -> impl IntoElement {
    let cb = on_action.clone();
    let (bg, hover_bg, fg) = if primary {
        (
            theme.accent_subtle_bg,
            rgb_to_hsla(
                theme.theme.colors.accent,
                if theme.theme.is_light { 0.20 } else { 0.24 },
            ),
            theme.accent,
        )
    } else {
        (theme.control_bg, theme.control_hover_bg, theme.text)
    };

    div()
        .id(id.into())
        .px(px(9.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(bg)
        .flex()
        .items_center()
        .gap(px(5.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| {
            cb(action.clone(), window, cx);
        })
        .child(render_icon(icon, ICON_SM, fg))
        .child(label.into())
}

/// Compact square SVG icon button (quiet transparent resting state, `control_hover_bg` on hover).
#[allow(clippy::too_many_arguments)]
pub fn quiet_icon_button(
    id: impl Into<SharedString>,
    icon: IconName,
    icon_size: f32,
    box_size: f32,
    disabled: bool,
    theme: &ResolvedTheme,
    action: SettingsAction,
    on_action: &SettingsCallback,
) -> impl IntoElement {
    let cb = on_action.clone();
    let fg = if disabled {
        rgb_to_hsla(theme.theme.colors.text_muted, 0.35)
    } else {
        theme.text_muted
    };
    let hover_bg = theme.control_hover_bg;

    let mut el = div()
        .id(id.into())
        .w(px(box_size))
        .h(px(box_size))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .child(render_icon(icon, icon_size, fg));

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

/// Sleek continuous `6px` rounded bar slider with a crisp `14×14px` floating circular thumb
/// and transparent 28-stop click target across the entire `22px`-tall hit area.
#[allow(clippy::too_many_arguments)]
pub fn continuous_fill_slider(
    id_prefix: &'static str,
    normalized: f32,
    disabled: bool,
    theme: &ResolvedTheme,
    on_pick: impl Fn(f32) -> SettingsAction + Copy + 'static,
    on_action: &SettingsCallback,
) -> AnyElement {
    const HIT_ZONES: usize = 28;
    let frac = normalized.clamp(0.0, 1.0);
    let track_bg = theme.control_active_bg;
    let fill_bg = if disabled {
        rgb_to_hsla(theme.theme.colors.text_muted, 0.30)
    } else {
        theme.accent
    };
    let thumb_bg = if disabled {
        rgb_to_hsla(theme.theme.colors.border, 0.90)
    } else {
        rgb_to_hsla(RgbColor::WHITE, 0.98)
    };
    let thumb_ring = if disabled {
        theme.subtle_border
    } else if theme.theme.is_light {
        rgb_to_hsla(theme.theme.colors.accent, 0.55)
    } else {
        rgb_to_hsla(RgbColor::BLACK, 0.25)
    };

    // Transparent full-width click hit strips (zero visual seams)
    let mut hit_overlay = div().absolute().inset_0().flex();
    for idx in 0..HIT_ZONES {
        let t = idx as f32 / (HIT_ZONES - 1) as f32;
        let cb = on_action.clone();
        let mut zone = div().id(format!("{id_prefix}-hit-{idx}")).flex_1().h_full();
        if !disabled {
            zone = zone.cursor_pointer().on_click(move |_, window, cx| {
                cb(on_pick(t), window, cx);
            });
        }
        hit_overlay = hit_overlay.child(zone);
    }

    div()
        .relative()
        .flex_1()
        .h(px(22.0))
        .flex()
        .items_center()
        // Smooth 6px rounded pill track + continuous accent fill
        .child(
            div()
                .w_full()
                .h(px(6.0))
                .rounded_full()
                .overflow_hidden()
                .bg(track_bg)
                .child(div().h_full().w(relative(frac)).rounded_full().bg(fill_bg)),
        )
        // Floating 14px circular native thumb
        .child(
            div()
                .absolute()
                .left(relative(frac))
                .ml(px(-7.0))
                .w(px(14.0))
                .h(px(14.0))
                .rounded_full()
                .bg(thumb_bg)
                .border_1()
                .border_color(thumb_ring)
                .shadow(thumb_shadow(theme)),
        )
        // Click hit overlay on top
        .child(hit_overlay)
        .into_any_element()
}

/// Sleek continuous `6px` rounded gradient spectrum slider (for RGB & HSL color channels)
/// with floating circular color-preview thumb and transparent click overlay.
#[allow(clippy::too_many_arguments)]
pub fn continuous_gradient_slider(
    id_prefix: &'static str,
    normalized: f32,
    thumb_color: RgbColor,
    sample_stop: impl Fn(f32) -> RgbColor,
    on_pick: impl Fn(f32) -> SettingsAction + Copy + 'static,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    const VISUAL_STOPS: usize = 32;
    const HIT_ZONES: usize = 28;
    let frac = normalized.clamp(0.0, 1.0);

    // Smooth continuous spectrum bar (32 seamless slices inside 6px rounded pill)
    let mut spectrum = div()
        .w_full()
        .h(px(6.0))
        .rounded_full()
        .overflow_hidden()
        .flex();
    for idx in 0..VISUAL_STOPS {
        let t = idx as f32 / (VISUAL_STOPS - 1) as f32;
        let c = sample_stop(t);
        spectrum = spectrum.child(div().flex_1().h_full().bg(rgb_to_hsla(c, 1.0)));
    }

    // Transparent click hit overlay
    let mut hit_overlay = div().absolute().inset_0().flex();
    for idx in 0..HIT_ZONES {
        let t = idx as f32 / (HIT_ZONES - 1) as f32;
        let cb = on_action.clone();
        hit_overlay = hit_overlay.child(
            div()
                .id(format!("{id_prefix}-ghit-{idx}"))
                .flex_1()
                .h_full()
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    cb(on_pick(t), window, cx);
                }),
        );
    }

    let thumb_ring = if theme.theme.is_light {
        rgb_to_hsla(RgbColor::WHITE, 0.98)
    } else {
        rgb_to_hsla(RgbColor::WHITE, 0.92)
    };

    div()
        .relative()
        .flex_1()
        .h(px(22.0))
        .flex()
        .items_center()
        .child(spectrum)
        .child(
            div()
                .absolute()
                .left(relative(frac))
                .ml(px(-7.0))
                .w(px(14.0))
                .h(px(14.0))
                .rounded_full()
                .bg(rgb_to_hsla(thumb_color, 1.0))
                .border_2()
                .border_color(thumb_ring)
                .shadow(thumb_shadow(theme)),
        )
        .child(hit_overlay)
        .into_any_element()
}

/// Borderless native preference toggle switch row (hover tint, zero heavy box border).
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
        theme.control_active_bg
    };
    let knob_color = rgb_to_hsla(RgbColor::WHITE, 0.98);
    let hover_bg = theme.control_hover_bg;

    div()
        .id(id.into())
        .w_full()
        .px(px(6.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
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
                .rounded_full()
                .bg(track_bg)
                .p(px(2.0))
                .flex()
                .items_center()
                .when(enabled, |d| d.justify_end())
                .when(!enabled, |d| d.justify_start())
                .child(
                    div()
                        .w(px(15.0))
                        .h(px(15.0))
                        .rounded_full()
                        .bg(knob_color)
                        .shadow(thumb_shadow(theme)),
                ),
        )
}

/// Compact segmented control option inside a quiet recessed track.
pub fn segmented_option(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    active: bool,
    theme: &ResolvedTheme,
    action: SettingsAction,
    on_action: &SettingsCallback,
) -> impl IntoElement {
    let cb = on_action.clone();
    let fg: Hsla = if active { theme.text } else { theme.text_muted };
    let icon_fg: Hsla = if active { theme.accent } else { theme.text_muted };
    let hover_bg = theme.control_hover_bg;

    let mut el = div()
        .id(id.into())
        .flex_1()
        .h(px(26.0))
        .px(px(6.0))
        .rounded(px(6.0))
        .bg(if active {
            theme.control_active_bg
        } else {
            rgb_to_hsla(theme.theme.colors.surface, 0.0)
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .text_size(px(11.5))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(if active { theme.control_active_bg } else { hover_bg }))
        .on_click(move |_, window, cx| {
            cb(action.clone(), window, cx);
        });

    if let Some(ic) = icon {
        el = el.child(render_icon(ic, ICON_SM, icon_fg));
    }
    el.child(label.into())
}

/// Fluent `.when(cond, f)` helper for clean GPUI builder chains.
pub trait WhenExt: Sized {
    fn when(self, condition: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if condition { f(self) } else { self }
    }
}

impl<T> WhenExt for T {}
