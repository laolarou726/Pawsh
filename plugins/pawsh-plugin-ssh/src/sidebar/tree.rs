//! Active Sessions tree presentation, group headers, and tab branches.

use super::SidebarTabDragPreview;
use super::SshSidebarRenderCtx;
use super::dispatch_actions;
use super::sessions::render_active_session_row;
use super::sessions::render_plugin_tab_row;
use super::sessions::wrap_with_vertical_drop_bars;
use gpui_kit::AnyElement;
use gpui_kit::AppContext;
use gpui_kit::DragMoveEvent;
use gpui_kit::FontWeight;
use gpui_kit::Hsla;
use gpui_kit::InteractiveElement;
use gpui_kit::IntoElement;
use gpui_kit::MouseButton;
use gpui_kit::ParentElement;
use gpui_kit::SharedString;
use gpui_kit::StatefulInteractiveElement;
use gpui_kit::Styled;
use gpui_kit::div;
use pawsh_core::TabId;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::TabDragPayload;
use pawsh_plugin_api::TabDropIndicator;
use pawsh_plugin_api::TabGroupSnapshot;
use pawsh_plugin_api::TabOrgSnapshot;
use pawsh_plugin_api::TabOrganizationProvider;
use pawsh_ssh::SSH_TRANSPORT_ID;
use pawsh_ssh::SshProfile;
use pawsh_ui::ActiveSessionSummary;
use pawsh_ui::IconName;
use pawsh_ui::TabSummary;
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::motion::lerp_hsla;
use pawsh_ui::motion::with_hover_motion;
use pawsh_ui::render_icon;
use pawsh_ui::resolve_color_tag;
use pawsh_ui::ui_rem;
use std::collections::HashMap;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

/// Flattened item in the Active Sessions tree section for virtualized sidebar rendering.
pub(super) enum ActiveSessionTreeRow {
    PinnedHeader(SharedString),
    GroupHeader {
        group: TabGroupSnapshot,
        count: usize,
        has_unread: bool,
    },
    TabBranch {
        tab_id: TabId,
        tab_summary: Option<TabSummary>,
        items: Vec<(ActiveSessionSummary, bool, bool)>,
        is_pinned: bool,
        tab_unread: bool,
        group_rail_color: Option<Hsla>,
    },
}

