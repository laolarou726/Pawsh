//! Centered frosted Z5 Shortcuts Quick Reference HUD overlay renderer for `pawsh.shortcuts_hud`.
//!
//! Supports two seamless modes:
//! - **Hold Preview** (`HudMode::HoldPreview`): calm, scannable, balanced 2-column cheatsheet
//!   with held-trigger keycap pills, `"Release to dismiss"` indicator, and a `"Pin"` button.
//! - **Pinned** (`HudMode::Pinned`): live `SearchInput` filter and clickable command rows that
//!   dismiss the overlay and execute the selected action immediately.

use crate::catalog::{ShortcutCategory, ShortcutEntry, build_shortcuts_catalog_with_overrides};
use crate::state::{HudMessage, HudMode, ShortcutsHudShared};
use crate::{CMD_TOGGLE_HUD, ICON_SHORTCUTS_HUD, OVERLAY_HUD, PLUGIN_ID};
use gpui::{
    AnimationExt, AnyElement, Div, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, StatefulInteractiveElement, Styled, div, point, px,
};
use pawsh_plugin_api::{CommandId, CommandSpec, HostAction, KeybindingsSnapshotProvider};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, ComponentTheme, ControlSize, EmptyState, IconButton, SearchInput,
    Tone, TooltipView,
};
use pawsh_ui::motion::{
    MotionPolicy, PrepaintMotionElement, SmoothScrollExt, lerp_hsla, with_hover_motion,
};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, WhenExt,
    WorkspaceRenderView, render_icon, render_icon_path,
};
use std::rc::Rc;
use std::sync::Arc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: HudMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

