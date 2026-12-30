//! Enhanced Chrome-like titlebar tab strip for `pawsh.tabs`:
//! - Left-locked pinned tab zone (optional compact icon pills + vertical divider)
//! - Colored collapsible tab group chips with continuous group accent underline
//! - Unfocused tab update hints (`Dot`, `Ring`, `Badge`) + collapsed group rollup
//! - Pre-collected tab badges from other titlebar plugins (e.g. `pawsh.split_panes`)
//! - GPUI 0.3 `on_drag` / `on_drag_move` / `on_drop` / `can_drop` with floating ghost preview
//!   and crisp `2px` drop insertion indicators respecting pinned zone & group boundaries
//! - Zero-relayout `PrepaintMotionElement` FLIP spring slide offsets

use crate::ACTIONS;
use crate::animation::TabMotionState;
use crate::config::UpdateHintStyle;
use crate::i18n::TabsKey;
use crate::state::{DragDropIndicator, TabDragPayload, TabGroup, TabsMessage, TabsState};
use gpui_kit::{
    AnyElement, AppContext, Context, DragMoveEvent, ElementId, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, canvas, div, point, px,
};
use pawsh_core::{ConnectionState, LOCAL_TRANSPORT_ID, TabId};
use pawsh_plugin_api::{
    HostAction, TabDragVisualMode, TabSlotRect, TerminalProgressState, TerminalProgressUpdate,
    WorkspaceHub,
};
use pawsh_ui::components::{IconSource, StatusDot, TabPill, TooltipView};
use pawsh_ui::motion::{
    MotionPolicy, PrepaintMotionElement, SmoothScrollExt, lerp_hsla, with_hover_motion,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, IconName, ResolvedTheme, TabSummary, WorkspaceRenderView, render_icon,
    render_icon_path, resolve_color_tag, rgb_to_hsla, status_dot_color, status_label_shared,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Floating translucent ghost preview displayed under the cursor while dragging a tab or group.
pub(crate) struct TabDragPreview {
    pub(crate) label: SharedString,
    pub(crate) accent: Hsla,
    pub(crate) bg: Hsla,
    pub(crate) fg: Hsla,
    pub(crate) border: Hsla,
    pub(crate) is_group: bool,
    pub(crate) count: Option<usize>,
    pub(crate) workspace_hub: Option<Arc<dyn WorkspaceHub>>,
    pub(crate) detach_label: SharedString,
    pub(crate) dock_label: SharedString,
}

impl Render for TabDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut pill = div()
            .px(ui_rem(10.0))
            .py(ui_rem(4.0))
            .rounded(ui_rem(7.0))
            .bg(self.bg.alpha(0.92))
            .border_1()
            .border_color(self.border)
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .w(ui_rem(7.0))
                    .h(ui_rem(7.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(self.accent),
            )
            .child(
                div()
                    .max_w(ui_rem(180.0))
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(if self.is_group {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(self.fg)
                    .whitespace_nowrap()
                    .truncate()
                    .child(self.label.clone()),
            );

        if let Some(count) = self.count {
            pill = pill.child(
                div()
                    .px(ui_rem(4.5))
                    .py(ui_rem(1.0))
                    .rounded_full()
                    .bg(self.accent.alpha(0.22))
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.fg)
                    .child(count.to_string()),
            );
        }

        if let Some(badge_label) =
            self.workspace_hub
                .as_ref()
                .and_then(|hub| match hub.active_tab_drag_visual_mode() {
                    TabDragVisualMode::InWindow => None,
                    TabDragVisualMode::DetachNewWindow => Some(self.detach_label.clone()),
                    TabDragVisualMode::DockIntoWindow => Some(self.dock_label.clone()),
                })
        {
            pill = pill.child(
                div()
                    .px(ui_rem(5.0))
                    .py(ui_rem(1.0))
                    .rounded_full()
                    .bg(self.accent.alpha(0.26))
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.fg)
                    .whitespace_nowrap()
                    .child(badge_label),
            );
        }

        pill
    }
}

