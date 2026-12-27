//! Standalone collapsible **Tabs & Groups Tree Sidebar** (`pawsh.tabs`).
//!
//! Renders a live Chrome-inspired vertical workspace tree:
//! - **Pinned Tabs** section
//! - **Collapsible Colored Groups** -> Tabs -> Split Panes (via `view.all_sessions`)
//! - **Ungrouped Open Tabs** -> Split Panes
//! - Unfocused update hints, color dots, click-to-focus, right-click full context menus, and
//!   drag-and-drop reordering across tabs and groups.

use crate::ACTIONS;
use crate::i18n::TabsKey;
use crate::state::{DragDropIndicator, TabDragPayload, TabGroup, TabsMessage, TabsState};
use crate::tab_strip::TabDragPreview;
use gpui_kit::{
    AnyElement, AppContext, DragMoveEvent, ElementId, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, div,
    px,
};
use pawsh_core::TabId;
use pawsh_plugin_api::{
    CORE_CMD_DELETE_LAUNCH_CONFIG_PREFIX, CORE_CMD_MANAGE_LAUNCH_CONFIGS,
    CORE_CMD_REVOKE_WORKSPACE_TRUST_PREFIX, CORE_CMD_SAVE_LAUNCH_CONFIG, CommandId, HostAction,
    LaunchConfigService, LaunchConfigSource, WorkspaceHub,
};
use pawsh_ui::components::{
    Badge, ButtonVariant, ControlSize, IconButton, SectionHeader, Tone, TooltipView,
};
use pawsh_ui::motion::{MotionPolicy, MotionTokens, SmoothScrollExt, lerp_hsla, with_hover_motion};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ActiveSessionSummary, HostActionSink, ICON_SM, IconName, ResolvedTheme, TabSummary, WhenExt,
    WorkspaceRenderView, render_icon, render_icon_path, resolve_color_tag, resolve_tab_pill_colors,
    status_dot_color,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Renders the standalone collapsible left Tabs & Groups Tree Sidebar content.
