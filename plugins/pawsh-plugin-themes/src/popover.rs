//! Compact Z4 Quick Theme Switcher popover anchored above the bottom status bar.

use crate::PLUGIN_ID;
use crate::state::{ThemesMessage, ThemesSharedState};
use crate::themes_tab::swatch_dot_border;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    ScrollHandle, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_INLINE, ICON_SM, IconName, STATUSBAR_HEIGHT, WorkspaceRenderView,
    overlay_shadow, quiet_icon_button, render_icon, rgb_to_hsla, section_divider,
};
use std::cell::Cell;
use std::rc::Rc;

/// Renders the animated Z4 Quick Theme Switcher popover anchored above the bottom status bar.
pub fn render_theme_popover(
    shared: &ThemesSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    render_theme_popover_with_scroll(shared, None, view, sink)
}

/// Renders the animated Z4 Quick Theme Switcher popover with optional keyboard scroll tracking.
pub fn render_theme_popover_with_scroll(
    shared: &ThemesSharedState,
    scroll: Option<(&ScrollHandle, &Cell<bool>)>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let i18n = view.i18n.as_ref();
    let active_theme_id = shared.effective_theme_id_for_tone(view.system_tone);
    let follow_system = shared.follow_system;
    let use_system_accent = shared.use_system_accent;
    let detected_accent = view.system_accent.or(shared.system_accent);
    let themes = shared.registry.list();

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw > 1.0 {
        (vw - 24.0).clamp(200.0, 256.0)
    } else {
        256.0
    };
    let list_max_h = if vh > 1.0 {
        (vh - STATUSBAR_HEIGHT - 196.0).clamp(96.0, 248.0)
    } else {
        248.0
    };
    let right_offset = if vw > 1.0 {
        96.0_f32.min((vw - card_w - 12.0).max(12.0))
    } else {
        96.0
    };

    let mut list = div()
        .id("theme-popover-list")
        .w_full()
        .min_h(px(0.0))
        .max_h(px(list_max_h))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(2.0));
    if let Some((handle, _)) = scroll {
        list = list.track_scroll(handle);
    }

    let mut active_idx = None;
    for (idx, preset) in themes.into_iter().enumerate() {
        let is_active = preset.id == active_theme_id;
        if is_active {
            active_idx = Some(idx);
        }
        let id = preset.id.clone();
        let sink_select = Rc::clone(sink);
        let hover_bg = theme.control_hover_bg;

        list = list.child(
            div()
                .id(("popover-theme", idx))
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(if is_active {
                    theme.accent_subtle_bg
                } else {
                    rgb_to_hsla(theme.palette.colors.surface, 0.0)
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .cursor_pointer()
                .hover(move |s| if is_active { s } else { s.bg(hover_bg) })
                .on_click(move |_, window, cx| {
                    sink_select(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            ThemesMessage::SelectTheme(id.clone()),
                        ),
                        window,
                        cx,
                    );
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb_to_hsla(preset.colors.term_bg, 1.0))
                                        .border_1()
                                        .border_color(theme.subtle_border),
                                )
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb_to_hsla(preset.colors.accent, 1.0)),
                                )
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb_to_hsla(preset.colors.success, 1.0)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(12.0))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if is_active {
                                    theme.text
                                } else {
                                    theme.text_muted
                                })
                                .whitespace_nowrap()
                                .truncate()
                                .child(preset.name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(10.0))
                                .text_color(theme.text_muted)
                                .child(if preset.is_light {
                                    i18n.t("themes.tone.light").into_owned()
                                } else {
                                    i18n.t("themes.tone.dark").into_owned()
                                }),
                        )
                        .child(if is_active {
                            render_icon(IconName::Check, ICON_SM, theme.accent).into_any_element()
                        } else {
                            div()
                                .w(px(ICON_SM))
                                .h(px(ICON_SM))
                                .flex_shrink_0()
                                .into_any_element()
                        }),
                ),
        );
    }

    if let Some((handle, pending)) = scroll
        && pending.replace(false)
        && let Some(idx) = active_idx
    {
        handle.scroll_to_item(idx);
    }

    let sink_close = Rc::clone(sink);
    let sink_open = Rc::clone(sink);
    let sink_follow = Rc::clone(sink);
    let sink_accent = Rc::clone(sink);
    let footer_hover = theme.control_hover_bg;
    let follow_hover = theme.control_hover_bg;
    let accent_hover = theme.control_hover_bg;

    let follow_row = div()
        .id("theme-popover-follow-system")
        .w_full()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .overflow_hidden()
        .bg(if follow_system {
            theme.accent_subtle_bg
        } else {
            theme.control_bg
        })
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .cursor_pointer()
        .hover(move |s| if follow_system { s } else { s.bg(follow_hover) })
        .on_click(move |_, window, cx| {
            sink_follow(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    ThemesMessage::SetFollowSystem(!follow_system),
                ),
                window,
                cx,
            );
        })
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(
                    IconName::Sparkles,
                    ICON_SM,
                    if follow_system {
                        theme.accent
                    } else {
                        theme.text_muted
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if follow_system {
                            theme.text
                        } else {
                            theme.text_muted
                        })
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("themes.popover.follow_system").into_owned()),
                ),
        )
        .child(if follow_system {
            render_icon(IconName::Check, ICON_SM, theme.accent).into_any_element()
        } else {
            div()
                .w(px(ICON_SM))
                .h(px(ICON_SM))
                .flex_shrink_0()
                .into_any_element()
        });

    let accent_leading = if let Some(rgb) = detected_accent {
        div()
            .w(px(10.0))
            .h(px(10.0))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb_to_hsla(rgb, 1.0))
            .border_1()
            .border_color(swatch_dot_border(rgb, theme))
            .into_any_element()
    } else {
        render_icon(
            IconName::Palette,
            ICON_SM,
            if use_system_accent {
                theme.accent
            } else {
                theme.text_muted
            },
        )
        .into_any_element()
    };

    let mut accent_right = div().flex_shrink_0().flex().items_center().gap(px(5.0));
    if let Some(rgb) = detected_accent {
        accent_right = accent_right.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .child(rgb.to_hex()),
        );
    }
    accent_right = accent_right.child(if use_system_accent {
        render_icon(IconName::Check, ICON_SM, theme.accent).into_any_element()
    } else {
        div()
            .w(px(ICON_SM))
            .h(px(ICON_SM))
            .flex_shrink_0()
            .into_any_element()
    });

    let system_accent_row = div()
        .id("theme-popover-system-accent")
        .w_full()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .overflow_hidden()
        .bg(if use_system_accent {
            theme.accent_subtle_bg
        } else {
            theme.control_bg
        })
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .cursor_pointer()
        .hover(move |s| {
            if use_system_accent {
                s
            } else {
                s.bg(accent_hover)
            }
        })
        .on_click(move |_, window, cx| {
            sink_accent(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    ThemesMessage::SetUseSystemAccent(!use_system_accent),
                ),
                window,
                cx,
            );
        })
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(accent_leading)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if use_system_accent {
                            theme.text
                        } else {
                            theme.text_muted
                        })
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("themes.popover.system_accent").into_owned()),
                ),
        )
        .child(accent_right);

    let card = div()
        .id("quick-theme-popover")
        .w(px(card_w))
        .p(px(10.0))
        .rounded(px(10.0))
        .overflow_hidden()
        .bg(theme.popover_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .shadow(overlay_shadow(theme))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(render_icon(IconName::Palette, ICON_SM, theme.text_muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(i18n.t("themes.popover.title").into_owned()),
                        ),
                )
                .child(quiet_icon_button(
                    "theme-popover-close",
                    IconName::Close,
                    ICON_SM,
                    22.0,
                    false,
                    theme,
                    move |window, cx| {
                        sink_close(HostAction::ClosePopover, window, cx);
                    },
                )),
        )
        .child(follow_row)
        .child(system_accent_row)
        .child(list)
        .child(section_divider(theme))
        .child(
            div()
                .id("theme-popover-open-settings")
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .cursor_pointer()
                .hover(move |s| s.bg(footer_hover))
                .on_click(move |_, window, cx| {
                    sink_open(
                        HostAction::plugin_message(PLUGIN_ID, ThemesMessage::OpenColorsTab),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Sliders, ICON_INLINE, theme.accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("themes.popover.customize_colors").into_owned()),
                ),
        );

    let animated =
        view.motion
            .wrap_popover_enter("theme-popover-card-anim", view.reduce_motion, card);

    div()
        .absolute()
        .right(px(right_offset))
        .bottom(px(STATUSBAR_HEIGHT + 6.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(animated)
        .into_any_element()
}