/// Renders the complete enhanced titlebar tab strip (pinned zone + grouped/ungrouped scrollable zone).
pub fn render_enhanced_tab_strip(
    state: &TabsState,
    motion_state: &mut TabMotionState,
    view: &WorkspaceRenderView<'_>,
    tab_badges: &mut [Vec<AnyElement>],
    window: &Window,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let chrome = view.chrome_metrics();
    let policy = view.effective_motion();

    // Build visible layout slot list for FLIP horizontal slide spring computation
    let mut visible_slots: Vec<(TabId, bool, bool)> = Vec::with_capacity(view.tabs.len());
    let mut seen_groups_for_slots: HashMap<u64, bool> = HashMap::new();
    for tab in view.tabs {
        let is_pinned = state.is_pinned(tab.id);
        if is_pinned {
            visible_slots.push((tab.id, true, false));
            continue;
        }
        if let Some(group) = state.group_for_tab(tab.id) {
            let first = seen_groups_for_slots.insert(group.id, true).is_none();
            if !group.collapsed || tab.is_active {
                visible_slots.push((tab.id, false, first));
            }
        } else {
            visible_slots.push((tab.id, false, false));
        }
    }

    let flip_offsets = motion_state.step_tab_layout(
        &visible_slots,
        chrome,
        view.scale(),
        state.config.animate_tabs,
        &policy,
        window,
    );
    let live_group_ids: Vec<u64> = state.groups.iter().map(|g| g.id).collect();
    motion_state.retain_groups(&live_group_ids);

    // Pre-compute group expand progress (1.0 expanded -> 0.0 collapsed)
    let mut group_expand_progress: HashMap<u64, f32> = HashMap::with_capacity(state.groups.len());
    for group in &state.groups {
        let p = motion_state.step_group_expand(
            group.id,
            !group.collapsed,
            state.config.animate_tabs,
            &policy,
            window,
        );
        group_expand_progress.insert(group.id, p);
    }

    let strip_drop_sink = Rc::clone(sink);
    let target_window_id = view.window_id;
    let mut strip = div()
        .id("pawsh-tabs-strip")
        .min_w(ui_rem(0.0))
        .flex_shrink(1.0)
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(3.0))
        .h_full()
        .py(ui_rem(chrome.tab_strip_py))
        .overflow_x_scroll()
        .can_drop(|value, _, _| value.is::<TabDragPayload>())
        .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
            strip_drop_sink(
                ACTIONS.message(TabsMessage::DropOnStrip {
                    payload: payload.clone(),
                    target_window_id,
                }),
                window,
                cx,
            );
        });

    // Promptly clear any stale drop insertion bar if a drag is cancelled outside a drop target.
    if state.drag_indicator.is_some() {
        let up_sink = Rc::clone(sink);
        let out_sink = Rc::clone(sink);
        let move_sink = Rc::clone(sink);
        strip = strip
            .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                if !cx.has_active_drag() {
                    up_sink(
                        ACTIONS.message(TabsMessage::SetDragIndicator(None)),
                        window,
                        cx,
                    );
                }
            })
            .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                if !cx.has_active_drag() {
                    out_sink(
                        ACTIONS.message(TabsMessage::SetDragIndicator(None)),
                        window,
                        cx,
                    );
                }
            })
            .on_mouse_move(move |_, window, cx| {
                if !cx.has_active_drag() {
                    move_sink(
                        ACTIONS.message(TabsMessage::SetDragIndicator(None)),
                        window,
                        cx,
                    );
                }
            });
    }

    let workspace_hub: Option<Arc<dyn WorkspaceHub>> = view
        .services
        .get::<Arc<dyn WorkspaceHub>>()
        .map(|outer| Arc::clone(&*outer));
    let slot_rects: Rc<RefCell<Vec<TabSlotRect>>> =
        Rc::new(RefCell::new(Vec::with_capacity(view.tabs.len())));
    let record_slot = |tab_id: TabId, child: AnyElement| -> AnyElement {
        let slots = Rc::clone(&slot_rects);
        div()
            .relative()
            .flex_shrink_0()
            .child(child)
            .child(
                canvas(
                    move |bounds, _, _| {
                        slots.borrow_mut().push(TabSlotRect {
                            tab_id,
                            left: f32::from(bounds.origin.x),
                            top: f32::from(bounds.origin.y),
                            right: f32::from(bounds.origin.x + bounds.size.width),
                            bottom: f32::from(bounds.origin.y + bounds.size.height),
                        });
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    };

    let mut had_pinned = false;
    let mut inserted_pin_divider = false;
    let mut rendered_groups: HashMap<u64, bool> = HashMap::new();

    for (idx, tab) in view.tabs.iter().enumerate() {
        let badges = tab_badges.get_mut(idx).map_or_default(std::mem::take);
        let is_pinned = state.is_pinned(tab.id);
        let flip_dx = flip_offsets.get(&tab.id).copied().unwrap_or(0.0);

        if is_pinned {
            had_pinned = true;
            let item =
                render_tab_item(tab, true, None, badges, state, flip_dx, view, &policy, sink);
            strip = strip.child(record_slot(tab.id, item));
            continue;
        }

        if had_pinned && !inserted_pin_divider {
            inserted_pin_divider = true;
            strip = strip.child(
                div()
                    .h(ui_rem(16.0))
                    .w(px(1.0))
                    .mx(ui_rem(3.0))
                    .flex_shrink_0()
                    .bg(theme.divider_hairline),
            );
        }

        if let Some(group) = state.group_for_tab(tab.id) {
            let is_first_in_group = rendered_groups.insert(group.id, true).is_none();
            if is_first_in_group {
                let member_count = state
                    .group_member_tabs(group.id, &state.known_tab_order)
                    .len();
                let unread_count = state.group_unread_count(group.id);
                strip = strip.child(render_group_chip(
                    group,
                    member_count,
                    unread_count,
                    state.drag_indicator,
                    view,
                    &policy,
                    sink,
                ));
            }

            let expand_p = group_expand_progress.get(&group.id).copied().unwrap_or(1.0);
            let show_member = !group.collapsed || tab.is_active || expand_p > 0.04;
            if show_member {
                let group_color =
                    resolve_color_tag(Some(group.color.as_str()), theme).unwrap_or(theme.accent);
                let mut item = render_tab_item(
                    tab,
                    false,
                    Some((group.id, group_color)),
                    badges,
                    state,
                    flip_dx,
                    view,
                    &policy,
                    sink,
                );
                if group.collapsed && !tab.is_active && expand_p < 0.99 {
                    item = div()
                        .flex_shrink_0()
                        .opacity(expand_p.clamp(0.0, 1.0))
                        .child(item)
                        .into_any_element();
                }
                strip = strip.child(record_slot(tab.id, item));
            }
        } else {
            let item = render_tab_item(
                tab, false, None, badges, state, flip_dx, view, &policy, sink,
            );
            strip = strip.child(record_slot(tab.id, item));
        }
    }

    if let Some(hub) = workspace_hub {
        let flush_slots = Rc::clone(&slot_rects);
        strip = strip.child(
            canvas(
                move |_, _, _| {
                    let measured = std::mem::take(&mut *flush_slots.borrow_mut());
                    hub.update_window_tab_slots(target_window_id, measured);
                },
                |_, (), _, _| {},
            )
            .w(px(0.0))
            .h(px(0.0))
            .flex_shrink_0(),
        );
    }

    strip.smooth_scroll().into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "tab group chip renderer accepts group, counts, drag indicator, view, motion policy, and sink"
)]
fn render_group_chip(
    group: &TabGroup,
    member_count: usize,
    unread_count: usize,
    drag_indicator: Option<DragDropIndicator>,
    view: &WorkspaceRenderView<'_>,
    policy: &MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let group_id = group.id;
    let group_color = resolve_color_tag(Some(group.color.as_str()), theme).unwrap_or(theme.accent);
    let label: SharedString = if group.name.trim().is_empty() {
        view.fmt(TabsKey::group_default_name(group_id))
    } else {
        SharedString::from(group.name.clone())
    };

    let is_drop_into = drag_indicator == Some(DragDropIndicator::IntoGroup(group_id));
    let is_drop_before = drag_indicator == Some(DragDropIndicator::BeforeGroup(group_id));
    let is_drop_after = drag_indicator == Some(DragDropIndicator::AfterGroup(group_id));

    let toggle_sink = Rc::clone(sink);
    let ctx_sink = Rc::clone(sink);
    let drag_move_sink = Rc::clone(sink);
    let drop_sink = Rc::clone(sink);

    let source_window_id = view.window_id;
    let drag_payload = TabDragPayload::Group {
        source_window_id,
        group_id,
        name: label.to_string(),
        color: group.color.clone(),
        count: member_count,
    };
    let preview_bg = ct.popover_bg;
    let preview_fg = ct.text;
    let preview_border = group_color.alpha(0.65);
    let preview_hub: Option<Arc<dyn WorkspaceHub>> = view
        .services
        .get::<Arc<dyn WorkspaceHub>>()
        .map(|outer| Arc::clone(&*outer));
    let detach_label = view.msg(TabsKey::DragBadgeNewWindow);
    let dock_label = view.msg(TabsKey::DragBadgeMoveToWindow);

    let chip_bg = if is_drop_into {
        group_color.alpha(0.32)
    } else if group.collapsed {
        group_color.alpha(0.22)
    } else {
        group_color.alpha(0.16)
    };
    let chip_hover_bg = group_color.alpha(0.28);
    let chip_border = if is_drop_into {
        group_color
    } else {
        group_color.alpha(0.45)
    };

    let radius_sm = ct.radius_sm;
    let chip_text = ct.text;
    let chip_label_fg = if view.window_focused {
        ct.text
    } else {
        theme.tab_inactive_text
    };
    let chip_collapsed = group.collapsed;
    let chip_unread = unread_count > 0;
    let chip_accent = theme.accent;
    let chip_count_text = member_count.to_string();
    let tip = if group.collapsed {
        view.msg(TabsKey::GroupExpand)
    } else {
        view.msg(TabsKey::GroupCollapse)
    };
    let tip_ct = *ct;
    let tip_policy = *policy;
    let chip_h = view.chrome_metrics().tab_group_chip_h;
    let chip = with_hover_motion(
        ("tabs-group-chip-hover", group_id),
        true,
        policy,
        move |hover_t| {
            let mut el = div()
                .id(ElementId::from(("tabs-group-chip", group_id)))
                .relative()
                .h(ui_rem(chip_h))
                .px(ui_rem(8.0))
                .rounded(ui_rem(radius_sm))
                .bg(lerp_hsla(chip_bg, chip_hover_bg, hover_t))
                .border_1()
                .border_color(chip_border)
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(5.0))
                .flex_shrink_0()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                    cx.stop_propagation();
                    ctx_sink(
                        ACTIONS.message(TabsMessage::OpenGroupContextMenu {
                            group_id,
                            anchor_x: f32::from(ev.position.x),
                            anchor_y: f32::from(ev.position.y),
                        }),
                        window,
                        cx,
                    );
                })
                .on_click(move |_, window, cx| {
                    toggle_sink(
                        ACTIONS.message(TabsMessage::ToggleGroupCollapsed(group_id)),
                        window,
                        cx,
                    );
                })
                .on_drag(drag_payload, move |payload, _, _, cx| {
                    let (name, count) = match payload {
                        TabDragPayload::Group { name, count, .. } => (name.clone(), Some(*count)),
                        TabDragPayload::Tab { title, .. } | TabDragPayload::Pane { title, .. } => {
                            (title.clone(), None)
                        }
                    };
                    let hub = preview_hub.clone();
                    let detach = detach_label.clone();
                    let dock = dock_label.clone();
                    cx.new(|_| TabDragPreview {
                        label: SharedString::from(name),
                        accent: group_color,
                        bg: preview_bg,
                        fg: preview_fg,
                        border: preview_border,
                        is_group: true,
                        count,
                        workspace_hub: hub,
                        detach_label: detach,
                        dock_label: dock,
                    })
                })
                .can_drop(|value, _, _| value.is::<TabDragPayload>())
                .on_drag_move::<TabDragPayload>(
                    move |ev: &DragMoveEvent<TabDragPayload>, window, cx| {
                        if !ev.bounds.contains(&ev.event.position) {
                            return;
                        }
                        let indicator = match ev.drag(cx) {
                            TabDragPayload::Tab { .. } => DragDropIndicator::IntoGroup(group_id),
                            TabDragPayload::Group {
                                group_id: dragged, ..
                            } => {
                                if *dragged == group_id {
                                    return;
                                }
                                let mid_x = f32::from(ev.bounds.origin.x)
                                    + f32::from(ev.bounds.size.width) * 0.5;
                                if f32::from(ev.event.position.x) >= mid_x {
                                    DragDropIndicator::AfterGroup(group_id)
                                } else {
                                    DragDropIndicator::BeforeGroup(group_id)
                                }
                            }
                            TabDragPayload::Pane { .. } => {
                                let mid_x = f32::from(ev.bounds.origin.x)
                                    + f32::from(ev.bounds.size.width) * 0.5;
                                if f32::from(ev.event.position.x) >= mid_x {
                                    DragDropIndicator::AfterGroup(group_id)
                                } else {
                                    DragDropIndicator::BeforeGroup(group_id)
                                }
                            }
                        };
                        if drag_indicator != Some(indicator) {
                            drag_move_sink(
                                ACTIONS.message(TabsMessage::SetDragIndicator(Some(indicator))),
                                window,
                                cx,
                            );
                        }
                    },
                )
                .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
                    let place_after =
                        matches!(drag_indicator, Some(DragDropIndicator::AfterGroup(_)));
                    drop_sink(
                        ACTIONS.message(TabsMessage::DropOnGroup {
                            payload: payload.clone(),
                            target_window_id: source_window_id,
                            target_group_id: group_id,
                            place_after,
                        }),
                        window,
                        cx,
                    );
                })
                .child(
                    div()
                        .w(ui_rem(7.0))
                        .h(ui_rem(7.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(group_color),
                )
                .child(
                    div()
                        .max_w(ui_rem(96.0))
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(chip_label_fg)
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                );

            if chip_collapsed {
                el = el.child(
                    div()
                        .px(ui_rem(4.0))
                        .rounded_full()
                        .bg(group_color.alpha(0.28))
                        .text_size(ui_rem(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(chip_text)
                        .child(chip_count_text),
                );
                if chip_unread {
                    el = el.child(
                        div()
                            .w(ui_rem(6.0))
                            .h(ui_rem(6.0))
                            .rounded_full()
                            .bg(chip_accent),
                    );
                }
            }

            el.tooltip(TooltipView::for_text(tip, &tip_ct, tip_policy))
        },
    );

    wrap_with_drop_bars(
        chip.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "tab item renderer accepts tab summary, pin/group state, badges, plugin state, FLIP offset, view, policy, and sink"
)]
fn render_tab_item(
    tab: &TabSummary,
    is_pinned: bool,
    group_accent: Option<(u64, Hsla)>,
    badges: Vec<AnyElement>,
    state: &TabsState,
    flip_dx: f32,
    view: &WorkspaceRenderView<'_>,
    policy: &MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let tab_id = tab.id;
    let tab_num = tab_id.as_u64();
    let is_remote = tab.transport_id != LOCAL_TRANSPORT_ID;
    let has_unread = !tab.is_active && state.has_unread_tab(tab_id);
    let hint_style = state.config.update_hint_style;
    let drag_indicator = state.drag_indicator;

    let is_drop_before = drag_indicator == Some(DragDropIndicator::BeforeTab(tab_id));
    let is_drop_after = drag_indicator == Some(DragDropIndicator::AfterTab(tab_id));

    let mut comp_theme = *ct;
    comp_theme.elevated = theme.tab_active_bg;
    comp_theme.border_subtle = theme.subtle_border;
    comp_theme.specular_rim = theme.specular_rim;
    comp_theme.control_hover = theme.control_hover_bg;
    comp_theme.text_muted = theme.tab_inactive_text;
    if !view.window_focused {
        comp_theme.text = theme.tab_inactive_text;
    }

    let custom_color = resolve_color_tag(tab.color_tag.as_deref(), theme);
    let env_tab_accent = if tab.is_active {
        view.active_env_style.and_then(|s| s.tab_accent)
    } else {
        None
    };

    let effective_accent = if let Some(rgb) = env_tab_accent {
        rgb_to_hsla(rgb, if view.window_focused { 1.0 } else { 0.45 })
    } else if let Some(tag_color) = custom_color {
        if view.window_focused {
            tag_color
        } else {
            tag_color.alpha(0.45)
        }
    } else if let Some((_, gcolor)) = group_accent {
        if view.window_focused {
            gcolor
        } else {
            gcolor.alpha(0.45)
        }
    } else if !view.window_focused {
        rgb_to_hsla(theme.palette.colors.accent, 0.40)
    } else {
        theme.accent
    };
    comp_theme.accent = effective_accent;

    let leading_icon = match &tab.icon_path {
        Some(path) => IconSource::from(path.clone()),
        None => IconSource::from(IconName::Terminal),
    };

    let select_sink = Rc::clone(sink);
    let mid_close_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let ctx_sink = Rc::clone(sink);
    let drag_start_sink = Rc::clone(sink);
    let drag_move_sink = Rc::clone(sink);
    let drop_sink = Rc::clone(sink);

    let source_window_id = view.window_id;
    let drag_payload = TabDragPayload::Tab {
        source_window_id,
        tab_id,
        title: tab.title.clone(),
        color: tab.color_tag.clone(),
        pinned: is_pinned,
    };
    let tab_progress = state.progress_for_tab(tab_id);
    let preview_bg = ct.popover_bg;
    let preview_fg = ct.text;
    let preview_border = effective_accent.alpha(0.65);
    let preview_hub: Option<Arc<dyn WorkspaceHub>> = view
        .services
        .get::<Arc<dyn WorkspaceHub>>()
        .map(|outer| Arc::clone(&*outer));
    let detach_label = view.msg(TabsKey::DragBadgeNewWindow);
    let dock_label = view.msg(TabsKey::DragBadgeMoveToWindow);

    let pill_el: AnyElement = if is_pinned && state.config.compact_pinned_tabs {
        render_compact_pinned_pill(
            tab,
            effective_accent,
            has_unread,
            hint_style,
            view,
            &comp_theme,
            policy,
            select_sink,
        )
    } else {
        let mut pill = TabPill::new(
            ElementId::from(("tabs-pill", tab_num)),
            tab.title.clone(),
            tab.is_active,
            &comp_theme,
        )
        .icon(leading_icon)
        .animate_enter(state.config.animate_tabs)
        .min_width(if is_pinned { 92.0 } else { 116.0 })
        .max_width(if is_pinned { 148.0 } else { 210.0 })
        .height(view.chrome_metrics().tab_pill_h)
        .motion(*policy)
        .on_select(move |window, cx| {
            select_sink(HostAction::SelectTab(tab_id), window, cx);
        });

        if !is_pinned {
            pill = pill
                .close_icon(IconName::Close)
                .close_tooltip_with_shortcut(
                    view.msg(TabsKey::MenuClose),
                    if cfg!(target_os = "macos") {
                        "⌘W"
                    } else {
                        "Ctrl+Shift+W"
                    },
                )
                .on_close(move |window, cx| {
                    close_sink(HostAction::CloseTab(tab_id), window, cx);
                });
        }

        if !tab.connection_state.is_connected() {
            pill = pill
                .status_color(status_dot_color(&tab.connection_state, theme))
                .status_pulsing(tab.connection_state.is_connecting_or_reconnecting());
        } else if let Some(tag_color) = custom_color {
            pill = pill.status_color(tag_color);
        } else if is_remote {
            pill = pill.status_color(status_dot_color(&tab.connection_state, theme));
        }

        let mut badge_row = div().flex().items_center().gap(ui_rem(4.0));
        let mut has_any_badge = false;

        if matches!(tab.connection_state, ConnectionState::Reconnecting { .. }) {
            has_any_badge = true;
            let tip = status_label_shared(&tab.connection_state, view.i18n);
            badge_row = badge_row.child(
                div()
                    .id(("tabs-conn-reconn", tab_num))
                    .flex_shrink_0()
                    .tooltip(TooltipView::for_text(tip, ct, *policy))
                    .child(render_icon(IconName::RefreshCw, 11.0, theme.warning)),
            );
        } else if matches!(
            tab.connection_state,
            ConnectionState::Failed { .. } | ConnectionState::Disconnected { reason: Some(_) }
        ) {
            has_any_badge = true;
            let tip = status_label_shared(&tab.connection_state, view.i18n);
            badge_row = badge_row.child(
                div()
                    .id(("tabs-conn-lost", tab_num))
                    .flex_shrink_0()
                    .tooltip(TooltipView::for_text(tip, ct, *policy))
                    .child(render_icon(IconName::Unplug, 11.0, theme.danger)),
            );
        }

        if is_pinned {
            has_any_badge = true;
            badge_row = badge_row.child(render_icon(IconName::Pin, 11.0, effective_accent));
        }

        if has_unread && let Some(hint_el) = render_unread_hint(hint_style, theme, view) {
            has_any_badge = true;
            badge_row = badge_row.child(hint_el);
        }

        for b in badges {
            has_any_badge = true;
            badge_row = badge_row.child(b);
        }

        if has_any_badge {
            pill = pill.badge(badge_row);
        }

        let mut pill_wrap = div().relative().flex_shrink_0().child(pill);

        // Ring hint style adds a subtle glowing accent outline on unfocused updated tabs
        if has_unread && matches!(hint_style, UpdateHintStyle::Ring) {
            pill_wrap = pill_wrap.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(ui_rem(ct.radius_sm))
                    .border_1()
                    .border_color(theme.accent.alpha(0.65)),
            );
        }

        // Subtle 2px per-tab OSC 9;4 progress indicator bar along bottom edge
        if let Some(prog) = tab_progress {
            pill_wrap = pill_wrap.child(render_tab_progress_bar(prog, ct, effective_accent));
        }

        // Continuous Chrome-like bottom group color accent bar
        if let Some((_, gcolor)) = group_accent {
            pill_wrap = pill_wrap.child(
                div()
                    .absolute()
                    .bottom(ui_rem(-2.0))
                    .left(ui_rem(2.0))
                    .right(ui_rem(2.0))
                    .h(px(2.0))
                    .rounded_full()
                    .bg(gcolor.alpha(if tab.is_active { 0.95 } else { 0.65 })),
            );
        }

        pill_wrap.into_any_element()
    };

    let session_id = tab.focused_session_id;
    let interactive = div()
        .id(ElementId::from(("tabs-wrap", tab_num)))
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
            cx.stop_propagation();
            if !is_pinned {
                mid_close_sink(HostAction::CloseTab(tab_id), window, cx);
            }
        })
        .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
            cx.stop_propagation();
            ctx_sink(
                ACTIONS.message(TabsMessage::OpenTabContextMenu {
                    tab_id,
                    session_id,
                    anchor_x: f32::from(ev.position.x),
                    anchor_y: f32::from(ev.position.y),
                }),
                window,
                cx,
            );
        })
        .on_drag(drag_payload, move |payload, _, window, cx| {
            if let TabDragPayload::Tab {
                source_window_id,
                tab_id,
                ..
            } = payload
            {
                drag_start_sink(
                    ACTIONS.message(TabsMessage::StartTabDrag {
                        source_window_id: *source_window_id,
                        tab_id: *tab_id,
                    }),
                    window,
                    cx,
                );
            }
            let label = payload.display_label().to_string();
            let hub = preview_hub.clone();
            let detach = detach_label.clone();
            let dock = dock_label.clone();
            cx.new(|_| TabDragPreview {
                label: SharedString::from(label),
                accent: effective_accent,
                bg: preview_bg,
                fg: preview_fg,
                border: preview_border,
                is_group: false,
                count: None,
                workspace_hub: hub,
                detach_label: detach,
                dock_label: dock,
            })
        })
        .can_drop(|value, _, _| value.is::<TabDragPayload>())
        .on_drag_move::<TabDragPayload>(move |ev: &DragMoveEvent<TabDragPayload>, window, cx| {
            if !ev.bounds.contains(&ev.event.position) {
                return;
            }
            if let TabDragPayload::Tab {
                tab_id: dragged, ..
            } = ev.drag(cx)
                && *dragged == tab_id
            {
                return;
            }
            let mid_x = f32::from(ev.bounds.origin.x) + f32::from(ev.bounds.size.width) * 0.5;
            let indicator = if f32::from(ev.event.position.x) >= mid_x {
                DragDropIndicator::AfterTab(tab_id)
            } else {
                DragDropIndicator::BeforeTab(tab_id)
            };
            if drag_indicator != Some(indicator) {
                drag_move_sink(
                    ACTIONS.message(TabsMessage::SetDragIndicator(Some(indicator))),
                    window,
                    cx,
                );
            }
        })
        .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
            let place_after = matches!(drag_indicator, Some(DragDropIndicator::AfterTab(_)));
            drop_sink(
                ACTIONS.message(TabsMessage::DropOnTab {
                    payload: payload.clone(),
                    target_window_id: source_window_id,
                    target_tab_id: tab_id,
                    place_after,
                }),
                window,
                cx,
            );
        })
        .child(pill_el);

    let with_bars = wrap_with_drop_bars(
        interactive.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    );

    if flip_dx.abs() > 0.25 {
        PrepaintMotionElement::new(with_bars, point(px(flip_dx), px(0.0)), false).into_any_element()
    } else {
        with_bars
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "compact pinned tab pill renderer accepts tab summary, accent, unread state, hint style, view, theme, policy, and sink"
)]
fn render_compact_pinned_pill(
    tab: &TabSummary,
    accent: Hsla,
    has_unread: bool,
    hint_style: UpdateHintStyle,
    view: &WorkspaceRenderView<'_>,
    comp_theme: &pawsh_ui::ComponentTheme,
    policy: &MotionPolicy,
    select_sink: HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let chrome = view.chrome_metrics();
    let tab_id = tab.id;
    let tab_num = tab_id.as_u64();
    let bg = if tab.is_active {
        theme.tab_active_bg
    } else {
        gpui_kit::transparent_black()
    };
    let hover_bg = theme.control_hover_bg;
    let border = if has_unread && matches!(hint_style, UpdateHintStyle::Ring) {
        accent.alpha(0.75)
    } else if tab.is_active {
        theme.subtle_border
    } else {
        gpui_kit::transparent_black()
    };
    let icon_color = if tab.is_active {
        accent
    } else if resolve_color_tag(tab.color_tag.as_deref(), theme).is_some() {
        accent.alpha(0.90)
    } else {
        theme.tab_inactive_text
    };

    let icon_el = match &tab.icon_path {
        Some(path) => render_icon_path(path.clone(), 14.0, icon_color),
        None => render_icon(IconName::Terminal, 14.0, icon_color),
    };

    let conn_non_connected = !tab.connection_state.is_connected();
    let conn_pulsing = tab.connection_state.is_connecting_or_reconnecting();
    let conn_dot_color = status_dot_color(&tab.connection_state, theme);
    let tooltip = if conn_non_connected {
        let status = status_label_shared(&tab.connection_state, view.i18n);
        format!("{} · {status}", tab.title)
    } else if has_unread {
        format!("{} · {}", tab.title, view.msg(TabsKey::TabUnreadTooltip))
    } else {
        format!("{} · {}", tab.title, view.msg(TabsKey::TabPinnedTooltip))
    };

    let radius_sm = comp_theme.radius_sm;
    let comp_copy = *comp_theme;
    let policy_copy = *policy;
    let is_active_tab = tab.is_active;
    let is_unread_dot = has_unread && hint_style.is_enabled();
    let theme_accent = theme.accent;
    let pill_h = chrome.tab_pill_h;
    let pill_w = chrome.tab_pinned_w;
    let pill = with_hover_motion(
        ("tabs-pinned-pill-hover", tab_num),
        !is_active_tab,
        policy,
        move |hover_t| {
            let mut el = div()
                .id(ElementId::from(("tabs-pinned-pill", tab_num)))
                .relative()
                .h(ui_rem(pill_h))
                .w(ui_rem(pill_w))
                .rounded(ui_rem(radius_sm))
                .bg(lerp_hsla(bg, hover_bg, hover_t))
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    select_sink(HostAction::SelectTab(tab_id), window, cx);
                })
                .tooltip(TooltipView::for_text(tooltip, &comp_copy, policy_copy))
                .child(icon_el);

            if is_active_tab {
                el = el.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left(ui_rem(7.0))
                        .right(ui_rem(7.0))
                        .h(px(2.0))
                        .rounded_full()
                        .bg(accent),
                );
            }

            // Small top-right corner badge: connection alert takes precedence, then unread, then pin
            if conn_non_connected {
                el = el.child(
                    div().absolute().top(ui_rem(3.0)).right(ui_rem(3.0)).child(
                        StatusDot::new(conn_dot_color)
                            .size(6.0)
                            .pulsing(("tabs-pinned-conn-dot", tab_num), conn_pulsing)
                            .motion(policy_copy),
                    ),
                );
            } else if is_unread_dot {
                el = el.child(
                    div()
                        .absolute()
                        .top(ui_rem(3.0))
                        .right(ui_rem(3.0))
                        .w(ui_rem(6.0))
                        .h(ui_rem(6.0))
                        .rounded_full()
                        .bg(theme_accent),
                );
            } else {
                el = el.child(
                    div()
                        .absolute()
                        .top(ui_rem(3.0))
                        .right(ui_rem(3.0))
                        .w(ui_rem(4.0))
                        .h(ui_rem(4.0))
                        .rounded_full()
                        .bg(accent.alpha(0.55)),
                );
            }

            el
        },
    );

    pill.into_any_element()
}