pub(super) fn flatten_active_sessions_tree(
    filtered_sessions: &[&ActiveSessionSummary],
    filtered_plugin_tabs: &[&TabSummary],
    tabs_by_id: &HashMap<TabId, &TabSummary>,
    legacy_sessions: &HashSet<pawsh_core::SessionId>,
    org: &TabOrgSnapshot,
    view: &WorkspaceRenderView<'_>,
) -> Vec<ActiveSessionTreeRow> {
    let theme = view.theme.as_ref();
    let mut sessions_by_tab: HashMap<TabId, Vec<&ActiveSessionSummary>> = HashMap::new();
    for &sess in filtered_sessions {
        sessions_by_tab.entry(sess.tab_id).or_default().push(sess);
    }
    let plugin_tabs_by_id: HashMap<TabId, &TabSummary> =
        filtered_plugin_tabs.iter().map(|&t| (t.id, t)).collect();
    let has_tab_content =
        |id: TabId| sessions_by_tab.contains_key(&id) || plugin_tabs_by_id.contains_key(&id);

    let unread_tabs: HashSet<TabId> = org.unread_tabs.iter().copied().collect();
    let unread_sessions: HashSet<_> = org.unread_sessions.iter().copied().collect();
    let pinned_set: HashSet<TabId> = org.pinned_tabs.iter().copied().collect();
    let mut grouped_tabs: HashSet<TabId> = HashSet::new();
    for g in &org.groups {
        grouped_tabs.extend(g.tab_ids.iter().copied());
    }

    let make_branch =
        |tab_id: TabId, is_pinned: bool, group_rail_color: Option<Hsla>| -> ActiveSessionTreeRow {
            let items = sessions_by_tab
                .get(&tab_id)
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .map(|&s| {
                    (
                        s.clone(),
                        unread_sessions.contains(&s.session_id),
                        is_active_session_legacy(s.session_id, legacy_sessions, view),
                    )
                })
                .collect();
            let tab_summary = tabs_by_id
                .get(&tab_id)
                .copied()
                .or_else(|| plugin_tabs_by_id.get(&tab_id).copied())
                .cloned();
            ActiveSessionTreeRow::TabBranch {
                tab_id,
                tab_summary,
                items,
                is_pinned,
                tab_unread: unread_tabs.contains(&tab_id),
                group_rail_color,
            }
        };

    let mut out = Vec::new();

    // 1. Pinned tabs section
    let pinned_tabs: Vec<TabId> = view
        .tabs
        .iter()
        .map(|t| t.id)
        .filter(|&id| pinned_set.contains(&id) && has_tab_content(id))
        .collect();
    if !pinned_tabs.is_empty() {
        out.push(ActiveSessionTreeRow::PinnedHeader(
            view.tr("tabs.sidebar.pinned"),
        ));
        for tab_id in pinned_tabs {
            out.push(make_branch(tab_id, true, None));
        }
    }

    // 2. Tab groups
    for group in &org.groups {
        let member_tabs: Vec<TabId> = group
            .tab_ids
            .iter()
            .copied()
            .filter(|&id| !pinned_set.contains(&id) && has_tab_content(id))
            .collect();
        if member_tabs.is_empty() {
            continue;
        }
        let group_has_unread = member_tabs.iter().any(|id| unread_tabs.contains(id));
        out.push(ActiveSessionTreeRow::GroupHeader {
            group: group.clone(),
            count: member_tabs.len(),
            has_unread: group_has_unread,
        });
        if !group.collapsed {
            let group_color =
                resolve_color_tag(Some(group.color.as_str()), theme).unwrap_or(theme.accent);
            for tab_id in member_tabs {
                out.push(make_branch(tab_id, false, Some(group_color)));
            }
        }
    }

    // 3. Ungrouped tabs (including any synthetic sessions whose tab_id isn't in `view.tabs`)
    let mut emitted_tabs: HashSet<TabId> = pinned_set;
    emitted_tabs.extend(grouped_tabs);

    let mut ungrouped_tabs: Vec<TabId> = view
        .tabs
        .iter()
        .map(|t| t.id)
        .filter(|&id| !emitted_tabs.contains(&id) && has_tab_content(id))
        .collect();
    for &id in &ungrouped_tabs {
        emitted_tabs.insert(id);
    }
    for &sess in filtered_sessions {
        if emitted_tabs.insert(sess.tab_id) {
            ungrouped_tabs.push(sess.tab_id);
        }
    }

    for tab_id in ungrouped_tabs {
        out.push(make_branch(tab_id, false, None));
    }

    out
}

