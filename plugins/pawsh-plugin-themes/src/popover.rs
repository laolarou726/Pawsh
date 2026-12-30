//! Compact Z4 Quick Theme Switcher popover anchored above the bottom status bar.

use crate::ACTIONS;
use crate::i18n::ThemesKey;
use crate::state::{ThemesMessage, ThemesSharedState};
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, ListSizingBehavior, MouseButton, ParentElement,
    ScrollStrategy, Styled, div, px,
};
use pawsh_core::{CoreKey, ThemePalette};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Divider, IconButton, ListRow, Popover, SectionHeader,
    VirtualList, VirtualScrollHandle,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    BASE_UI_REM_PX, ControlSize, HostActionSink, I18nUiExt, ICON_SM, IconName, PopoverEdge,
    ResolvedTheme, Tone, WorkspaceRenderView, render_icon, rgb_to_hsla, swatch_dot_border,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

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
    scroll: Option<(&VirtualScrollHandle, &Cell<bool>)>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let i18n = view.i18n.as_ref();
    let active_theme_id = shared.effective_theme_id_for_tone(view.system_tone);
    let follow_system = shared.follow_system;
    let use_system_accent = shared.use_system_accent;
    let auto_high_contrast = shared.auto_high_contrast;
    let detected_accent = view.system_accent.or(shared.system_accent);
    let themes = shared.registry.list();

    let vp = view.viewport_metrics();
    let card_w = vp.clamp_width_rems(296.0, 220.0, 296.0, 24.0).0 * BASE_UI_REM_PX;
    let status_h = if view.chrome_layout.show_status_bar {
        view.chrome_layout.status_bar_height()
    } else {
        view.chrome_metrics().status_bar_h
    };
    let anchored_top = view.chrome_layout.status_bar_at_top();
    let popover_max_h_design = if vp.has_valid_height() {
        let avail_px =
            (vp.viewport_height_px() - vp.scale.to_px_f32(status_h + 6.0) - 12.0).max(120.0);
        vp.scale.to_design(avail_px)
    } else {
        520.0
    };
    let list_max_h = vp.clamp_height_px(
        248.0,
        vp.scale.to_px_f32(48.0),
        248.0,
        status_h + 216.0,
        18.0,
    );
    let card_w_px = vp.scale.to_px_f32(card_w);
    let right_offset = if vp.has_valid_width() {
        vp.scale
            .to_px_f32(92.0)
            .min((vp.viewport_width_px() - card_w_px - 12.0).max(12.0))
    } else {
        vp.scale.to_px_f32(92.0)
    };

    let active_idx = themes.iter().position(|t| t.id == active_theme_id);
    if let Some((handle, pending)) = scroll
        && pending.replace(false)
        && let Some(idx) = active_idx
    {
        handle.scroll_to_item(idx, ScrollStrategy::Nearest);
    }

    let themes_rc: Rc<[ThemePalette]> = themes.into_iter().cloned().collect::<Vec<_>>().into();
    let theme_count = themes_rc.len();
    let active_id_rc: Rc<str> = Rc::from(active_theme_id);
    let theme_arc = Arc::clone(view.theme);
    let tone_light_label = i18n.msg_shared(ThemesKey::ToneLight);
    let tone_dark_label = i18n.msg_shared(ThemesKey::ToneDark);
    let hc_label = i18n.msg_shared(ThemesKey::BadgeHighContrast);
    let sink_rc = Rc::clone(sink);

    let list =
        VirtualList::uniform_measured_item("theme-popover-list", theme_count, move |idx, _, _| {
            let Some(preset) = themes_rc.get(idx) else {
                return div().into_any_element();
            };
            let theme = theme_arc.as_ref();
            let ct = &theme.components;
            let is_active = preset.id.as_str() == active_id_rc.as_ref();
            let id = preset.id.clone();
            let sink_select = Rc::clone(&sink_rc);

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
                tone_light_label.clone()
            } else {
                tone_dark_label.clone()
            };

            let mut trailing = div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(mini_swatches);
            if preset.high_contrast {
                trailing = trailing.child(
                    Badge::new(hc_label.clone(), ct)
                        .size(ControlSize::Xs)
                        .tone(Tone::Accent)
                        .bordered(true),
                );
            }
            trailing = trailing
                .child(Badge::new(tone_label, ct).size(ControlSize::Xs))
                .child(active_check_slot(is_active, theme));

            ListRow::new(("popover-theme", idx), preset.name.clone(), ct)
                .selected(is_active)
                .compact(true)
                .trailing(trailing)
                .motion(motion)
                .on_click(move |window, cx| {
                    sink_select(
                        ACTIONS.message(ThemesMessage::SelectTheme(id.clone())),
                        window,
                        cx,
                    );
                })
                .into_any_element()
        })
        .row_gap(ui_rem(2.0))
        .sizing_behavior(ListSizingBehavior::Infer)
        .motion(motion)
        .track_scroll_opt(scroll.map(|(h, _)| h))
        .w_full()
        .min_h(ui_rem(0.0))
        .max_h(list_max_h);

    let sink_close = Rc::clone(sink);
    let sink_open = Rc::clone(sink);
    let sink_follow = Rc::clone(sink);
    let sink_accent = Rc::clone(sink);
    let sink_hc = Rc::clone(sink);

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
            ACTIONS.message(ThemesMessage::SetFollowSystem(!follow_system)),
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
            ACTIONS.message(ThemesMessage::SetUseSystemAccent(!use_system_accent)),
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
        sink_open(ACTIONS.message(ThemesMessage::OpenColorsTab), window, cx);
    });

    let auto_hc_badge = Badge::new(
        i18n.msg_shared(if auto_high_contrast {
            ThemesKey::PopoverOn
        } else {
            ThemesKey::PopoverOff
        }),
        ct,
    )
    .size(ControlSize::Xs)
    .tone(if auto_high_contrast {
        Tone::Accent
    } else {
        Tone::Neutral
    });

    let auto_hc_row = ListRow::new(
        "theme-popover-auto-hc",
        i18n.msg_shared(ThemesKey::PopoverAutoHighContrast),
        ct,
    )
    .icon(IconName::Eye)
    .selected(auto_high_contrast && shared.system_high_contrast.active)
    .compact(true)
    .trailing(auto_hc_badge)
    .motion(motion)
    .on_click(move |window, cx| {
        sink_hc(
            ACTIONS.message(ThemesMessage::SetAutoHighContrast(!auto_high_contrast)),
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
        .max_height(popover_max_h_design)
        .padding(10.0)
        .motion(motion)
        .child(header)
        .child(follow_row)
        .child(system_accent_row)
        .child(auto_hc_row)
        .child(Divider::horizontal(ct))
        // Wrap `ListSizingBehavior::Infer` + `max_h(...)` VirtualList so Taffy inside the
        // Popover flex column never inflates phantom blank height below the theme list.
        .child(div().w_full().min_w(ui_rem(0.0)).child(list))
        .child(Divider::horizontal(ct))
        .child(customize_btn);

    let exiting = view
        .active_popover
        .is_none_or(|id| id.as_str() != crate::OVERLAY_THEME_POPOVER);

    let mut container = div().absolute().right(px(right_offset));
    container = if anchored_top {
        container.top(ui_rem(status_h + 6.0))
    } else {
        container.bottom(ui_rem(status_h + 6.0))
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
