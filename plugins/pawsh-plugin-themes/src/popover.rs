//! Compact Z4 Quick Theme Switcher popover anchored above the bottom status bar.

use crate::i18n::ThemesKey;
use crate::state::{ThemesMessage, ThemesSharedState};
use crate::themes_tab::swatch_dot_border;
use crate::{PLUGIN_ID, effective_motion};
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement, ScrollHandle,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Divider, IconButton, ListRow, Popover, SectionHeader,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ControlSize, HostActionSink, I18nUiExt, ICON_SM, IconName, PopoverEdge, ResolvedTheme,
    STATUSBAR_HEIGHT, Tone, WorkspaceRenderView, render_icon, rgb_to_hsla,
};
use std::cell::Cell;
use std::rc::Rc;

fn active_check_slot(is_active: bool, theme: &ResolvedTheme) -> AnyElement {
    if is_active {
        render_icon(IconName::Check, ICON_SM, theme.accent).into_any_element()
    } else {
        div()
            .w(ui_rem(ICON_SM))
            .h(ui_rem(ICON_SM))
            .flex_shrink_0()
            .into_any_element()
    }
}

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
    let ct = &theme.components;
    let motion = effective_motion(view);
    let i18n = view.i18n.as_ref();
    let active_theme_id = shared.effective_theme_id_for_tone(view.system_tone);
    let follow_system = shared.follow_system;
    let use_system_accent = shared.use_system_accent;
    let detected_accent = view.system_accent.or(shared.system_accent);
    let themes = shared.registry.list();

    let scale = view.ui_scale();
    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw > 1.0 {
        ((vw - 24.0) / scale).clamp(220.0, 296.0)
    } else {
        296.0
    };
    let status_h = if view.chrome_layout.show_status_bar {
        view.chrome_layout.status_bar_height()
    } else {
        STATUSBAR_HEIGHT
    };
    let anchored_top = view.chrome_layout.status_bar_at_top();
    let list_max_h = if vh > 1.0 {
        (vh - (status_h + 208.0) * scale).clamp(96.0 * scale, 248.0 * scale)
    } else {
        248.0 * scale
    };
    let right_offset = if vw > 1.0 {
        let card_w_px = card_w * scale;
        (92.0 * scale).min((vw - card_w_px - 12.0).max(12.0))
    } else {
        92.0 * scale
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

    let mut active_idx = None;
    for (idx, preset) in themes.into_iter().enumerate() {
        let is_active = preset.id == active_theme_id;
        if is_active {
            active_idx = Some(idx);
        }
        let id = preset.id.clone();
        let sink_select = Rc::clone(sink);

        let mini_swatches = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.5))
            .child(
                div()
                    .w(px(7.5))
                    .h(px(7.5))
                    .rounded_full()
                    .bg(rgb_to_hsla(preset.colors.term_bg, 1.0))
                    .border_1()
                    .border_color(swatch_dot_border(preset.colors.term_bg, theme)),
            )
            .child(
                div()
                    .w(px(7.5))
                    .h(px(7.5))
                    .rounded_full()
                    .bg(rgb_to_hsla(preset.colors.accent, 1.0))
                    .border_1()
                    .border_color(swatch_dot_border(preset.colors.accent, theme)),
            )
            .child(
                div()
                    .w(px(7.5))
                    .h(px(7.5))
                    .rounded_full()
                    .bg(rgb_to_hsla(preset.colors.success, 1.0))
                    .border_1()
                    .border_color(swatch_dot_border(preset.colors.success, theme)),
            );

        let tone_label = if preset.is_light {
            i18n.msg_shared(ThemesKey::ToneLight)
        } else {
            i18n.msg_shared(ThemesKey::ToneDark)
        };

        let trailing = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(mini_swatches)
            .child(Badge::new(tone_label, ct).size(ControlSize::Xs))
            .child(active_check_slot(is_active, theme));

        list = list.child(
            ListRow::new(("popover-theme", idx), preset.name.clone(), ct)
                .selected(is_active)
                .compact(true)
                .trailing(trailing)
                .motion(motion)
                .on_click(move |window, cx| {
                    sink_select(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            ThemesMessage::SelectTheme(id.clone()),
                        ),
                        window,
                        cx,
                    );
                }),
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

    let header = SectionHeader::new(i18n.msg_shared(ThemesKey::PopoverTitle), ct)
        .icon(IconName::Palette)
        .trailing_element(
            IconButton::new("theme-popover-close", IconName::Close, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(i18n.msg_shared(CoreKey::CommonClose))
                .motion(motion)
                .on_click(move |window, cx| {
                    sink_close(HostAction::ClosePopover, window, cx);
                }),
        );

    let follow_badge = Badge::new(
        i18n.msg_shared(if follow_system {
            ThemesKey::PopoverOn
        } else {
            ThemesKey::PopoverOff
        }),
        ct,
    )
    .size(ControlSize::Xs)
    .tone(if follow_system {
        Tone::Accent
    } else {
        Tone::Neutral
    });

    let follow_row = ListRow::new(
        "theme-popover-follow-system",
        i18n.msg_shared(ThemesKey::PopoverFollowSystem),
        ct,
    )
    .icon(IconName::SunMoon)
    .selected(follow_system)
    .compact(true)
    .trailing(follow_badge)
    .motion(motion)
    .on_click(move |window, cx| {
        sink_follow(
            HostAction::plugin_message(PLUGIN_ID, ThemesMessage::SetFollowSystem(!follow_system)),
            window,
            cx,
        );
    });

    let mut accent_right = div().flex_shrink_0().flex().items_center().gap(px(5.0));
    if let Some(rgb) = detected_accent {
        accent_right = accent_right.child(
            div()
                .w(px(10.0))
                .h(px(10.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(rgb_to_hsla(rgb, 1.0))
                .border_1()
                .border_color(swatch_dot_border(rgb, theme)),
        );
        if card_w >= 250.0 {
            accent_right = accent_right.child(
                Badge::new(rgb.to_hex(), ct)
                    .size(ControlSize::Xs)
                    .monospace(true),
            );
        }
    }
    accent_right = accent_right.child(
        Badge::new(
            i18n.msg_shared(if use_system_accent {
                ThemesKey::PopoverOn
            } else {
                ThemesKey::PopoverOff
            }),
            ct,
        )
        .size(ControlSize::Xs)
        .tone(if use_system_accent {
            Tone::Accent
        } else {
            Tone::Neutral
        }),
    );

    let system_accent_row = ListRow::new(
        "theme-popover-system-accent",
        i18n.msg_shared(ThemesKey::PopoverSystemAccent),
        ct,
    )
    .icon(IconName::Palette)
    .selected(use_system_accent)
    .compact(true)
    .trailing(accent_right)
    .motion(motion)
    .on_click(move |window, cx| {
        sink_accent(
            HostAction::plugin_message(
                PLUGIN_ID,
                ThemesMessage::SetUseSystemAccent(!use_system_accent),
            ),
            window,
            cx,
        );
    });

    let customize_btn = Button::new(
        "theme-popover-open-settings",
        i18n.msg_shared(ThemesKey::PopoverCustomizeColors),
        ct,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .icon(IconName::Pipette)
    .full_width()
    .motion(motion)
    .on_click(move |window, cx| {
        sink_open(
            HostAction::plugin_message(PLUGIN_ID, ThemesMessage::OpenColorsTab),
            window,
            cx,
        );
    });

    let popover = Popover::new("theme-popover-card", ct)
        .edge(if anchored_top {
            PopoverEdge::Top
        } else {
            PopoverEdge::Bottom
        })
        .width(card_w)
        .padding(10.0)
        .motion(motion)
        .child(header)
        .child(follow_row)
        .child(system_accent_row)
        .child(Divider::horizontal(ct))
        .child(list.smooth_scroll_opt(scroll.map(|(h, _)| h)))
        .child(Divider::horizontal(ct))
        .child(customize_btn);

    let exiting = view
        .active_popover
        .is_none_or(|id| id.as_str() != crate::OVERLAY_THEME_POPOVER);

    let mut container = div().absolute().right(px(right_offset));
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
