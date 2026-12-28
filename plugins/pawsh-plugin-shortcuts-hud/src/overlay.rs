//! Centered frosted Z5 Shortcuts Quick Reference HUD overlay renderer for `pawsh.shortcuts_hud`.
//!
//! Supports two seamless modes:
//! - **Hold Preview** (`HudMode::HoldPreview`): calm, scannable, balanced 2-column cheatsheet
//!   with held-trigger keycap pills, `"Release to dismiss"` indicator, and a `"Pin"` button.
//! - **Pinned** (`HudMode::Pinned`): live `SearchInput` filter and clickable command rows that
//!   dismiss the overlay and execute the selected action immediately.

use crate::catalog::{ShortcutCategory, ShortcutEntry, build_shortcuts_catalog_with_overrides};
use crate::i18n::ShortcutsHudKey;
use crate::state::{HudMessage, HudMode, ShortcutsHudShared};
use crate::{OVERLAY_HUD, PLUGIN_ID};
use gpui_kit::{
    AnimationExt, AnyElement, Div, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, div, point, px,
};
use pawsh_plugin_api::{KeybindingsSnapshotProvider, PluginActions};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, ComponentTheme, ControlSize, DynamicList, EmptyState, IconButton,
    SearchInput, Tone, TooltipView,
};
use pawsh_ui::motion::{MotionPolicy, PrepaintMotionElement, lerp_hsla, with_hover_motion};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, WhenExt,
    WorkspaceRenderView, render_icon,
};
use std::rc::Rc;
use std::sync::Arc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