pub fn render_tabs_sidebar(
    state: &TabsState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();

    // Map open split-pane sessions by owning TabId
    let mut panes_by_tab: HashMap<TabId, Vec<&ActiveSessionSummary>> = HashMap::new();
    for sess in view.all_sessions {
        panes_by_tab.entry(sess.tab_id).or_default().push(sess);
    }

    let tabs_by_id: HashMap<TabId, &TabSummary> = view.tabs.iter().map(|t| (t.id, t)).collect();
    let pinned_set: HashSet<TabId> = state.pinned_tabs.iter().copied().collect();
    let grouped_set: HashSet<TabId> = state.tab_group.keys().copied().collect();

    let all_collapsed = !state.groups.is_empty() && state.groups.iter().all(|g| g.collapsed);

    // Header bar
    let new_tab_sink = Rc::clone(sink);
    let new_grp_sink = Rc::clone(sink);
    let collapse_all_sink = Rc::clone(sink);
    let header_btn_box = density.desktop_toolbar_btn;

    let mut header_actions = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    if !state.groups.is_empty() {
        header_actions = header_actions.child(
            IconButton::new(
                "tabs-sb-collapse-all",
                if all_collapsed {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronUp
                },
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(header_btn_box)
            .icon_size(ICON_SM)
            .tooltip(if all_collapsed {
                view.msg(TabsKey::SidebarExpandAll)
            } else {
                view.msg(TabsKey::SidebarCollapseAll)
            })
            .motion(motion)
            .on_click(move |window, cx| {
                collapse_all_sink(
                    ACTIONS.message(TabsMessage::SetAllGroupsCollapsed(!all_collapsed)),
                    window,
                    cx,
                );
            }),
        );
    }

    header_actions = header_actions
        .child(
            IconButton::new("tabs-sb-new-group", IconName::FolderPlus, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(header_btn_box)
                .icon_size(ICON_SM)
                .tooltip(view.msg(TabsKey::SidebarNewGroup))
                .motion(motion)
                .on_click(move |window, cx| {
                    new_grp_sink(
                        ACTIONS.message(TabsMessage::CreateGroupForActiveTab),
                        window,
                        cx,
                    );
                }),
        )
        .child(
            IconButton::new("tabs-sb-new-tab", IconName::Plus, ct)
                .variant(ButtonVariant::Subtle)
                .box_size(header_btn_box)
                .icon_size(ICON_SM)
                .tooltip(view.msg(TabsKey::SidebarNewTab))
                .motion(motion)
                .on_click(move |window, cx| {
                    new_tab_sink(HostAction::OpenLocalTab, window, cx);
                }),
        );

    let top_bar = div()
        .h(ui_rem(density.sidebar_header_h))
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(density.row_pad_x))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .min_w(ui_rem(0.0))
                .child(render_icon(IconName::ListTree, 14.0, theme.accent))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.msg(TabsKey::SidebarTitle)),
                ),
        )
        .child(header_actions);

    let mut scroll = div()
        .id("tabs-sidebar-tree-scroll")
        .flex_1()
        .min_h(ui_rem(0.0))
        .w_full()
        .overflow_y_scroll()
        .py(ui_rem(density.scale_custom_pad(8.0, 4.0)))
        .flex()
        .flex_col()
        .gap(ui_rem(density.scale_custom_gap(10.0, 6.0)));

    // 1. Pinned Tabs section
    let pinned_tabs: Vec<&TabSummary> = view
        .tabs
        .iter()
        .filter(|t| pinned_set.contains(&t.id))
        .collect();
    if !pinned_tabs.is_empty() {
        let mut sec = div().flex().flex_col().gap(ui_rem(2.0)).child(
            div().px(ui_rem(density.row_pad_x)).py(ui_rem(2.0)).child(
                SectionHeader::new(view.msg(TabsKey::SidebarPinned), ct)
                    .trailing(pinned_tabs.len().to_string()),
            ),
        );
        for tab in pinned_tabs {
            let panes = panes_by_tab.get(&tab.id).map_or(&[][..], Vec::as_slice);
            sec = sec.child(render_sidebar_tab_node(
                tab, true, None, panes, state, view, theme, motion, sink,
            ));
        }
        scroll = scroll.child(sec);
    }

    // 2. Tab Groups section
    let mut rendered_any_group = false;
    let mut groups_sec = div().flex().flex_col().gap(ui_rem(4.0));
    for group in &state.groups {
        let member_ids = state.group_member_tabs(group.id, &state.known_tab_order);
        let members: Vec<&TabSummary> = member_ids
            .iter()
            .filter_map(|id| tabs_by_id.get(id).copied())
            .collect();
        if members.is_empty() {
            continue;
        }
        if !rendered_any_group {
            rendered_any_group = true;
            groups_sec = groups_sec.child(
                div().px(ui_rem(density.row_pad_x)).py(ui_rem(2.0)).child(
                    SectionHeader::new(view.msg(TabsKey::SidebarGroups), ct)
                        .trailing(state.groups.len().to_string()),
                ),
            );
        }

        let group_color =
            resolve_color_tag(Some(group.color.as_str()), theme).unwrap_or(theme.accent);
        let unread_count = state.group_unread_count(group.id);
        groups_sec = groups_sec.child(render_sidebar_group_header(
            group,
            members.len(),
            unread_count,
            group_color,
            state.drag_indicator,
            view,
            theme,
            sink,
        ));

        if !group.collapsed {
            let mut branch = div()
                .ml(ui_rem(14.0))
                .pl(ui_rem(6.0))
                .border_l_2()
                .border_color(group_color.alpha(0.55))
                .flex()
                .flex_col()
                .gap(ui_rem(2.0));
            for tab in members {
                let panes = panes_by_tab.get(&tab.id).map_or(&[][..], Vec::as_slice);
                branch = branch.child(render_sidebar_tab_node(
                    tab,
                    false,
                    Some(group_color),
                    panes,
                    state,
                    view,
                    theme,
                    motion,
                    sink,
                ));
            }
            groups_sec = groups_sec.child(branch);
        }
    }
    if rendered_any_group {
        scroll = scroll.child(groups_sec);
    }

    // 3. Ungrouped Open Tabs section
    let ungrouped_tabs: Vec<&TabSummary> = view
        .tabs
        .iter()
        .filter(|t| !pinned_set.contains(&t.id) && !grouped_set.contains(&t.id))
        .collect();
    if !ungrouped_tabs.is_empty() {
        let mut sec = div().flex().flex_col().gap(ui_rem(2.0)).child(
            div().px(ui_rem(density.row_pad_x)).py(ui_rem(2.0)).child(
                SectionHeader::new(view.msg(TabsKey::SidebarUngrouped), ct)
                    .trailing(ungrouped_tabs.len().to_string()),
            ),
        );
        for tab in ungrouped_tabs {
            let panes = panes_by_tab.get(&tab.id).map_or(&[][..], Vec::as_slice);
            sec = sec.child(render_sidebar_tab_node(
                tab, false, None, panes, state, view, theme, motion, sink,
            ));
        }
        scroll = scroll.child(sec);
    }

    // 4. Launch Configs & Project Workspaces (via decoupled Core LaunchConfigService)
    if let Some(launch_svc) = view
        .services
        .get::<Arc<dyn LaunchConfigService>>()
        .map(|b| Arc::clone(&*b))
    {
        let configs = launch_svc.list_configs();
        let save_sink = Rc::clone(sink);
        let manage_sink = Rc::clone(sink);
        let mut sec = div().flex().flex_col().gap(ui_rem(2.0)).child(
            div()
                .px(ui_rem(density.row_pad_x))
                .py(ui_rem(2.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(4.0))
                .child(
                    div().flex_1().min_w(ui_rem(0.0)).child(
                        SectionHeader::new(view.msg(TabsKey::SidebarLaunchConfigs), ct)
                            .trailing(configs.len().to_string()),
                    ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(ui_rem(2.0))
                        .child(
                            IconButton::new("tabs-sb-save-layout", IconName::Plus, ct)
                                .variant(ButtonVariant::Ghost)
                                .box_size(18.0)
                                .icon_size(11.0)
                                .tooltip(view.msg(TabsKey::SidebarSaveLayout))
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    save_sink(
                                        HostAction::InvokeCommand(CommandId::new(
                                            CORE_CMD_SAVE_LAUNCH_CONFIG,
                                        )),
                                        window,
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            IconButton::new("tabs-sb-manage-launch", IconName::Settings, ct)
                                .variant(ButtonVariant::Ghost)
                                .box_size(18.0)
                                .icon_size(11.0)
                                .tooltip(view.msg(TabsKey::SidebarManageLaunchConfigs))
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    manage_sink(
                                        HostAction::InvokeCommand(CommandId::new(
                                            CORE_CMD_MANAGE_LAUNCH_CONFIGS,
                                        )),
                                        window,
                                        cx,
                                    );
                                }),
                        ),
                ),
        );

        for (idx, cfg) in configs.iter().take(12).enumerate() {
            let run_cmd = launch_svc.launch_command_id_for(cfg);
            let run_sink = Rc::clone(sink);
            let is_repo = matches!(cfg.source, LaunchConfigSource::RepoWorkspace);
            let mut trailing = div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(ui_rem(3.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

            if is_repo {
                trailing = trailing.child(
                    Badge::new(
                        view.msg(if cfg.trusted {
                            TabsKey::SidebarLaunchConfigTrusted
                        } else {
                            TabsKey::SidebarLaunchConfigUntrusted
                        }),
                        ct,
                    )
                    .tone(if cfg.trusted {
                        Tone::Success
                    } else {
                        Tone::Warning
                    })
                    .size(ControlSize::Xs),
                );
                if cfg.trusted
                    && let Some(ref repo_root) = cfg.repo_root
                {
                    let revoke_cmd = CommandId::new(format!(
                        "{CORE_CMD_REVOKE_WORKSPACE_TRUST_PREFIX}{}",
                        repo_root.display()
                    ));
                    let revoke_sink = Rc::clone(sink);
                    trailing = trailing.child(
                        IconButton::new(("tabs-sb-lc-revoke", idx), IconName::ShieldAlert, ct)
                            .variant(ButtonVariant::Ghost)
                            .box_size(18.0)
                            .icon_size(11.0)
                            .tooltip(view.msg(TabsKey::SidebarLaunchConfigRevokeTrust))
                            .motion(motion)
                            .on_click(move |window, cx| {
                                revoke_sink(
                                    HostAction::InvokeCommand(revoke_cmd.clone()),
                                    window,
                                    cx,
                                );
                            }),
                    );
                }
            } else {
                let del_cmd = CommandId::new(format!(
                    "{CORE_CMD_DELETE_LAUNCH_CONFIG_PREFIX}{}",
                    cfg.name
                ));
                let del_sink = Rc::clone(sink);
                trailing = trailing.child(
                    IconButton::new(("tabs-sb-lc-del", idx), IconName::Trash, ct)
                        .variant(ButtonVariant::Ghost)
                        .danger_hover(true)
                        .box_size(18.0)
                        .icon_size(11.0)
                        .tooltip(view.msg(TabsKey::SidebarLaunchConfigDelete))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            del_sink(HostAction::InvokeCommand(del_cmd.clone()), window, cx);
                        }),
                );
            }

            let row = div()
                .id(("tabs-sb-lc-row", idx))
                .mx(ui_rem(6.0))
                .px(ui_rem(6.0))
                .py(ui_rem(4.0))
                .rounded(ui_rem(ct.radius_sm))
                .cursor_pointer()
                .hover(|s| s.bg(ct.control_hover))
                .tooltip(TooltipView::for_text(
                    view.msg(TabsKey::SidebarLaunchConfigRun),
                    ct,
                    motion,
                ))
                .on_click(move |_, window, cx| {
                    run_sink(HostAction::InvokeCommand(run_cmd.clone()), window, cx);
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(5.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(5.0))
                        .child(
                            render_icon(
                                if is_repo {
                                    IconName::FolderOpen
                                } else {
                                    IconName::Play
                                },
                                12.0,
                                theme.accent,
                            )
                            .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ct.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(cfg.name.clone()),
                        ),
                )
                .child(trailing);
            sec = sec.child(row);
        }
        scroll = scroll.child(sec);
    }

    div()
        .id("pawsh-tabs-tree-sidebar")
        .w_full()
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(top_bar)
        .child(scroll.smooth_scroll())
}

#[allow(
    clippy::too_many_arguments,
    reason = "sidebar group header renderer takes group, counts, color, drag indicator, view, theme, and action sink"
)]
fn render_sidebar_group_header(
    group: &TabGroup,
    count: usize,
    unread_count: usize,
    group_color: Hsla,
    drag_indicator: Option<DragDropIndicator>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let motion = view.effective_motion();
    let group_id = group.id;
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
    let hover_bg = ct.control_hover;

    let rest_bg = if is_drop_into {
        group_color.alpha(0.24)
    } else {
        gpui_kit::transparent_black()
    };
    let border_col = if is_drop_into {
        group_color
    } else {
        gpui_kit::transparent_black()
    };
    let radius_sm = ct.radius_sm;
    let text_col = ct.text;
    let text_muted = ct.text_muted;
    let accent = theme.accent;
    let is_collapsed = group.collapsed;
    let target_window_id = view.window_id;
    let drag_payload = TabDragPayload::Group {
        source_window_id: target_window_id,
        group_id,
        name: label.to_string(),
        color: group.color.clone(),
        count,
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

    let row_py = view.density().sidebar_row_py;
    let row = with_hover_motion(
        ("tabs-sb-grp-hover", group_id),
        true,
        &motion,
        move |hover_t| {
            let mut row = div()
                .id(ElementId::from(("tabs-sb-grp", group_id)))
                .mx(ui_rem(8.0))
                .px(ui_rem(7.0))
                .py(ui_rem(row_py))
                .rounded(ui_rem(radius_sm))
                .bg(lerp_hsla(rest_bg, hover_bg, hover_t))
                .border_1()
                .border_color(border_col)
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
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
                        TabDragPayload::Tab { title, .. } => (title.clone(), None),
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
                        let next = match ev.drag(cx) {
                            TabDragPayload::Tab { .. } => DragDropIndicator::IntoGroup(group_id),
                            TabDragPayload::Group {
                                group_id: dragged, ..
                            } => {
                                if *dragged == group_id {
                                    return;
                                }
                                let mid_y = f32::from(ev.bounds.origin.y)
                                    + f32::from(ev.bounds.size.height) * 0.5;
                                if f32::from(ev.event.position.y) >= mid_y {
                                    DragDropIndicator::AfterGroup(group_id)
                                } else {
                                    DragDropIndicator::BeforeGroup(group_id)
                                }
                            }
                        };
                        if drag_indicator != Some(next) {
                            drag_move_sink(
                                ACTIONS.message(TabsMessage::SetDragIndicator(Some(next))),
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
                            target_window_id,
                            target_group_id: group_id,
                            place_after,
                        }),
                        window,
                        cx,
                    );
                })
                .child(render_icon(
                    if is_collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    },
                    12.0,
                    text_muted,
                ))
                .child(
                    div()
                        .w(ui_rem(8.0))
                        .h(ui_rem(8.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(group_color),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_col)
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(10.5))
                        .text_color(text_muted)
                        .child(count.to_string()),
                );

            if unread_count > 0 && is_collapsed {
                row = row.child(
                    div()
                        .w(ui_rem(6.0))
                        .h(ui_rem(6.0))
                        .rounded_full()
                        .bg(accent),
                );
            }
            row
        },
    );

    wrap_with_vertical_drop_bars(
        row.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "sidebar tab node renderer takes tab, pin state, group color, panes, state, view, theme, motion, and sink"
)]
fn render_sidebar_tab_node(
    tab: &TabSummary,
    is_pinned: bool,
    group_color: Option<Hsla>,
    panes: &[&ActiveSessionSummary],
    state: &TabsState,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let tab_id = tab.id;
    let tab_num = tab_id.as_u64();
    let grp_name = SharedString::from(format!("tabs-sb-row-{tab_num:x}"));
    let has_unread = !tab.is_active && state.has_unread_tab(tab_id);
    let accent = resolve_color_tag(tab.color_tag.as_deref(), theme)
        .or(group_color)
        .unwrap_or(theme.accent);
    let tab_colors = resolve_tab_pill_colors(ct);
    let hover_bg = if tab.is_active {
        tab_colors.selected_hover_bg
    } else {
        tab_colors.unselected_hover_bg
    };
    let pressed_bg = tab_colors.unselected_pressed_bg;
    let row_bg = if tab.is_active {
        tab_colors.selected_bg
    } else {
        gpui_kit::transparent_black()
    };

    let select_sink = Rc::clone(sink);
    let ctx_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let pin_sink = Rc::clone(sink);
    let drag_move_sink = Rc::clone(sink);
    let drop_sink = Rc::clone(sink);
    let session_id = tab.focused_session_id;
    let drag_indicator = state.drag_indicator;
    let is_drop_before = drag_indicator == Some(DragDropIndicator::BeforeTab(tab_id));
    let is_drop_after = drag_indicator == Some(DragDropIndicator::AfterTab(tab_id));
    let target_window_id = view.window_id;
    let drag_payload = TabDragPayload::Tab {
        source_window_id: target_window_id,
        tab_id,
        title: tab.title.clone(),
        color: tab.color_tag.clone(),
        pinned: is_pinned,
    };
    let preview_bg = ct.popover_bg;
    let preview_fg = ct.text;
    let preview_border = accent.alpha(0.65);

    let icon_el = match &tab.icon_path {
        Some(path) => render_icon_path(
            path.clone(),
            13.0,
            if tab.is_active { accent } else { ct.text_muted },
        ),
        None => render_icon(
            IconName::Terminal,
            13.0,
            if tab.is_active { accent } else { ct.text_muted },
        ),
    };

    let mut action_pill = div()
        .px(ui_rem(2.0))
        .py(ui_rem(1.5))
        .rounded(ui_rem(ct.radius_sm))
        .bg(ct.popover_bg)
        .border_1()
        .border_color(ct.border_overlay)
        .shadow(ct.control_shadow())
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    action_pill = action_pill.child(
        IconButton::new(
            ("tabs-sb-pin", tab_num),
            if is_pinned {
                IconName::PinOff
            } else {
                IconName::Pin
            },
            ct,
        )
        .variant(ButtonVariant::Ghost)
        .box_size(20.0)
        .icon_size(11.0)
        .active(is_pinned)
        .tooltip(if is_pinned {
            view.msg(TabsKey::MenuUnpin)
        } else {
            view.msg(TabsKey::MenuPin)
        })
        .motion(motion)
        .on_click(move |window, cx| {
            cx.stop_propagation();
            pin_sink(
                ACTIONS.message(TabsMessage::TogglePinTab(tab_id)),
                window,
                cx,
            );
        }),
    );

    if !is_pinned {
        action_pill = action_pill.child(
            IconButton::new(("tabs-sb-close", tab_num), IconName::Close, ct)
                .variant(ButtonVariant::Ghost)
                .danger_hover(true)
                .box_size(20.0)
                .icon_size(11.0)
                .tooltip(view.msg(TabsKey::MenuClose))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    close_sink(HostAction::CloseTab(tab_id), window, cx);
                }),
        );
    }

    // Use `Visibility::Hidden` (`invisible()`) rather than `Display::None` (`hidden()`):
    // in GPUI 0.3 `Div::prepaint` skips prepainting children when `display == Display::None`,
    // whereas `Div::paint` evaluates `group_hover` after `GroupHitboxes::push` — toggling
    // `display` from `None` to `Flex` on hover causes `Drawable::paint` to panic with
    // "must call prepaint before paint".
    let actions = div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(ui_rem(4.0))
        .flex()
        .items_center()
        .invisible()
        .group_hover(grp_name.clone(), Styled::visible)
        .child(action_pill);

    let border_col = if tab.is_active {
        ct.border_subtle
    } else {
        gpui_kit::transparent_black()
    };
    let radius_sm = ct.radius_sm;
    let radius_xs = ct.radius_xs;
    let row_py = view.density().sidebar_row_py;
    let tab_color_dot = resolve_color_tag(tab.color_tag.as_deref(), theme);
    let tab_title = tab.title.clone();
    let tab_is_active = tab.is_active;
    let tab_text_col = if tab_is_active {
        tab_colors.selected_fg
    } else {
        tab_colors.unselected_fg
    };
    let tab_hover_text_col = if tab_is_active {
        tab_colors.selected_fg
    } else {
        tab_colors.unselected_hover_fg
    };
    let animated_hover = motion.enabled
        && motion.control_transitions
        && (!motion
            .scale_duration(MotionTokens::DEFAULT.hover_enter)
            .is_zero()
            || !motion
                .scale_duration(MotionTokens::DEFAULT.hover_exit)
                .is_zero());
    let unread_tip = has_unread.then(|| view.msg(TabsKey::TabUnreadTooltip));
    let unread_ct = *ct;
    let accent_col = theme.accent;
    let pane_count = panes.len();
    let pill_bg = ct.pill_bg;
    let text_muted = ct.text_muted;
    let preview_hub: Option<Arc<dyn WorkspaceHub>> = view
        .services
        .get::<Arc<dyn WorkspaceHub>>()
        .map(|outer| Arc::clone(&*outer));
    let detach_label = view.msg(TabsKey::DragBadgeNewWindow);
    let dock_label = view.msg(TabsKey::DragBadgeMoveToWindow);
    let row = with_hover_motion(
        ("tabs-sb-tab-hover", tab_num),
        !tab_is_active,
        &motion,
        move |hover_t| {
            let label_col = lerp_hsla(tab_text_col, tab_hover_text_col, hover_t);
            let mut row = div()
                .id(ElementId::from(("tabs-sb-tab", tab_num)))
                .group(grp_name)
                .relative()
                .mx(ui_rem(8.0))
                .px(ui_rem(8.0))
                .py(ui_rem(row_py))
                .rounded(ui_rem(radius_sm))
                .bg(lerp_hsla(row_bg, hover_bg, hover_t))
                .text_color(label_col)
                .border_1()
                .border_color(border_col)
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
                .cursor_pointer()
                .when(!tab_is_active && !animated_hover, |d| {
                    d.hover(move |s| s.bg(hover_bg).text_color(tab_hover_text_col))
                })
                .when(!tab_is_active, |d| {
                    d.active(move |s| s.bg(pressed_bg).text_color(tab_hover_text_col))
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                .on_click(move |_, window, cx| {
                    select_sink(HostAction::SelectTab(tab_id), window, cx);
                })
                .on_drag(drag_payload, move |payload, _, _, cx| {
                    let label = match payload {
                        TabDragPayload::Tab { title, .. } => title.clone(),
                        TabDragPayload::Group { name, .. } => name.clone(),
                    };
                    let hub = preview_hub.clone();
                    let detach = detach_label.clone();
                    let dock = dock_label.clone();
                    cx.new(|_| TabDragPreview {
                        label: SharedString::from(label),
                        accent,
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
                .on_drag_move::<TabDragPayload>(
                    move |ev: &DragMoveEvent<TabDragPayload>, window, cx| {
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
                        let mid_y =
                            f32::from(ev.bounds.origin.y) + f32::from(ev.bounds.size.height) * 0.5;
                        let next = if f32::from(ev.event.position.y) >= mid_y {
                            DragDropIndicator::AfterTab(tab_id)
                        } else {
                            DragDropIndicator::BeforeTab(tab_id)
                        };
                        if drag_indicator != Some(next) {
                            drag_move_sink(
                                ACTIONS.message(TabsMessage::SetDragIndicator(Some(next))),
                                window,
                                cx,
                            );
                        }
                    },
                )
                .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
                    let place_after =
                        matches!(drag_indicator, Some(DragDropIndicator::AfterTab(_)));
                    drop_sink(
                        ACTIONS.message(TabsMessage::DropOnTab {
                            payload: payload.clone(),
                            target_window_id,
                            target_tab_id: tab_id,
                            place_after,
                        }),
                        window,
                        cx,
                    );
                });

            if let Some(color) = tab_color_dot {
                row = row.child(
                    div()
                        .w(ui_rem(6.0))
                        .h(ui_rem(6.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(color),
                );
            }

            row = row.child(icon_el).child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(if tab_is_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .whitespace_nowrap()
                    .truncate()
                    .child(tab_title),
            );

            if let Some(tip) = unread_tip {
                row = row.child(
                    div()
                        .id(("tabs-sb-unread", tab_num))
                        .w(ui_rem(6.0))
                        .h(ui_rem(6.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(accent_col)
                        .tooltip(TooltipView::for_text(tip, &unread_ct, motion)),
                );
            }

            if pane_count > 1 {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(ui_rem(4.0))
                        .rounded(ui_rem(radius_xs))
                        .bg(pill_bg)
                        .text_size(ui_rem(10.0))
                        .text_color(text_muted)
                        .child(format!("{pane_count}×")),
                );
            }

            row.child(actions)
        },
    );

    let row = wrap_with_vertical_drop_bars(
        row.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    );

    // Single-pane tabs render as one clean leaf; split-pane tabs show nested child pane rows
    if panes.len() <= 1 {
        return row;
    }

    let pane_row_py = view.density().scale_custom_pad(3.5, 2.0);
    let mut container = div().flex().flex_col().gap(ui_rem(1.5)).child(row);
    let mut pane_list = div()
        .ml(ui_rem(22.0))
        .pl(ui_rem(6.0))
        .border_l_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(ui_rem(1.5));

    for &pane in panes {
        let pane_id = pane.pane_id;
        let pane_tab_id = pane.tab_id;
        let focus_sink = Rc::clone(sink);
        let dot = status_dot_color(&pane.connection_state, theme);
        let pane_unread = !pane.is_active
            && state.config.update_hint_style.is_enabled()
            && state.unread_sessions.contains(&pane.session_id);
        let pane_hover = ct.control_hover;

        let pane_bg = if pane.is_active {
            ct.elevated.alpha(0.75)
        } else {
            gpui_kit::transparent_black()
        };
        let pane_radius_sm = ct.radius_sm;
        let pane_icon = IconName::for_transport(&pane.transport_id);
        let pane_icon_fg = if pane.is_active {
            theme.accent
        } else {
            ct.text_muted
        };
        let pane_key = pane_id.as_u64();
        let pane_title_fg = if pane.is_active {
            ct.text
        } else {
            ct.text_muted
        };
        let pane_title = pane.title.clone();
        let pane_accent = theme.accent;

        let p_row = with_hover_motion(
            ("tabs-sb-pane-hover", pane_key),
            true,
            &motion,
            move |hover_t| {
                let mut p_row = div()
                    .id(("tabs-sb-pane", pane_key))
                    .mr(ui_rem(8.0))
                    .px(ui_rem(7.0))
                    .py(ui_rem(pane_row_py))
                    .rounded(ui_rem(pane_radius_sm))
                    .bg(lerp_hsla(pane_bg, pane_hover, hover_t))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(5.0))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        focus_sink(
                            HostAction::FocusSession {
                                tab_id: pane_tab_id,
                                pane_id,
                            },
                            window,
                            cx,
                        );
                    })
                    .child(
                        div()
                            .w(ui_rem(5.0))
                            .h(ui_rem(5.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(dot),
                    )
                    .child(render_icon(pane_icon, 11.5, pane_icon_fg))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.0))
                            .text_color(pane_title_fg)
                            .whitespace_nowrap()
                            .truncate()
                            .child(pane_title),
                    );
                if pane_unread {
                    p_row = p_row.child(
                        div()
                            .w(ui_rem(5.0))
                            .h(ui_rem(5.0))
                            .rounded_full()
                            .bg(pane_accent),
                    );
                }
                p_row
            },
        );

        pane_list = pane_list.child(p_row);
    }

    container = container.child(pane_list);
    container.into_any_element()
}

fn wrap_with_vertical_drop_bars(
    child: AnyElement,
    before: bool,
    after: bool,
    accent: Hsla,
) -> AnyElement {
    if !before && !after {
        return child;
    }
    let mut wrap = div().relative().w_full().child(child);
    if before {
        wrap = wrap.child(
            div()
                .absolute()
                .top(px(-1.5))
                .left(ui_rem(10.0))
                .right(ui_rem(10.0))
                .h(px(2.5))
                .rounded_full()
                .bg(accent),
        );
    }
    if after {
        wrap = wrap.child(
            div()
                .absolute()
                .bottom(px(-1.5))
                .left(ui_rem(10.0))
                .right(ui_rem(10.0))
                .h(px(2.5))
                .rounded_full()
                .bg(accent),
        );
    }
    wrap.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Context, Render, TestAppContext, Window, point, size};
    use pawsh_core::{
        ConnectionState, I18nRegistry, LOCAL_TRANSPORT_ID, Locale, SessionId, WindowId,
    };
    use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
    use pawsh_ui::{ActiveSessionsDisplay, host_action_sink};
    use std::time::Duration;

    struct SidebarTestView {
        state: TabsState,
        tabs: Vec<TabSummary>,
        active_tab: TabId,
        theme: Arc<ResolvedTheme>,
        motion: MotionPolicy,
        i18n: Arc<pawsh_core::I18nSnapshot>,
        commands: CommandRegistry,
        services: ServiceRegistry,
        renders: usize,
    }

    impl Render for SidebarTestView {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.renders += 1;
            #[allow(
                clippy::default_trait_access,
                reason = "test constructs default TerminalSettings without importing pawsh_config"
            )]
            let term_settings = Default::default();
            let view = WorkspaceRenderView {
                window_id: WindowId::new(),
                theme: &self.theme,
                motion: &self.motion,
                i18n: &self.i18n,
                system_tone: pawsh_core::ThemeTone::Light,
                system_accent: None,
                terminal_settings: &term_settings,
                active_sessions_display: ActiveSessionsDisplay::TopTab,
                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                tabs: &self.tabs,
                active_tab: self.active_tab,
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: window.viewport_size(),
                active_overlay: None,
                active_popover: None,
                settings_open: false,
                active_settings_tab: None,
                reduce_motion: false,
                commands: &self.commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &self.services,
            };
            let sink = host_action_sink(|_, _, _| {});
            render_tabs_sidebar(&self.state, &view, &sink)
        }
    }

    fn make_tab(id: TabId, title: &str, is_active: bool) -> TabSummary {
        TabSummary {
            id,
            title: title.to_string(),
            transport_id: LOCAL_TRANSPORT_ID.to_string(),
            icon_path: None,
            color_tag: None,
            connection_state: ConnectionState::Connected,
            pane_count: 1,
            is_active,
            focused_session_id: Some(SessionId::new()),
            has_custom_title: false,
            is_plugin_view: false,
            running_command: None,
        }
    }

    /// Regression test for GitHub issue #4:
    /// Hovering any tab row in the Tab Tree Sidebar used to panic inside GPUI 0.3 with
    /// `"must call prepaint before paint"` because `actions` combined `.hidden()` (`Display::None`)
    /// with `.group_hover(grp_name, Styled::flex)`.
    #[gpui_kit::test]
    fn hovering_sidebar_tab_rows_does_not_panic_during_paint(cx: &mut TestAppContext) {
        let t_active = TabId::new();
        let t_pinned = TabId::new();
        let t_grouped = TabId::new();
        let order = vec![t_pinned, t_grouped, t_active];

        let mut state = TabsState {
            known_tab_order: order.clone(),
            active_tab: Some(t_active),
            ..TabsState::default()
        };
        let order = state.pin_tab(t_pinned, &order);
        let (_gid, order) = state.create_group_with_tab(t_grouped, None, None, &order);
        state.known_tab_order = order;

        let tabs = vec![
            make_tab(t_pinned, "Pinned Shell", false),
            make_tab(t_grouped, "Grouped Shell", false),
            make_tab(
                t_active,
                r"管理员: C:\Windows\System32\WindowsPowerShell",
                true,
            ),
        ];

        let i18n = I18nRegistry::with_core_bundles(Locale::ZhCn).snapshot();

        let win = cx.open_window(size(px(260.0), px(420.0)), |_, _| SidebarTestView {
            state,
            tabs,
            active_tab: t_active,
            theme: ResolvedTheme::core_default(),
            motion: MotionPolicy::default(),
            i18n,
            commands: CommandRegistry::new(),
            services: ServiceRegistry::new(),
            renders: 0,
        });
        cx.run_until_parked();

        // Sweep the pointer vertically across every header, group, pinned, and ungrouped tab row,
        // forcing a full request_layout -> prepaint -> hit_test -> paint cycle at each point.
        for step in 0..=26_u16 {
            let y = 16.0 + f32::from(step) * 12.0;
            win.update(cx, |_, window, cx| {
                window.simulate_mouse_move(point(px(120.0), px(y)), cx);
                window.refresh();
            })
            .expect("sidebar window stays alive during hover sweep");
            cx.run_until_parked();
        }

        // Group the active tab (mirroring clicking the FolderPlus button) and sweep again.
        win.update(cx, |view, _window, cx| {
            let cur_order = view.state.known_tab_order.clone();
            let (_, next_order) =
                view.state
                    .create_group_with_tab(view.active_tab, None, None, &cur_order);
            view.state.known_tab_order = next_order;
            cx.notify();
        })
        .expect("grouping active tab succeeds");
        cx.run_until_parked();

        for step in 0..=26_u16 {
            let y = 16.0 + f32::from(step) * 12.0;
            win.update(cx, |_, window, cx| {
                window.simulate_mouse_move(point(px(120.0), px(y)), cx);
                window.refresh();
            })
            .expect("sidebar window stays alive after grouping active tab");
            cx.executor().advance_clock(Duration::from_millis(16));
            cx.run_until_parked();
        }

        let total_renders = win
            .read_with(cx, |view, _| view.renders)
            .expect("read render count");
        assert!(
            total_renders > 20,
            "expected sidebar view to actually render & paint across hover sweeps, got {total_renders}"
        );
    }
}
