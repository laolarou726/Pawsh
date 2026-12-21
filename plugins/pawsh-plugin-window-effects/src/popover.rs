//! Compact Z4 Quick Acrylic & Opacity popover anchored above the bottom status bar.

use crate::acrylic_tab::{backdrop_mode_index, render_opacity_control};
use crate::state::{WindowEffectsConfig, WindowEffectsMessage};
use crate::{PLUGIN_ID, effective_motion};
use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled, div, px,
};
use pawsh_core::{BackdropMode, SurfaceStyle};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Button, ButtonVariant, Divider, IconButton, Popover, SectionHeader, SegmentedControl,
    SegmentedItem,
};
use pawsh_ui::{
    ControlSize, HostActionSink, ICON_SM, IconName, PopoverEdge, STATUSBAR_HEIGHT,
    WorkspaceRenderView,
};
use std::rc::Rc;

/// Renders the animated Z4 Quick Acrylic & Opacity popover anchored above the bottom-right bar.
pub fn render_acrylic_popover(
    config: &WindowEffectsConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = effective_motion(view);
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

    let mode_row = SegmentedControl::new(
        "popover-backdrop-mode",
        vec![
            SegmentedItem::new(i18n.t("window_effects.mode.acrylic").into_owned())
                .on_select(make_mode(BackdropMode::Acrylic)),
            SegmentedItem::new(i18n.t("window_effects.mode.glass").into_owned())
                .on_select(make_mode(BackdropMode::Transparent)),
            SegmentedItem::new(i18n.t("window_effects.badge.opaque").into_owned())
                .on_select(make_mode(BackdropMode::Opaque)),
        ],
        backdrop_mode_index(config.backdrop_mode),
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion);

    let opacity_bar = render_opacity_control(
        "popover-win-opacity",
        i18n.t("window_effects.section.window_opacity").into_owned(),
        config.window_opacity,
        SurfaceStyle::MIN_WINDOW_OPACITY,
        SurfaceStyle::MAX_OPACITY,
        &[0.60, 0.75, 0.85, 1.00],
        Some(theme.palette.default_window_opacity),
        is_opaque,
        true,
        i18n,
        theme,
        motion,
        WindowEffectsMessage::SetWindowOpacity,
        sink,
    );

    let sink_close = Rc::clone(sink);
    let sink_open = Rc::clone(sink);

    let vw = f32::from(view.viewport_size.width);
    let card_w = if vw > 1.0 {
        (vw - 24.0).clamp(220.0, 272.0)
    } else {
        272.0
    };

    let header = SectionHeader::new(i18n.t("window_effects.popover.title").into_owned(), ct)
        .icon(IconName::Layers)
        .trailing_element(
            IconButton::new("acrylic-popover-close", IconName::Close, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(i18n.t("window_effects.tooltip.close").into_owned())
                .motion(motion)
                .on_click(move |window, cx| {
                    sink_close(HostAction::ClosePopover, window, cx);
                }),
        );

    let settings_btn = Button::new(
        "acrylic-popover-open-settings",
        i18n.t("window_effects.popover.open_settings").into_owned(),
        ct,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .icon(IconName::Settings)
    .full_width()
    .motion(motion)
    .on_click(move |window, cx| {
        sink_open(
            HostAction::plugin_message(PLUGIN_ID, WindowEffectsMessage::OpenAcrylicSettings),
            window,
            cx,
        );
    });

    let mut popover = Popover::new("acrylic-popover-card", ct)
        .edge(PopoverEdge::Bottom)
        .width(card_w)
        .padding(10.0)
        .motion(motion)
        .child(header)
        .child(mode_row);

    if is_opaque {
        popover = popover.child(
            div()
                .text_size(px(10.5))
                .text_color(ct.text_muted)
                .child(i18n.t("window_effects.hint.opaque_disabled").into_owned()),
        );
    }

    let popover = popover
        .child(opacity_bar)
        .child(Divider::horizontal(ct))
        .child(settings_btn);

    let exiting = view
        .active_popover
        .is_none_or(|id| id.as_str() != crate::OVERLAY_ACRYLIC_POPOVER);

    let mut container = div()
        .absolute()
        .right(px(12.0))
        .bottom(px(STATUSBAR_HEIGHT + 6.0));
    if !exiting {
        container = container
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    container.child(popover).into_any_element()
}