/// Renders the centered frosted Shortcuts Quick Reference HUD overlay.
pub fn render_shortcuts_hud_overlay(
    state: &ShortcutsHudShared,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let i18n = view.i18n.as_ref();

    let display_mode = state.display_mode();
    let is_pinned = display_mode == HudMode::Pinned;
    let query = if is_pinned { state.filter.text() } else { "" };

    let (live_overrides, active_conflicts) = view
        .services
        .get::<Arc<dyn KeybindingsSnapshotProvider>>()
        .map_or_else(
            || (None, Vec::new()),
            |provider| {
                (
                    Some(provider.current_overrides()),
                    provider.active_conflicts(),
                )
            },
        );
    let conflict_count = active_conflicts.len();

    let groups = build_shortcuts_catalog_with_overrides(
        view.commands,
        view.terminal_settings,
        live_overrides.as_ref(),
        &active_conflicts,
        i18n,
        state.config.show_unbound_commands,
        query,
    );
    let total_entries: usize = groups.iter().map(|(_, entries)| entries.len()).sum();

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw > 1.0 {
        (vw - 48.0).clamp(340.0, 860.0)
    } else {
        820.0
    };
    let card_max_h = if vh > 1.0 {
        (vh - 64.0).clamp(240.0, 660.0)
    } else {
        600.0
    };
    let two_columns = card_w >= 620.0 && groups.len() > 1;
    let header_and_footer_h = if is_pinned { 152.0 } else { 98.0 };
    let body_max_h = (card_max_h - header_and_footer_h).max(120.0);

    // Header row
    let mut header_left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .min_w(px(0.0))
        .child(
            div()
                .w(px(30.0))
                .h(px(30.0))
                .rounded(px(7.0))
                .bg(ct.accent_subtle)
                .border_1()
                .border_color(ct.accent.alpha(0.28))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(render_icon_path(
                    ICON_SHORTCUTS_HUD,
                    ICON_TOOLBAR,
                    ct.accent,
                )),
        )
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .whitespace_nowrap()
                .child(view.t("shortcuts_hud.hud.title").into_owned()),
        );

    if is_pinned {
        header_left = header_left
            .child(
                Badge::new(view.t("shortcuts_hud.hud.pinned_badge").into_owned(), ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
            )
            .child(
                Badge::new(
                    view.t_args(
                        "shortcuts_hud.hud.count_badge",
                        &[("n", &total_entries.to_string())],
                    ),
                    ct,
                )
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
            );
    } else {
        let mut trigger_pills = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(3.0))
            .flex_shrink_0();
        for token in state.config.trigger_key.keycap_tokens() {
            trigger_pills = trigger_pills.child(render_keycap(token, ct, true));
        }
        header_left = header_left.child(trigger_pills).child(
            div()
                .text_size(px(11.5))
                .text_color(ct.text_muted)
                .whitespace_nowrap()
                .child(view.t("shortcuts_hud.hud.release_to_dismiss").into_owned()),
        );
    }

    if conflict_count > 0 {
        header_left = header_left.child(
            Badge::new(
                view.t_args(
                    "shortcuts_hud.hud.conflict_badge",
                    &[("n", &conflict_count.to_string())],
                ),
                ct,
            )
            .tone(Tone::Warning)
            .icon(IconName::ShieldAlert)
            .size(ControlSize::Xs),
        );
    }

    let mut header_right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0();

    if is_pinned {
        header_right = header_right
            .child(
                Button::new(
                    "shortcuts-hud-edit-keybindings-btn",
                    view.t("shortcuts_hud.hud.edit_keybindings_btn")
                        .into_owned(),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Xs)
                .icon(IconName::Edit)
                .tooltip(
                    view.t("shortcuts_hud.hud.edit_keybindings_tooltip")
                        .into_owned(),
                )
                .motion(motion)
                .on_click(dispatch_msg(sink, HudMessage::OpenKeybindingsEditor)),
            )
            .child(
                IconButton::new("shortcuts-hud-settings-btn", IconName::Sliders, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(26.0)
                    .icon_size(ICON_SM)
                    .radius(6.0)
                    .tooltip(view.t("shortcuts_hud.hud.settings_tooltip").into_owned())
                    .motion(motion)
                    .on_click(dispatch_msg(sink, HudMessage::OpenSettings)),
            );
    } else {
        header_right = header_right.child(
            Button::new(
                "shortcuts-hud-pin-btn",
                view.t("shortcuts_hud.hud.pin_btn").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::Star)
            .tooltip(view.t("shortcuts_hud.hud.pin_tooltip").into_owned())
            .motion(motion)
            .on_click(dispatch_msg(sink, HudMessage::PinHud)),
        );
    }

    header_right = header_right.child(
        IconButton::new("shortcuts-hud-close-btn", IconName::Close, ct)
            .variant(ButtonVariant::Ghost)
            .box_size(26.0)
            .icon_size(ICON_SM)
            .radius(6.0)
            .tooltip(view.t("shortcuts_hud.hud.close_tooltip").into_owned())
            .motion(motion)
            .on_click(dispatch_msg(sink, HudMessage::CloseHud)),
    );

    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(px(16.0))
        .py(px(12.0))
        .border_b_1()
        .border_color(ct.border_divider)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(header_left)
        .child(header_right);

    // Optional live search filter row (Pinned mode only)
    let search_row = is_pinned.then(|| {
        let focus_sink = Rc::clone(sink);
        let select_sink = Rc::clone(sink);
        let clear_sink = Rc::clone(sink);

        let mut search = SearchInput::new(
            "shortcuts-hud-search",
            state.filter.text().to_string(),
            IconName::Search,
            ct,
        )
        .state(&state.filter)
        .placeholder(view.t("shortcuts_hud.hud.search_placeholder").into_owned())
        .focused(state.filter_focused)
        .size(ControlSize::Md)
        .clear_icon(IconName::Close)
        .clear_tooltip(view.t("shortcuts_hud.hud.clear_filter").into_owned())
        .motion(motion)
        .on_focus(move |window, cx| {
            focus_sink(
                HostAction::plugin_message(PLUGIN_ID, HudMessage::FocusFilter),
                window,
                cx,
            );
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            select_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    HudMessage::SetFilterSelection { anchor, cursor },
                ),
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            clear_sink(
                HostAction::plugin_message(PLUGIN_ID, HudMessage::ClearFilter),
                window,
                cx,
            );
        });

        if !query.trim().is_empty() {
            search = search.result_count(total_entries.to_string());
        }

        div()
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(ct.border_divider)
            .child(search)
    });

    // Scrollable category cards body
    let body_content = if groups.is_empty() {
        let mut empty = EmptyState::new(view.t("shortcuts_hud.hud.empty.title").into_owned(), ct)
            .description(view.t("shortcuts_hud.hud.empty.desc").into_owned())
            .icon(IconName::Search)
            .motion(motion);
        if !query.trim().is_empty() {
            empty = empty.action(
                view.t("shortcuts_hud.hud.clear_filter").into_owned(),
                dispatch_msg(sink, HudMessage::ClearFilter),
            );
        }
        div().w_full().py(px(28.0)).child(empty)
    } else if two_columns {
        let (left_groups, right_groups) = balance_two_columns(groups);
        let mut left_col = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(10.0));
        let mut row_seq = 0usize;
        for (cat, entries) in left_groups {
            left_col = left_col.child(render_category_card(
                cat,
                &entries,
                is_pinned,
                &mut row_seq,
                view,
                ct,
                motion,
                sink,
            ));
        }
        let mut right_col = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(10.0));
        for (cat, entries) in right_groups {
            right_col = right_col.child(render_category_card(
                cat,
                &entries,
                is_pinned,
                &mut row_seq,
                view,
                ct,
                motion,
                sink,
            ));
        }
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(12.0))
            .child(left_col)
            .child(right_col)
    } else {
        let mut col = div().w_full().flex().flex_col().gap(px(10.0));
        let mut row_seq = 0usize;
        for (cat, entries) in groups {
            col = col.child(render_category_card(
                cat,
                &entries,
                is_pinned,
                &mut row_seq,
                view,
                ct,
                motion,
                sink,
            ));
        }
        col
    };

    let body = div()
        .id("shortcuts-hud-body")
        .w_full()
        .min_h(px(0.0))
        .max_h(px(body_max_h))
        .overflow_y_scroll()
        .px(px(16.0))
        .py(px(12.0))
        .child(body_content)
        .smooth_scroll();

    // Footer bar
    let footer_hint = if is_pinned {
        view.t_args(
            "shortcuts_hud.hud.footer.pinned",
            &[("trigger", state.config.trigger_key.inline_label())],
        )
    } else {
        view.t("shortcuts_hud.hud.footer.hold").into_owned()
    };

    let toggle_hint = view
        .commands
        .get(&CommandId::from(CMD_TOGGLE_HUD))
        .and_then(CommandSpec::shortcut_hint)
        .map(str::to_string);

    let mut footer = div()
        .h(px(32.0))
        .w_full()
        .flex_shrink_0()
        .px(px(16.0))
        .bg(ct.control_bg)
        .border_t_1()
        .border_color(ct.border_divider)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .text_size(px(11.0))
        .text_color(ct.text_muted)
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .whitespace_nowrap()
                .truncate()
                .child(footer_hint),
        );

    if let Some(hint) = toggle_hint {
        footer = footer.child(
            Badge::new(hint, ct)
                .tone(Tone::Neutral)
                .bordered(true)
                .monospace(true)
                .size(ControlSize::Xs),
        );
    }

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != OVERLAY_HUD);

    let mut card = div()
        .id("shortcuts-hud-card")
        .w(px(card_w))
        .max_h(px(card_max_h))
        .rounded(px(ct.radius_lg))
        .overflow_hidden()
        .when(!ct.acrylic_blur, |d| d.bg(ct.modal_bg))
        .border_1()
        .border_color(ct.border_overlay)
        .shadow(ct.modal_shadow(&motion))
        .relative()
        .flex()
        .flex_col();

    if !exiting {
        card = card
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| {
                cx.stop_propagation();
            });
    }

    let card = card
        .child(
            AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingModal, ct.modal_bg, ct)
                .radius(ct.radius_lg),
        )
        .when(!ct.acrylic_blur, |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.0))
                    .bg(ct.specular_rim),
            )
        })
        .child(header)
        .when_some(search_row, ParentElement::child)
        .child(body)
        .child(footer);

    // Zero-reflow modal entrance animation honoring `MotionPolicy` (0 frames on Off / reduce motion).
    let (scrim_layer, card_el): (AnyElement, AnyElement) =
        if motion.should_animate_overlay() && !motion.modal_duration.is_zero() {
            let scrim_anim = motion.build_animation(motion.modal_duration, motion.panel_easing);
            let scrim = div()
                .absolute()
                .inset_0()
                .bg(ct.scrim)
                .with_animation("shortcuts-hud-scrim-enter", scrim_anim, |el, t| {
                    el.opacity(t.clamp(0.0, 1.0))
                })
                .into_any_element();

            let travel_y = if motion.page_slide_motion { -8.0 } else { 0.0 };
            let card_anim = motion.build_animation(motion.modal_duration, motion.modal_easing);
            let animated_card = PrepaintMotionElement::new(card, point(px(0.0), px(0.0)), false)
                .with_animation("shortcuts-hud-card-enter", card_anim, move |el, t| {
                    let inv = 1.0 - t;
                    el.with_offset(point(px(0.0), px(travel_y * inv)))
                        .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
                })
                .into_any_element();
            (scrim, animated_card)
        } else {
            (
                div().absolute().inset_0().bg(ct.scrim).into_any_element(),
                card.into_any_element(),
            )
        };

    let mut backdrop = div()
        .id("shortcuts-hud-scrim")
        .absolute()
        .inset_0()
        .p(px(24.0))
        .flex()
        .items_center()
        .justify_center();

    if !exiting {
        let close_left = Rc::clone(sink);
        let close_right = Rc::clone(sink);
        backdrop = backdrop
            .occlude()
            .on_scroll(|_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                close_left(
                    HostAction::plugin_message(PLUGIN_ID, HudMessage::CloseHud),
                    window,
                    cx,
                );
            })
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                close_right(
                    HostAction::plugin_message(PLUGIN_ID, HudMessage::CloseHud),
                    window,
                    cx,
                );
            });
    }

    backdrop
        .child(scrim_layer)
        .child(card_el)
        .into_any_element()
}