fn render_unread_hint(
    style: UpdateHintStyle,
    theme: &ResolvedTheme,
    view: &WorkspaceRenderView<'_>,
) -> Option<AnyElement> {
    match style {
        UpdateHintStyle::Off => None,
        UpdateHintStyle::Dot | UpdateHintStyle::Ring => Some(
            div()
                .w(ui_rem(7.0))
                .h(ui_rem(7.0))
                .rounded_full()
                .flex_shrink_0()
                .bg(theme.accent)
                .border_1()
                .border_color(theme.accent.alpha(0.4))
                .into_any_element(),
        ),
        UpdateHintStyle::Badge => Some(
            div()
                .px(ui_rem(4.5))
                .py(ui_rem(1.0))
                .rounded_full()
                .bg(theme.accent.alpha(0.22))
                .border_1()
                .border_color(theme.accent.alpha(0.45))
                .text_size(ui_rem(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .child(view.msg(TabsKey::SidebarUnreadBadge))
                .into_any_element(),
        ),
    }
}

fn wrap_with_drop_bars(child: AnyElement, before: bool, after: bool, accent: Hsla) -> AnyElement {
    if !before && !after {
        return child;
    }
    let mut wrap = div().relative().flex_shrink_0().child(child);
    if before {
        wrap = wrap.child(
            div()
                .absolute()
                .left(px(-2.0))
                .top(ui_rem(2.0))
                .bottom(ui_rem(2.0))
                .w(px(2.5))
                .rounded_full()
                .bg(accent),
        );
    }
    if after {
        wrap = wrap.child(
            div()
                .absolute()
                .right(px(-2.0))
                .top(ui_rem(2.0))
                .bottom(ui_rem(2.0))
                .w(px(2.5))
                .rounded_full()
                .bg(accent),
        );
    }
    wrap.into_any_element()
}

/// Renders a subtle 2px OSC 9;4 progress bar overlay anchored to the bottom of a tab pill.
fn render_tab_progress_bar(
    progress: TerminalProgressUpdate,
    ct: &pawsh_ui::ComponentTheme,
    accent: Hsla,
) -> AnyElement {
    let color = match progress.state {
        TerminalProgressState::Error => ct.danger,
        TerminalProgressState::Paused => ct.warning,
        TerminalProgressState::Normal
        | TerminalProgressState::Indeterminate
        | TerminalProgressState::Hidden => accent,
    };
    let pct = match progress.state {
        TerminalProgressState::Indeterminate => 0.45_f32,
        TerminalProgressState::Hidden => 0.0_f32,
        TerminalProgressState::Error => {
            f32::from(progress.progress.unwrap_or(100).min(100)) / 100.0
        }
        TerminalProgressState::Paused => {
            f32::from(progress.progress.unwrap_or(50).min(100)) / 100.0
        }
        TerminalProgressState::Normal => f32::from(progress.progress.unwrap_or(0).min(100)) / 100.0,
    };
    let is_indeterminate = progress.state == TerminalProgressState::Indeterminate;
    let fill = if is_indeterminate {
        div()
            .h_full()
            .w(gpui_kit::relative(0.45))
            .ml(gpui_kit::relative(0.28))
            .rounded_full()
            .bg(color.alpha(0.90))
    } else {
        div()
            .h_full()
            .w(gpui_kit::relative(pct.clamp(0.05, 1.0)))
            .rounded_full()
            .bg(color.alpha(0.92))
    };

    div()
        .absolute()
        .left(ui_rem(4.0))
        .right(ui_rem(4.0))
        .bottom(px(1.0))
        .h(px(2.0))
        .rounded_full()
        .bg(color.alpha(0.18))
        .overflow_hidden()
        .child(fill)
        .into_any_element()
}
