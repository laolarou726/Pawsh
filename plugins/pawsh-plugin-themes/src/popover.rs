//! Compact Z4 Quick Theme Switcher popover anchored above the bottom status bar.

use crate::PLUGIN_ID;
use crate::registry::ThemeRegistry;
use crate::state::ThemesMessage;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_INLINE, ICON_SM, IconName, STATUSBAR_HEIGHT, WorkspaceRenderView,
    overlay_shadow, quiet_icon_button, render_icon, rgb_to_hsla, section_divider,
};
use std::rc::Rc;

/// Renders the animated Z4 Quick Theme Switcher popover anchored above the bottom status bar.
pub fn render_theme_popover(
    registry: &ThemeRegistry,
    active_theme_id: &str,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let themes = registry.list();
    let mut list = div()
        .id("theme-popover-list")
        .w_full()
        .max_h(px(264.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(2.0));

    for (idx, preset) in themes.into_iter().enumerate() {
        let is_active = preset.id == active_theme_id;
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
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .child(
                            div()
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
                                .truncate()
                                .child(preset.name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme.text_muted)
                                .child(if preset.is_light { "Light" } else { "Dark" }),
                        )
                        .child(if is_active {
                            render_icon(IconName::Check, ICON_SM, theme.accent).into_any_element()
                        } else {
                            div().w(px(ICON_SM)).h(px(ICON_SM)).into_any_element()
                        }),
                ),
        );
    }

    let sink_close = Rc::clone(sink);
    let sink_open = Rc::clone(sink);
    let footer_hover = theme.control_hover_bg;

    let card = div()
        .id("quick-theme-popover")
        .w(px(248.0))
        .p(px(10.0))
        .rounded(px(10.0))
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
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(render_icon(IconName::Palette, ICON_SM, theme.text_muted))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .child("THEMES"),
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
        .child(list)
        .child(section_divider(theme))
        .child(
            div()
                .id("theme-popover-open-settings")
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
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
                .child("Customize Colors…"),
        );

    let animated = view
        .motion
        .wrap_popover_enter("theme-popover-card-anim", view.reduce_motion, card);

    div()
        .absolute()
        .right(px(96.0))
        .bottom(px(STATUSBAR_HEIGHT + 6.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(animated)
        .into_any_element()
}
