//! Compact Z4 Quick Acrylic & Opacity popover anchored above the bottom status bar.

use crate::acrylic_tab::{backdrop_mode_index, render_opacity_control};
use crate::i18n::WindowEffectsKey;
use crate::state::{WindowEffectsConfig, WindowEffectsMessage};
use crate::{PLUGIN_ID, effective_motion};
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled, div, px,
};
use pawsh_core::{BackdropMode, CoreKey, SurfaceStyle};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Button, ButtonVariant, Divider, IconButton, Popover, SectionHeader, SegmentedControl,
    SegmentedItem,
};
use pawsh_ui::{
    ControlSize, HostActionSink, I18nUiExt, ICON_SM, IconName, PopoverEdge, STATUSBAR_HEIGHT,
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
        move |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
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
            SegmentedItem::new(i18n.msg_shared(WindowEffectsKey::ModeAcrylic))
                .on_select(make_mode(BackdropMode::Acrylic)),
            SegmentedItem::new(i18n.msg_shared(WindowEffectsKey::ModeGlass))
                .on_select(make_mode(BackdropMode::Transparent)),
            SegmentedItem::new(i18n.msg_shared(WindowEffectsKey::BadgeOpaque))
                .on_select(make_mode(BackdropMode::Opaque)),
        ],
        backdrop_mode_index(config.backdrop_mode),
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion);

    let opacity_bar = render_opacity_control(
        "popover-win-opacity",
        i18n.msg_shared(WindowEffectsKey::SectionWindowOpacity),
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

    let scale = view.ui_scale();
    let vw = f32::from(view.viewport_size.width);
    let card_w = if vw > 1.0 {
        ((vw - 24.0) / scale).clamp(220.0, 280.0)
    } else {
        280.0
    };

    let header = SectionHeader::new(i18n.msg_shared(WindowEffectsKey::PopoverTitle), ct)
        .icon(IconName::Blend)
        .trailing_element(
            IconButton::new("acrylic-popover-close", IconName::Close, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(i18n.msg_shared(CoreKey::CommonClose))
                .motion(motion)
                .on_click(move |window, cx| {
                    sink_close(HostAction::ClosePopover, window, cx);
                }),
        );

    let settings_btn = Button::new(
        "acrylic-popover-open-settings",
        i18n.msg_shared(WindowEffectsKey::PopoverOpenSettings),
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

    let status_h = if view.chrome_layout.show_status_bar {
        view.chrome_layout.status_bar_height()
    } else {
        STATUSBAR_HEIGHT
    };
    let anchored_top = view.chrome_layout.status_bar_at_top();

    let popover = Popover::new("acrylic-popover-card", ct)
        .edge(if anchored_top {
            PopoverEdge::Top
        } else {
            PopoverEdge::Bottom
        })
        .width(card_w)
        .padding(10.0)
        .motion(motion)
        .child(header)
        .child(mode_row)
        .child(opacity_bar)
        .child(Divider::horizontal(ct))
        .child(settings_btn);

    let exiting = view
        .active_popover
        .is_none_or(|id| id.as_str() != crate::OVERLAY_ACRYLIC_POPOVER);

    let mut container = div().absolute().right(px(12.0));
    container = if anchored_top {
        container.top(px(status_h + 6.0))
    } else {
        container.bottom(px(status_h + 6.0))
    };
    if !exiting {
        container = container
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    container
        .child(popover.interactive(!exiting))
        .into_any_element()
}
