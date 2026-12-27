//! Active session rows, plugin tab rows, and vertical drop indicators.

use super::SidebarPeerVisibility;
use super::SidebarTabDragPreview;
use super::dispatch_actions;
use super::header::render_quiet_meta_label;
use super::transport_badge_label;
use super::transport_fallback_icon;
use crate::i18n::SshKey;
use crate::latency::LatencyBadgeVariant;
use crate::latency::LatencyUiSnapshot;
use crate::latency::render_latency_badge;
use crate::session_banner::render_legacy_compat_badge;
use crate::state::SshUiMessage;
use crate::ui_plugin::ACTIONS;
use gpui_kit::AnyElement;
use gpui_kit::AppContext;
use gpui_kit::DragMoveEvent;
use gpui_kit::Hsla;
use gpui_kit::InteractiveElement;
use gpui_kit::IntoElement;
use gpui_kit::MouseButton;
use gpui_kit::ParentElement;
use gpui_kit::SharedString;
use gpui_kit::StatefulInteractiveElement;
use gpui_kit::Styled;
use gpui_kit::div;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::TabDragPayload;
use pawsh_plugin_api::TabDropIndicator;
use pawsh_plugin_api::TabOrganizationProvider;
use pawsh_plugin_api::WorkspaceHub;
use pawsh_ssh::SSH_TRANSPORT_ID;
use pawsh_ui::ActiveSessionSummary;
use pawsh_ui::HostActionSink;
use pawsh_ui::ICON_SM;
use pawsh_ui::IconName;
use pawsh_ui::ResolvedTheme;
use pawsh_ui::TabSummary;
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::components::ButtonVariant;
use pawsh_ui::components::IconButton;
use pawsh_ui::components::IconSource;
use pawsh_ui::components::ListRow;
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::render_icon;
use pawsh_ui::resolve_color_tag;
use pawsh_ui::status_dot_color;
use pawsh_ui::ui_rem;
use std::rc::Rc;
use std::sync::Arc;

