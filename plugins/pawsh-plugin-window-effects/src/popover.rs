//! Compact Z4 Quick Acrylic & Opacity popover anchored above the bottom status bar.

use crate::PLUGIN_ID;
use crate::acrylic_tab::render_opacity_control;
use crate::state::{WindowEffectsConfig, WindowEffectsMessage};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{BackdropMode, SurfaceStyle};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_INLINE, ICON_SM, IconName, STATUSBAR_HEIGHT, WorkspaceRenderView,
    overlay_shadow, quiet_icon_button, render_icon, section_divider, segmented_option,
};
use std::rc::Rc;

/// Renders the animated Z4 Quick Acrylic & Opacity popover anchored above the bottom-right bar.
pub fn render_acrylic_popover(
    config: &WindowEffectsConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let i18n = view.i18n.as_ref();
    let is_opaque = config.backdrop_mode == BackdropMode::Opaque;

    let make_mode = |mode: BackdropMode| {
        let sink = Rc::clone(sink);
        move |window: &mut gpui::Window, cx: &mut gpui::App| {
            sink(
                HostAction::plugin_message(PLUGIN_ID, WindowEffectsMessage::SetBackdropMode(mode)),
                window,
                cx,
            );
        }
    };

    let mode_row = div()
        .w_full()
        .p(px(2.0))
        .rounded(px(7.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(segmented_option(
            "popover-mode-acrylic",
            i18n.t("window_effects.mode.acrylic").into_owned(),
            None,
            config.backdrop_mode == BackdropMode::Acrylic,
            theme,
            make_mode(BackdropMode::Acrylic),
        ))
        .child(segmented_option(
            "popover-mode-transparent",
            i18n.t("window_effects.mode.glass").into_owned(),
            None,
            config.backdrop_mode == BackdropMode::Transparent,
            theme,
            make_mode(BackdropMode::Transparent),
        ))
        .child(segmented_option(
            "popover-mode-opaque",
            i18n.t("window_effects.mode.opaque").into_owned(),
            None,
            config.backdrop_mode == BackdropMode::Opaque,
            theme,
            make_mode(BackdropMode::Opaque),
        ));

    let opacity_bar = render_opacity_control(
        "popover-win-opacity",
        i18n.t("window_effects.section.window_opacity").into_owned(),
        config.window_opacity,
        SurfaceStyle::MIN_WINDOW_OPACITY,
        SurfaceStyle::MAX_OPACITY,
        &[0.60, 0.75, 0.85, 1.00],
        None,
        is_opaque,
        theme,
        WindowEffectsMessage::SetWindowOpacity,
        sink,
    );

    let sink_close = Rc::clone(sink);
    let sink_open = Rc::clone(sink);
    let footer_hover = theme.control_hover_bg;

    let vw = f32::from(view.viewport_size.width);
    let card_w = if vw > 1.0 {
        (vw - 24.0).clamp(220.0, 272.0)
    } else {
        272.0
    };

    let card = div()
        .id("quick-acrylic-popover")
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
        .gap(px(10.0))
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
                        .child(render_icon(IconName::Layers, ICON_SM, theme.text_muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(i18n.t("window_effects.popover.title").into_owned()),
                        ),
                )
                .child(quiet_icon_button(
                    "acrylic-popover-close",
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
        .child(mode_row)
        .child(opacity_bar)
        .child(section_divider(theme))
        .child(
            div()
                .id("acrylic-popover-open-settings")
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
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            WindowEffectsMessage::OpenAcrylicSettings,
                        ),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Settings, ICON_INLINE, theme.accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("window_effects.popover.open_settings").into_owned()),
                ),
        );

    let animated =
        view.motion
            .wrap_popover_enter("acrylic-popover-card-anim", view.reduce_motion, card);

    div()
        .absolute()
        .right(px(12.0))
        .bottom(px(STATUSBAR_HEIGHT + 6.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(animated)
        .into_any_element()
}