type ShortcutGroup = (ShortcutCategory, Vec<ShortcutEntry>);

/// Distributes category cards greedily into two height-balanced columns.
fn balance_two_columns(groups: Vec<ShortcutGroup>) -> (Vec<ShortcutGroup>, Vec<ShortcutGroup>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut left_weight = 0usize;
    let mut right_weight = 0usize;

    for (cat, entries) in groups {
        let weight = entries.len() + 2;
        if left_weight <= right_weight {
            left_weight += weight;
            left.push((cat, entries));
        } else {
            right_weight += weight;
            right.push((cat, entries));
        }
    }

    (left, right)
}

#[allow(clippy::too_many_arguments)]
fn render_category_card(
    category: ShortcutCategory,
    entries: &[ShortcutEntry],
    is_pinned: bool,
    row_seq: &mut usize,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> Div {
    let header = div()
        .w_full()
        .pb(px(6.0))
        .mb(px(4.0))
        .border_b_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(category.icon(), 13.0, ct.accent))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .child(view.t(category.i18n_key()).into_owned()),
                ),
        )
        .child(
            div()
                .text_size(px(10.5))
                .text_color(ct.text_muted)
                .child(entries.len().to_string()),
        );

    let mut card = div()
        .w_full()
        .flex_shrink_0()
        .rounded(px(ct.radius_md))
        .bg(ct.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .px(px(10.0))
        .py(px(9.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(header);

    for entry in entries {
        let idx = *row_seq;
        *row_seq += 1;
        card = card.child(render_shortcut_row(
            idx, entry, is_pinned, view, ct, motion, sink,
        ));
    }

    card
}

fn render_shortcut_row(
    idx: usize,
    entry: &ShortcutEntry,
    is_pinned: bool,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let mut keys_group = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.0))
        .flex_shrink_0();

    if entry.has_conflict {
        keys_group = keys_group.child(
            Badge::new(
                view.t("shortcuts_hud.hud.conflict_row_badge").into_owned(),
                ct,
            )
            .tone(Tone::Warning)
            .size(ControlSize::Xs),
        );
    } else if entry.is_customized {
        keys_group = keys_group.child(
            Badge::new(
                view.t("shortcuts_hud.hud.custom_row_badge").into_owned(),
                ct,
            )
            .tone(Tone::Accent)
            .size(ControlSize::Xs),
        );
    }

    if entry.keycaps.is_empty() {
        keys_group = keys_group.child(
            div()
                .px(px(5.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .text_size(px(10.0))
                .text_color(ct.text_muted)
                .child(view.t("shortcuts_hud.hud.unbound_dash").into_owned()),
        );
    } else {
        for key in &entry.keycaps {
            keys_group = keys_group.child(render_keycap(key, ct, false));
        }
    }

    let clickable_cmd = if is_pinned {
        entry.command_id.clone()
    } else {
        None
    };

    let mut row = div()
        .id(("shortcuts-hud-row", idx))
        .w_full()
        .px(px(6.0))
        .py(px(4.5))
        .rounded(px(ct.radius_xs))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(12.0))
                .text_color(ct.text)
                .whitespace_nowrap()
                .truncate()
                .child(entry.title.clone()),
        )
        .child(keys_group);

    if !entry.description.is_empty() && is_pinned {
        row = row.tooltip(TooltipView::for_text(entry.description.clone(), ct, motion));
    }

    if let Some(cmd_id) = clickable_cmd {
        let hover_bg = ct.control_hover;
        let active_bg = ct.control_active;
        let invoke_sink = Rc::clone(sink);
        return with_hover_motion(
            ("shortcuts-hud-row-hover", idx),
            true,
            &motion,
            move |hover_t| {
                row.bg(lerp_hsla(gpui::transparent_black(), hover_bg, hover_t))
                    .cursor_pointer()
                    .active(move |s| s.bg(active_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        invoke_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                HudMessage::InvokeCommand(cmd_id.clone()),
                            ),
                            window,
                            cx,
                        );
                    })
            },
        )
        .into_any_element();
    }

    row.into_any_element()
}

/// Renders a crisp tactile keyboard keycap pill.
fn render_keycap(label: &str, ct: &ComponentTheme, accented: bool) -> Div {
    let (bg, border, fg) = if accented {
        (ct.accent_subtle, ct.accent.alpha(0.45), ct.accent)
    } else {
        (ct.pill_bg, ct.border_overlay, ct.text)
    };

    div()
        .min_w(px(20.0))
        .px(px(5.5))
        .py(px(1.5))
        .rounded(px(4.5))
        .bg(bg)
        .border_1()
        .border_b_2()
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .whitespace_nowrap()
        .child(label.to_string())
}