#[allow(
    clippy::too_many_arguments,
    reason = "plugin tab row renderer accepts tab summary, pin/unread/indent flags, provider, drag indicator, view, theme, motion, and sink"
)]
pub(super) fn render_plugin_tab_row(
    tab: &TabSummary,
    is_pinned: bool,
    has_unread: bool,
    indented: bool,
    tab_org_provider: Option<&Arc<dyn TabOrganizationProvider>>,
    drag_indicator: Option<TabDropIndicator>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let tab_id = tab.id;
    let tab_key = tab_id.as_u64();
    let grp = SharedString::from(format!("ssh-ptab-g-{tab_key:x}"));
    let dot = resolve_color_tag(tab.color_tag.as_deref(), theme)
        .unwrap_or_else(|| status_dot_color(&tab.connection_state, theme));

    let select_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let mid_close_sink = Rc::clone(sink);

    let row_icon: IconSource = tab
        .icon_path
        .clone()
        .map_or_else(|| IconName::AppWindow.into(), IconSource::new);

    let mut row = ListRow::new(("ssh-ptab-row", tab_key), tab.title.clone(), ct)
        .icon(row_icon)
        .status_color(dot)
        .selected(tab.is_active)
        .compact(true)
        .motion(motion)
        .on_click(move |window, cx| {
            select_sink(HostAction::SelectTab(tab_id), window, cx);
        });
    if is_pinned {
        row = row.trailing(render_icon(IconName::Pin, 11.0, dot));
    }

    let mut wrapper = div()
        .id(("ssh-ptab-wrap", tab_key))
        .group(grp.clone())
        .relative()
        .mx(ui_rem(6.0))
        .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
            cx.stop_propagation();
            if !is_pinned {
                mid_close_sink(HostAction::CloseTab(tab_id), window, cx);
            }
        })
        .child(row);

    if !is_pinned {
        let action_pill = div()
            .px(ui_rem(2.0))
            .py(ui_rem(2.0))
            .rounded(ui_rem(ct.radius_sm))
            .bg(ct.popover_bg)
            .border_1()
            .border_color(ct.border_overlay)
            .shadow(ct.control_shadow())
            .flex()
            .flex_row()
            .items_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new(("ssh-ptab-close", tab_key), IconName::Close, ct)
                    .variant(ButtonVariant::Ghost)
                    .danger_hover(true)
                    .box_size(22.0)
                    .icon_size(ICON_SM)
                    .tooltip(view.msg(SshKey::TooltipCloseSession))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        close_sink(HostAction::CloseTab(tab_id), window, cx);
                    }),
            );
        wrapper = wrapper.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right(ui_rem(6.0))
                .flex()
                .items_center()
                .invisible()
                .group_hover(grp, Styled::visible)
                .child(action_pill),
        );
    }

    if has_unread {
        wrapper = wrapper.child(
            div()
                .absolute()
                .top(ui_rem(8.0))
                .left(ui_rem(if indented { 4.0 } else { 10.0 }))
                .w(ui_rem(5.0))
                .h(ui_rem(5.0))
                .rounded_full()
                .bg(theme.accent),
        );
    }

    let is_drop_before = drag_indicator == Some(TabDropIndicator::BeforeTab(tab_id));
    let is_drop_after = drag_indicator == Some(TabDropIndicator::AfterTab(tab_id));

    if let Some(provider) = tab_org_provider {
        let ctx_provider = Arc::clone(provider);
        let ctx_sink = Rc::clone(sink);
        let drag_move_provider = Arc::clone(provider);
        let drag_move_sink = Rc::clone(sink);
        let drop_provider = Arc::clone(provider);
        let drop_sink = Rc::clone(sink);
        let focused_sid = tab.focused_session_id;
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
        let preview_border = dot.alpha(0.65);
        let preview_hub: Option<Arc<dyn WorkspaceHub>> = view
            .services
            .get::<Arc<dyn WorkspaceHub>>()
            .map(|outer| Arc::clone(&*outer));
        let detach_label = SharedString::from(view.i18n.t("core.drag.badge_new_window"));
        let dock_label = SharedString::from(view.i18n.t("core.drag.badge_move_to_window"));

        wrapper = wrapper
            .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                cx.stop_propagation();
                dispatch_actions(
                    ctx_provider.open_tab_context_menu(
                        tab_id,
                        focused_sid,
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                    ),
                    &ctx_sink,
                    window,
                    cx,
                );
            })
            .on_drag(drag_payload, move |payload, _, _, cx| {
                let label = match payload {
                    TabDragPayload::Tab { title, .. } => title.clone(),
                    TabDragPayload::Group { name, .. } => name.clone(),
                };
                let hub = preview_hub.clone();
                let detach = detach_label.clone();
                let dock = dock_label.clone();
                cx.new(|_| SidebarTabDragPreview {
                    label: SharedString::from(label),
                    accent: dot,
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
    }

    wrap_with_vertical_drop_bars(
        wrapper.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "active session row renderer accepts session/tab summaries, display flags, provider, drag indicator, view, theme, motion, and sink"
)]
pub(super) fn render_active_session_row(
    item: &ActiveSessionSummary,
    tab_summary: Option<&TabSummary>,
    is_pinned: bool,
    is_multi_pane_child: bool,
    has_unread: bool,
    is_legacy: bool,
    indented: bool,
    tab_org_provider: Option<&Arc<dyn TabOrganizationProvider>>,
    drag_indicator: Option<TabDropIndicator>,
    latency_snapshot: &LatencyUiSnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let pane_key = item.pane_id.as_u64();
    let grp = SharedString::from(format!("ssh-sess-g-{pane_key:x}"));
    let is_ssh = item.transport_id == SSH_TRANSPORT_ID;
    let custom_color = if is_multi_pane_child {
        None
    } else {
        tab_summary
            .and_then(|t| t.color_tag.as_deref())
            .and_then(|tag| resolve_color_tag(Some(tag), theme))
    };
    let dot = custom_color.unwrap_or_else(|| status_dot_color(&item.connection_state, theme));

    let tab_id = item.tab_id;
    let pane_id = item.pane_id;
    let session_id = item.session_id;
    let session_title = item.title.clone();
    let focus_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let mid_close_sink = Rc::clone(sink);
    let sftp_sink = Rc::clone(sink);
    let tunnels_sink = Rc::clone(sink);
    let peers = SidebarPeerVisibility::from_view(view);
    let allow_close = is_multi_pane_child || !is_pinned;

    let mut action_pill = div()
        .px(ui_rem(2.0))
        .py(ui_rem(2.0))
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

    if is_ssh && peers.show_sftp {
        action_pill = action_pill.child(
            IconButton::new(("ssh-sess-sftp", pane_key), IconName::FolderSync, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.msg(SshKey::TooltipOpenSftp))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    sftp_sink(
                        ACTIONS.message(SshUiMessage::OpenSftpForSession {
                            session_id: Some(session_id),
                            title: format!("SFTP · {session_title}"),
                        }),
                        window,
                        cx,
                    );
                }),
        );
    }

    if is_ssh && peers.show_tunnels {
        action_pill = action_pill.child(
            IconButton::new(("ssh-sess-tunnels", pane_key), IconName::Route, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.msg(SshKey::TooltipOpenTunnels))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    tunnels_sink(
                        ACTIONS.message(SshUiMessage::OpenTunnelsView {
                            session_id: Some(session_id),
                        }),
                        window,
                        cx,
                    );
                }),
        );
    }

    if allow_close {
        action_pill = action_pill.child(
            IconButton::new(("ssh-sess-close", pane_key), IconName::Close, ct)
                .variant(ButtonVariant::Ghost)
                .danger_hover(true)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.msg(SshKey::TooltipCloseSession))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    close_sink(HostAction::ClosePane(pane_id), window, cx);
                }),
        );
    }

    let has_hover_actions = peers.has_ssh_session_hover_actions(is_ssh, allow_close);
    let row_icon: IconSource = item.icon_path.clone().map_or_else(
        || transport_fallback_icon(&item.transport_id).into(),
        IconSource::new,
    );
    let mut row = ListRow::new(("ssh-sess-row", pane_key), item.title.clone(), ct)
        .subtitle(item.subtitle.clone())
        .icon(row_icon)
        .status_color(dot)
        .selected(item.is_active)
        .compact(true)
        .motion(motion)
        .on_click(move |window, cx| {
            focus_sink(HostAction::FocusSession { tab_id, pane_id }, window, cx);
        });

    let proto_badge = transport_badge_label(&item.transport_id);
    let latency_sample = is_ssh
        .then(|| latency_snapshot.for_session(item.session_id))
        .flatten();
    let show_pin = is_pinned && !is_multi_pane_child;
    if show_pin || is_legacy || latency_sample.is_some() || proto_badge.is_some() {
        let mut trailing = div().flex().items_center().gap(ui_rem(4.0));
        if show_pin {
            trailing = trailing.child(render_icon(
                IconName::Pin,
                11.0,
                custom_color.unwrap_or(theme.accent),
            ));
        }
        if is_legacy {
            trailing = trailing.child(render_legacy_compat_badge(view));
        }
        if let Some(sample) = latency_sample {
            trailing = trailing.child(render_latency_badge(
                ("ssh-sess-rtt", pane_key),
                sample,
                LatencyBadgeVariant::Sidebar,
                view,
                motion,
                None,
            ));
        } else if let Some(badge) = proto_badge {
            trailing = trailing.child(render_quiet_meta_label(badge, false, ct));
        }
        row = row.trailing(trailing);
    }

    let mut wrapper = div()
        .id(("ssh-sess-wrap", pane_key))
        .group(grp.clone())
        .relative()
        .mx(ui_rem(6.0))
        .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
            cx.stop_propagation();
            if allow_close {
                mid_close_sink(HostAction::ClosePane(pane_id), window, cx);
            }
        })
        .child(row);

    if has_hover_actions {
        wrapper = wrapper.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right(ui_rem(6.0))
                .flex()
                .items_center()
                .invisible()
                .group_hover(grp, Styled::visible)
                .child(action_pill),
        );
    }

    if has_unread {
        wrapper = wrapper.child(
            div()
                .absolute()
                .top(ui_rem(8.0))
                .left(ui_rem(if indented { 4.0 } else { 10.0 }))
                .w(ui_rem(5.0))
                .h(ui_rem(5.0))
                .rounded_full()
                .bg(theme.accent),
        );
    }

    if let Some(provider) = tab_org_provider {
        let ctx_provider = Arc::clone(provider);
        let ctx_sink = Rc::clone(sink);
        wrapper = wrapper.on_mouse_down(MouseButton::Right, move |ev, window, cx| {
            cx.stop_propagation();
            dispatch_actions(
                ctx_provider.open_tab_context_menu(
                    tab_id,
                    Some(session_id),
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                ),
                &ctx_sink,
                window,
                cx,
            );
        });

        if !is_multi_pane_child {
            let drag_move_provider = Arc::clone(provider);
            let drag_move_sink = Rc::clone(sink);
            let drop_provider = Arc::clone(provider);
            let drop_sink = Rc::clone(sink);
            let target_window_id = view.window_id;
            let drag_payload = TabDragPayload::Tab {
                source_window_id: target_window_id,
                tab_id,
                title: tab_summary.map_or_else(|| item.title.clone(), |t| t.title.clone()),
                color: tab_summary.and_then(|t| t.color_tag.clone()),
                pinned: is_pinned,
            };
            let preview_accent = custom_color.unwrap_or(theme.accent);
            let preview_bg = ct.popover_bg;
            let preview_fg = ct.text;
            let preview_border = preview_accent.alpha(0.65);
            let preview_hub: Option<Arc<dyn WorkspaceHub>> = view
                .services
                .get::<Arc<dyn WorkspaceHub>>()
                .map(|outer| Arc::clone(&*outer));
            let detach_label = SharedString::from(view.i18n.t("core.drag.badge_new_window"));
            let dock_label = SharedString::from(view.i18n.t("core.drag.badge_move_to_window"));

            wrapper = wrapper
                .on_drag(drag_payload, move |payload, _, _, cx| {
                    let label = match payload {
                        TabDragPayload::Tab { title, .. } => title.clone(),
                        TabDragPayload::Group { name, .. } => name.clone(),
                    };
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
        }
    }

    let is_drop_before =
        !is_multi_pane_child && drag_indicator == Some(TabDropIndicator::BeforeTab(tab_id));
    let is_drop_after =
        !is_multi_pane_child && drag_indicator == Some(TabDropIndicator::AfterTab(tab_id));

    wrap_with_vertical_drop_bars(
        wrapper.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    )
}

pub(super) fn wrap_with_vertical_drop_bars(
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
                .top(ui_rem(-1.5))
                .left(ui_rem(10.0))
                .right(ui_rem(10.0))
                .h(ui_rem(2.5))
                .rounded_full()
                .bg(accent),
        );
    }
    if after {
        wrap = wrap.child(
            div()
                .absolute()
                .bottom(ui_rem(-1.5))
                .left(ui_rem(10.0))
                .right(ui_rem(10.0))
                .h(ui_rem(2.5))
                .rounded_full()
                .bg(accent),
        );
    }
    wrap.into_any_element()
}