pub(super) fn render_active_session_tree_row(
    row: &ActiveSessionTreeRow,
    ctx: &SshSidebarRenderCtx,
) -> AnyElement {
    let theme = ctx.theme.as_ref();
    let ct = &theme.components;
    let Some(provider) = ctx.tab_org_provider.as_ref() else {
        return div().into_any_element();
    };
    match row {
        ActiveSessionTreeRow::PinnedHeader(label) => div()
            .px(ui_rem(14.0))
            .pt(ui_rem(2.0))
            .pb(ui_rem(2.0))
            .flex()
            .items_center()
            .gap(ui_rem(5.0))
            .child(render_icon(IconName::Pin, 11.0, theme.accent))
            .child(
                div()
                    .text_size(ui_rem(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ct.text_muted)
                    .child(label.clone()),
            )
            .into_any_element(),
        ActiveSessionTreeRow::GroupHeader {
            group,
            count,
            has_unread,
        } => div()
            .w_full()
            .pb(ui_rem(2.0))
            .child(render_ssh_tree_group_header(
                group,
                *count,
                *has_unread,
                provider,
                ctx,
            ))
            .into_any_element(),
        ActiveSessionTreeRow::TabBranch {
            tab_id,
            tab_summary,
            items,
            is_pinned,
            tab_unread,
            group_rail_color,
        } => {
            let branch = render_tree_tab_branch(
                *tab_id,
                tab_summary.as_ref(),
                items,
                *is_pinned,
                *tab_unread,
                group_rail_color.is_some(),
                provider,
                ctx,
            );
            if let Some(group_color) = group_rail_color {
                div()
                    .w_full()
                    .pl(ui_rem(14.0))
                    .child(
                        div()
                            .w_full()
                            .pl(ui_rem(6.0))
                            .py(ui_rem(1.0))
                            .border_l_2()
                            .border_color(group_color.alpha(0.55))
                            .child(branch),
                    )
                    .into_any_element()
            } else {
                div()
                    .w_full()
                    .pb(ui_rem(2.0))
                    .child(branch)
                    .into_any_element()
            }
        }
    }
}

pub(super) fn is_active_session_legacy(
    session_id: pawsh_core::SessionId,
    legacy_sessions: &HashSet<pawsh_core::SessionId>,
    view: &WorkspaceRenderView<'_>,
) -> bool {
    if legacy_sessions.contains(&session_id) {
        return true;
    }
    if let Some(active) = view.active_session
        && active.id == session_id
        && active.target.transport_id == SSH_TRANSPORT_ID
        && SshProfile::from_session_target(&active.target).is_ok_and(|p| p.legacy_compatibility)
    {
        return true;
    }
    if let Some(reg) = view.services.get::<pawsh_ssh::SshSessionRegistry>()
        && reg
            .get(session_id)
            .is_some_and(|live| live.profile().legacy_compatibility)
    {
        return true;
    }
    false
}

fn render_ssh_tree_group_header(
    group: &TabGroupSnapshot,
    count: usize,
    has_unread: bool,
    provider: &Arc<dyn TabOrganizationProvider>,
    ctx: &SshSidebarRenderCtx,
) -> AnyElement {
    let theme = ctx.theme.as_ref();
    let motion = ctx.motion;
    let sink = &ctx.sink;
    let drag_indicator = ctx.drag_indicator;
    let ct = &theme.components;
    let color = resolve_color_tag(Some(group.color.as_str()), theme).unwrap_or(theme.accent);
    let group_id = group.id;
    let is_drop_into = drag_indicator == Some(TabDropIndicator::IntoGroup(group_id));
    let is_drop_before = drag_indicator == Some(TabDropIndicator::BeforeGroup(group_id));
    let is_drop_after = drag_indicator == Some(TabDropIndicator::AfterGroup(group_id));

    let toggle_provider = Arc::clone(provider);
    let toggle_sink = Rc::clone(sink);
    let ctx_provider = Arc::clone(provider);
    let ctx_sink = Rc::clone(sink);
    let drag_move_provider = Arc::clone(provider);
    let drag_move_sink = Rc::clone(sink);
    let drop_provider = Arc::clone(provider);
    let drop_sink = Rc::clone(sink);

    let hover_bg = ct.control_hover;
    let rest_bg = if is_drop_into {
        color.alpha(0.24)
    } else {
        gpui_kit::transparent_black()
    };
    let border_col = if is_drop_into {
        color
    } else {
        gpui_kit::transparent_black()
    };
    let chevron = if group.collapsed {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };
    let label = if group.name.trim().is_empty() {
        format!("Group {}", group.id)
    } else {
        group.name.clone()
    };
    let radius_sm = ct.radius_sm;
    let text_color = ct.text;
    let text_muted = ct.text_muted;
    let accent = theme.accent;
    let is_collapsed = group.collapsed;
    let target_window_id = ctx.window_id;
    let drag_payload = TabDragPayload::Group {
        source_window_id: target_window_id,
        group_id,
        name: label.clone(),
        color: group.color.clone(),
        count,
    };
    let preview_bg = ct.popover_bg;
    let preview_fg = ct.text;
    let preview_border = color.alpha(0.65);
    let preview_hub = ctx.preview_hub.clone();
    let detach_label = SharedString::from(ctx.i18n.t("core.drag.badge_new_window"));
    let dock_label = SharedString::from(ctx.i18n.t("core.drag.badge_move_to_window"));

    let row_py = ctx.sidebar_row_py;
    let row = with_hover_motion(
        ("ssh-sess-tree-grp-hover", group_id),
        true,
        &motion,
        move |hover_t| {
            let mut row = div()
                .id(("ssh-sess-tree-grp", group_id))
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
                    dispatch_actions(
                        ctx_provider.open_group_context_menu(
                            group_id,
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                        ),
                        &ctx_sink,
                        window,
                        cx,
                    );
                })
                .on_click(move |_, window, cx| {
                    toggle_provider.toggle_group_collapsed(group_id);
                    toggle_sink(HostAction::NotifyPluginUi, window, cx);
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
                    cx.new(|_| SidebarTabDragPreview {
                        label: SharedString::from(name),
                        accent: color,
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
                            TabDragPayload::Tab { .. } => TabDropIndicator::IntoGroup(group_id),
                            TabDragPayload::Group {
                                group_id: dragged, ..
                            } => {
                                if *dragged == group_id {
                                    return;
                                }
                                let mid_y = f32::from(ev.bounds.origin.y)
                                    + f32::from(ev.bounds.size.height) * 0.5;
                                if f32::from(ev.event.position.y) >= mid_y {
                                    TabDropIndicator::AfterGroup(group_id)
                                } else {
                                    TabDropIndicator::BeforeGroup(group_id)
                                }
                            }
                            TabDragPayload::Pane { .. } => {
                                let mid_y = f32::from(ev.bounds.origin.y)
                                    + f32::from(ev.bounds.size.height) * 0.5;
                                if f32::from(ev.event.position.y) >= mid_y {
                                    TabDropIndicator::AfterGroup(group_id)
                                } else {
                                    TabDropIndicator::BeforeGroup(group_id)
                                }
                            }
                        };
                        if drag_indicator != Some(next) {
                            dispatch_actions(
                                drag_move_provider.set_drag_indicator(Some(next)),
                                &drag_move_sink,
                                window,
                                cx,
                            );
                        }
                    },
                )
                .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
                    let place_after =
                        matches!(drag_indicator, Some(TabDropIndicator::AfterGroup(_)));
                    dispatch_actions(
                        drop_provider.drop_on_group(
                            payload.clone(),
                            target_window_id,
                            group_id,
                            place_after,
                        ),
                        &drop_sink,
                        window,
                        cx,
                    );
                })
                .child(render_icon(chevron, 12.0, text_muted))
                .child(
                    div()
                        .w(ui_rem(8.0))
                        .h(ui_rem(8.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(color),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_color)
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .text_color(text_muted)
                        .child(count.to_string()),
                );

            if has_unread && is_collapsed {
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
    reason = "tab tree branch renderer accepts tab metadata, sessions, pin/unread/indent flags, provider, and owned render context"
)]
fn render_tree_tab_branch(
    tab_id: TabId,
    tab_summary: Option<&TabSummary>,
    items: &[(ActiveSessionSummary, bool, bool)],
    is_pinned: bool,
    tab_unread: bool,
    indented: bool,
    provider: &Arc<dyn TabOrganizationProvider>,
    ctx: &SshSidebarRenderCtx,
) -> AnyElement {
    let theme = ctx.theme.as_ref();
    let motion = ctx.motion;
    let sink = &ctx.sink;
    let drag_indicator = ctx.drag_indicator;
    let ct = &theme.components;
    if items.is_empty() {
        if let Some(tab) = tab_summary {
            return render_plugin_tab_row(tab, is_pinned, tab_unread, indented, ctx);
        }
        return div().into_any_element();
    }

    if items.len() == 1 {
        let (ref item, sess_unread, is_legacy) = items[0];
        let has_unread = tab_unread || sess_unread;
        return render_active_session_row(
            item,
            tab_summary,
            is_pinned,
            false,
            has_unread,
            is_legacy,
            indented,
            ctx,
        );
    }

    // Multi-pane tab: render parent tab node with right-click menu, drag-and-drop, and
    // indented split-pane leaf rows
    let tab_title = tab_summary.map_or_else(|| items[0].0.title.clone(), |t| t.title.clone());
    let focused_session_id = tab_summary
        .and_then(|t| t.focused_session_id)
        .or_else(|| items.first().map(|(s, _, _)| s.session_id));
    let tab_color_tag = tab_summary.and_then(|t| t.color_tag.clone());
    let custom_color = resolve_color_tag(tab_color_tag.as_deref(), theme);
    let is_active_tab = ctx.active_tab == tab_id;
    let is_drop_before = drag_indicator == Some(TabDropIndicator::BeforeTab(tab_id));
    let is_drop_after = drag_indicator == Some(TabDropIndicator::AfterTab(tab_id));

    let select_sink = Rc::clone(sink);
    let mid_close_sink = Rc::clone(sink);
    let ctx_provider = Arc::clone(provider);
    let ctx_sink = Rc::clone(sink);
    let drag_move_provider = Arc::clone(provider);
    let drag_move_sink = Rc::clone(sink);
    let drop_provider = Arc::clone(provider);
    let drop_sink = Rc::clone(sink);
    let hover_bg = ct.control_hover;

    let tab_title_fg = if is_active_tab {
        ct.text
    } else {
        ct.text_muted
    };
    let tab_icon_fg = if is_active_tab {
        custom_color.unwrap_or(theme.accent)
    } else {
        ct.text_muted
    };
    let radius_sm = ct.radius_sm;
    let tab_key = tab_id.as_u64();
    let target_window_id = ctx.window_id;
    let drag_payload = TabDragPayload::Tab {
        source_window_id: target_window_id,
        tab_id,
        title: tab_title.clone(),
        color: tab_color_tag,
        pinned: is_pinned,
    };
    let preview_accent = custom_color.unwrap_or(theme.accent);
    let preview_bg = ct.popover_bg;
    let preview_fg = ct.text;
    let preview_border = preview_accent.alpha(0.65);
    let preview_hub = ctx.preview_hub.clone();
    let detach_label = SharedString::from(ctx.i18n.t("core.drag.badge_new_window"));
    let dock_label = SharedString::from(ctx.i18n.t("core.drag.badge_move_to_window"));

    let count_text = format!("{}×", items.len());
    let text_muted = ct.text_muted;
    let accent = theme.accent;
    let row_py = ctx.sidebar_row_py;
    let header_row = with_hover_motion(
        ("ssh-sess-tree-tab-hover", tab_key),
        true,
        &motion,
        move |hover_t| {
            let mut row = div()
                .id(("ssh-sess-tree-tab", tab_key))
                .mx(ui_rem(8.0))
                .px(ui_rem(7.0))
                .py(ui_rem(row_py))
                .rounded(ui_rem(radius_sm))
                .bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(5.0))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                    cx.stop_propagation();
                    if !is_pinned {
                        mid_close_sink(HostAction::CloseTab(tab_id), window, cx);
                    }
                })
                .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                    cx.stop_propagation();
                    dispatch_actions(
                        ctx_provider.open_tab_context_menu(
                            tab_id,
                            focused_session_id,
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                        ),
                        &ctx_sink,
                        window,
                        cx,
                    );
                })
                .on_click(move |_, window, cx| {
                    select_sink(HostAction::SelectTab(tab_id), window, cx);
                })
                .on_drag(drag_payload, move |payload, _, _, cx| {
                    let label = payload.display_label().to_string();
                    let hub = preview_hub.clone();
                    let detach = detach_label.clone();
                    let dock = dock_label.clone();
                    cx.new(|_| SidebarTabDragPreview {
                        label: SharedString::from(label),
                        accent: preview_accent,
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
                            TabDropIndicator::AfterTab(tab_id)
                        } else {
                            TabDropIndicator::BeforeTab(tab_id)
                        };
                        if drag_indicator != Some(next) {
                            dispatch_actions(
                                drag_move_provider.set_drag_indicator(Some(next)),
                                &drag_move_sink,
                                window,
                                cx,
                            );
                        }
                    },
                )
                .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
                    let place_after = matches!(drag_indicator, Some(TabDropIndicator::AfterTab(_)));
                    dispatch_actions(
                        drop_provider.drop_on_tab(
                            payload.clone(),
                            target_window_id,
                            tab_id,
                            place_after,
                        ),
                        &drop_sink,
                        window,
                        cx,
                    );
                });

            if let Some(color) = custom_color {
                row = row.child(
                    div()
                        .w(ui_rem(6.0))
                        .h(ui_rem(6.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(color),
                );
            }
            row = row
                .child(render_icon(IconName::SplitHorizontal, 12.0, tab_icon_fg))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.5))
                        .font_weight(if is_active_tab {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(tab_title_fg)
                        .truncate()
                        .child(tab_title),
                );
            if is_pinned {
                row = row.child(render_icon(IconName::Pin, 10.5, preview_accent));
            }
            row = row.child(
                div()
                    .text_size(ui_rem(10.0))
                    .text_color(text_muted)
                    .child(count_text),
            );
            if tab_unread {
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

    let header = wrap_with_vertical_drop_bars(
        header_row.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    );

    let mut container = div().flex().flex_col().gap(ui_rem(1.0)).child(header);
    let mut panes = div()
        .ml(ui_rem(14.0))
        .pl(ui_rem(4.0))
        .border_l_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(ui_rem(1.0));
    for (item, has_unread, is_legacy) in items {
        panes = panes.child(render_active_session_row(
            item,
            tab_summary,
            is_pinned,
            true,
            *has_unread,
            *is_legacy,
            true,
            ctx,
        ));
    }
    container = container.child(panes);
    container.into_any_element()
}