fn dispatch_msg(
    sink: &HostActionSink,
    msg: HudMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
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

    let metrics = view.viewport_metrics();
    let card_w = metrics.clamp_width_px(
        if metrics.has_valid_width() {
            860.0
        } else {
            820.0
        },
        320.0,
        860.0,
        48.0,
    );
    let card_max_h = metrics.clamp_height_px(
        if metrics.has_valid_height() {
            660.0
        } else {
            600.0
        },
        240.0,
        660.0,
        0.0,
        64.0,
    );
    let two_columns = metrics.scale.to_design(f32::from(card_w)) >= 620.0 && groups.len() > 1;
    let header_and_footer_design = if is_pinned { 152.0 } else { 98.0 };
    let body_max_h =
        px((f32::from(card_max_h) - metrics.scale.to_px_f32(header_and_footer_design)).max(120.0));

    // Header row
    let mut header_left = div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(8.0))
        .child(
            div()
                .w(ui_rem(30.0))
                .h(ui_rem(30.0))
                .rounded(ui_rem(7.0))
                .bg(ct.accent_subtle)
                .border_1()
                .border_color(ct.accent.alpha(0.28))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(render_icon(IconName::Keyboard, ICON_TOOLBAR, ct.accent)),
        )
        .child(
            div()
                .text_size(ui_rem(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .whitespace_nowrap()
                .child(view.msg(ShortcutsHudKey::HudTitle)),
        );

    if is_pinned {
        header_left = header_left
            .child(
                Badge::new(view.msg(ShortcutsHudKey::HudPinnedBadge), ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
            )
            .child(
                Badge::new(
                    view.fmt(ShortcutsHudKey::hud_count_badge(total_entries)),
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
            .gap(ui_rem(3.0))
            .flex_shrink_0();
        for token in state.config.trigger_key.keycap_tokens() {
            trigger_pills = trigger_pills.child(render_keycap(token, ct, true));
        }
        header_left = header_left.child(trigger_pills).child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(ct.text_muted)
                .whitespace_nowrap()
                .child(view.msg(ShortcutsHudKey::HudReleaseToDismiss)),
        );
    }

    if conflict_count > 0 {
        header_left = header_left.child(
            Badge::new(
                view.fmt(ShortcutsHudKey::hud_conflict_badge(conflict_count)),
                ct,
            )
            .tone(Tone::Warning)
            .icon(IconName::AlertTriangle)
            .size(ControlSize::Xs),
        );
    }

    let mut header_right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0))
        .flex_shrink_0();

    if is_pinned {
        header_right = header_right
            .child(
                Button::new(
                    "shortcuts-hud-edit-keybindings-btn",
                    view.msg(ShortcutsHudKey::HudEditKeybindingsBtn),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Xs)
                .icon(IconName::Edit)
                .tooltip(view.msg(ShortcutsHudKey::HudEditKeybindingsTooltip))
                .motion(motion)
                .on_click(dispatch_msg(sink, HudMessage::OpenKeybindingsEditor)),
            )
            .child(
                IconButton::new("shortcuts-hud-settings-btn", IconName::Sliders, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(26.0)
                    .icon_size(ICON_SM)
                    .radius(6.0)
                    .tooltip(view.msg(ShortcutsHudKey::HudSettingsTooltip))
                    .motion(motion)
                    .on_click(dispatch_msg(sink, HudMessage::OpenSettings)),
            );
    } else {
        header_right = header_right.child(
            Button::new(
                "shortcuts-hud-pin-btn",
                view.msg(ShortcutsHudKey::HudPinBtn),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::Pin)
            .tooltip(view.msg(ShortcutsHudKey::HudPinTooltip))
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
            .tooltip(view.msg(ShortcutsHudKey::HudCloseTooltip))
            .motion(motion)
            .on_click(dispatch_msg(sink, HudMessage::CloseHud)),
    );

    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(16.0))
        .py(ui_rem(12.0))
        .border_b_1()
        .border_color(ct.border_divider)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(12.0))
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
        .placeholder(view.msg(ShortcutsHudKey::HudSearchPlaceholder))
        .focused(state.filter_focused)
        .size(ControlSize::Md)
        .clear_icon(IconName::Close)
        .clear_tooltip(view.msg(ShortcutsHudKey::HudClearFilter))
        .motion(motion)
        .on_focus(move |window, cx| {
            focus_sink(ACTIONS.message(HudMessage::FocusFilter), window, cx);
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            select_sink(
                ACTIONS.message(HudMessage::SetFilterSelection { anchor, cursor }),
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            clear_sink(ACTIONS.message(HudMessage::ClearFilter), window, cx);
        });

        if !query.trim().is_empty() {
            search = search.result_count(total_entries.to_string());
        }

        div()
            .w_full()
            .flex_shrink_0()
            .px(ui_rem(16.0))
            .py(ui_rem(10.0))
            .border_b_1()
            .border_color(ct.border_divider)
            .child(search)
    });

    // Scrollable category cards body (virtualized via DynamicList for 150-300+ commands)
    let body: AnyElement = if groups.is_empty() {
        let mut empty = EmptyState::new(view.msg(ShortcutsHudKey::HudEmptyTitle), ct)
            .icon(IconName::Search)
            .motion(motion);
        if !query.trim().is_empty() {
            empty = empty.action(
                view.msg(ShortcutsHudKey::HudClearFilter),
                dispatch_msg(sink, HudMessage::ClearFilter),
            );
        }
        div()
            .id("shortcuts-hud-body")
            .w_full()
            .min_h(px(0.0))
            .max_h(body_max_h)
            .px(ui_rem(16.0))
            .py(ui_rem(12.0))
            .child(div().w_full().py(ui_rem(28.0)).child(empty))
            .into_any_element()
    } else {
        enum HudCell {
            CategoryHeader {
                icon: IconName,
                title: SharedString,
                count: usize,
                is_empty: bool,
            },
            ShortcutItem {
                seq: usize,
                entry: ShortcutEntry,
                is_last: bool,
            },
        }

        let flatten_groups =
            |group_list: Vec<ShortcutGroup>, row_seq: &mut usize| -> Vec<HudCell> {
                let mut cells = Vec::new();
                for (cat, entries) in group_list {
                    let count = entries.len();
                    cells.push(HudCell::CategoryHeader {
                        icon: cat.icon(),
                        title: view.msg(cat.key()),
                        count,
                        is_empty: count == 0,
                    });
                    for (i, entry) in entries.into_iter().enumerate() {
                        let seq = *row_seq;
                        *row_seq += 1;
                        cells.push(HudCell::ShortcutItem {
                            seq,
                            entry,
                            is_last: i + 1 == count,
                        });
                    }
                }
                cells
            };

        let mut row_seq = 0usize;
        let (left_cells, right_cells): (Rc<Vec<HudCell>>, Option<Rc<Vec<HudCell>>>) = if two_columns
        {
            let (left_groups, right_groups) = balance_two_columns(groups);
            let l = flatten_groups(left_groups, &mut row_seq);
            let r = flatten_groups(right_groups, &mut row_seq);
            (Rc::new(l), Some(Rc::new(r)))
        } else {
            (Rc::new(flatten_groups(groups, &mut row_seq)), None)
        };
        let row_count = right_cells
            .as_ref()
            .map_or(left_cells.len(), |r| left_cells.len().max(r.len()));

        let mut query_hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in query.as_bytes() {
            query_hash ^= u64::from(*b);
            query_hash = query_hash.wrapping_mul(0x0100_0000_01b3);
        }
        query_hash ^= u64::from(two_columns);
        query_hash ^= u64::from(is_pinned) << 1;

        let labels = ShortcutRowLabels {
            conflict_badge: view.msg(ShortcutsHudKey::HudConflictRowBadge),
            custom_badge: view.msg(ShortcutsHudKey::HudCustomRowBadge),
            unbound_dash: view.msg(ShortcutsHudKey::HudUnboundDash),
        };
        let comp_copy = *ct;
        let list_sink = Rc::clone(sink);

        let render_cell =
            move |cell: &HudCell, labels: &ShortcutRowLabels, sink: &HostActionSink| match cell {
                HudCell::CategoryHeader {
                    icon,
                    title,
                    count,
                    is_empty,
                } => {
                    let mut card_top = div()
                        .w_full()
                        .bg(comp_copy.control_bg)
                        .border_t_1()
                        .border_l_1()
                        .border_r_1()
                        .border_color(comp_copy.border_subtle)
                        .rounded_t(ui_rem(comp_copy.radius_md))
                        .px(ui_rem(10.0))
                        .pt(ui_rem(9.0))
                        .pb(ui_rem(4.0))
                        .child(
                            div()
                                .w_full()
                                .pb(ui_rem(6.0))
                                .border_b_1()
                                .border_color(comp_copy.border_subtle)
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(ui_rem(6.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(ui_rem(6.0))
                                        .child(render_icon(*icon, 13.0, comp_copy.accent))
                                        .child(
                                            div()
                                                .text_size(ui_rem(11.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(comp_copy.text)
                                                .child(title.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(ui_rem(10.5))
                                        .text_color(comp_copy.text_muted)
                                        .child(count.to_string()),
                                ),
                        );
                    if *is_empty {
                        card_top = card_top
                            .border_b_1()
                            .rounded_b(ui_rem(comp_copy.radius_md))
                            .pb(ui_rem(9.0))
                            .mb(ui_rem(10.0));
                    }
                    card_top.into_any_element()
                }
                HudCell::ShortcutItem {
                    seq,
                    entry,
                    is_last,
                } => {
                    let mut slice = div()
                        .w_full()
                        .bg(comp_copy.control_bg)
                        .border_l_1()
                        .border_r_1()
                        .border_color(comp_copy.border_subtle)
                        .px(ui_rem(10.0))
                        .py(ui_rem(1.0))
                        .child(render_shortcut_row(
                            *seq, entry, is_pinned, labels, &comp_copy, motion, sink,
                        ));
                    if *is_last {
                        slice = slice
                            .border_b_1()
                            .rounded_b(ui_rem(comp_copy.radius_md))
                            .pb(ui_rem(9.0))
                            .mb(ui_rem(10.0));
                    }
                    slice.into_any_element()
                }
            };

        DynamicList::new("shortcuts-hud-body", row_count, move |row_ix, _, _| {
            if let Some(ref r_cells) = right_cells {
                let left_el = left_cells.get(row_ix).map_or_else(
                    || div().flex_1().min_w(px(0.0)).into_any_element(),
                    |c| {
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(render_cell(c, &labels, &list_sink))
                            .into_any_element()
                    },
                );
                let right_el = r_cells.get(row_ix).map_or_else(
                    || div().flex_1().min_w(px(0.0)).into_any_element(),
                    |c| {
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(render_cell(c, &labels, &list_sink))
                            .into_any_element()
                    },
                );
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(ui_rem(12.0))
                    .child(left_el)
                    .child(right_el)
                    .into_any_element()
            } else {
                left_cells.get(row_ix).map_or_else(
                    || div().into_any_element(),
                    |c| render_cell(c, &labels, &list_sink),
                )
            }
        })
        .sizing_behavior(ListSizingBehavior::Infer)
        .estimated_item_height(ui_rem(32.0))
        .reset_key(query_hash)
        .w_full()
        .min_h(px(0.0))
        .max_h(body_max_h)
        .px(ui_rem(16.0))
        .py(ui_rem(12.0))
        .into_any_element()
    };

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != OVERLAY_HUD);

    let mut card = div()
        .id("shortcuts-hud-card")
        .w(card_w)
        .max_h(card_max_h)
        .rounded(ui_rem(ct.radius_lg))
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
            .occlude()
            .cursor_default()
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
        .child(body);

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
            .cursor_default()
            .on_scroll(|_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                close_left(ACTIONS.message(HudMessage::CloseHud), window, cx);
            })
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                close_right(ACTIONS.message(HudMessage::CloseHud), window, cx);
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

struct ShortcutRowLabels {
    conflict_badge: SharedString,
    custom_badge: SharedString,
    unbound_dash: SharedString,
}

fn render_shortcut_row(
    idx: usize,
    entry: &ShortcutEntry,
    is_pinned: bool,
    labels: &ShortcutRowLabels,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let mut keys_group = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(3.0))
        .flex_shrink_0();

    if entry.has_conflict {
        keys_group = keys_group.child(
            Badge::new(labels.conflict_badge.clone(), ct)
                .tone(Tone::Warning)
                .size(ControlSize::Xs),
        );
    } else if entry.is_customized {
        keys_group = keys_group.child(
            Badge::new(labels.custom_badge.clone(), ct)
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
        );
    }

    if entry.keycaps.is_empty() {
        keys_group = keys_group.child(
            div()
                .px(ui_rem(5.0))
                .py(ui_rem(1.5))
                .rounded(ui_rem(4.0))
                .text_size(ui_rem(10.0))
                .text_color(ct.text_muted)
                .child(labels.unbound_dash.clone()),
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
        .px(ui_rem(6.0))
        .py(ui_rem(4.5))
        .rounded(ui_rem(ct.radius_xs))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(10.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(12.0))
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
                row.bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
                    .cursor_pointer()
                    .active(move |s| s.bg(active_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        invoke_sink(
                            ACTIONS.message(HudMessage::InvokeCommand(cmd_id.clone())),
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
        .min_w(ui_rem(20.0))
        .px(ui_rem(5.5))
        .py(ui_rem(1.5))
        .rounded(ui_rem(4.5))
        .bg(bg)
        .border_1()
        .border_b_2()
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .text_size(ui_rem(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .whitespace_nowrap()
        .child(label.to_string())
}
