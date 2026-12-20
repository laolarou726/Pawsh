//! GPUI 0.3 workspace page, inline Create/Edit drawer, titlebar button, status bar segment,
//! and Preferences tab for `pawsh.ssh_tunnels`.

use crate::state::{
    TunnelDraftField, TunnelEditorDraft, TunnelFilter, TunnelModeChoice, TunnelTrafficView,
    TunnelsSharedState, TunnelsUiState, format_bytes, format_endpoint_diagram, format_rate,
};
use crate::{PLUGIN_ID, TunnelsUiMsg, VIEW_TUNNELS};
use gpui::{
    AnyElement, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{PluginId, SessionId};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{PortConflictHint, TunnelConfig, TunnelSpec, TunnelState};
use pawsh_ui::{
    HostActionSink, ICON_EMPTY, ICON_INLINE, ICON_SECTION, ICON_SM, ICON_TOOLBAR, IconName,
    ResolvedTheme, WhenExt, WorkspaceRenderView, icon_action_button, quiet_chip, quiet_icon_button,
    render_icon, rgb_to_hsla, section_divider, section_header, segmented_option, toggle_row,
};
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: TunnelsUiMsg,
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

fn open_tunnels_tab_action(view: &WorkspaceRenderView<'_>) -> HostAction {
    HostAction::OpenPluginTab {
        plugin_id: PluginId::from(PLUGIN_ID),
        view_id: VIEW_TUNNELS.to_string(),
        title: view.t("ssh_tunnels.title").into_owned(),
        icon_path: Some(IconName::Wifi.asset_path().to_string()),
        bound_session: view.active_session.map(|s| s.id),
    }
}

/// Renders the titlebar quick-access button opening the SSH Tunnels page.
pub fn render_titlebar_button(
    shared: &TunnelsSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let agg = shared.aggregate_stats();
    let active = agg.active_count;
    let open_action = open_tunnels_tab_action(view);
    let sink = Rc::clone(sink);
    let hover_bg = theme.control_hover_bg;
    let fg = if active > 0 {
        theme.accent
    } else {
        theme.text_muted
    };

    let mut btn = div()
        .id("ssh-tunnels-titlebar-btn")
        .h(px(26.0))
        .px(px(7.0))
        .rounded(px(6.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.0))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            sink(
                HostAction::OpenPluginTab {
                    plugin_id: PluginId::from(PLUGIN_ID),
                    view_id: VIEW_TUNNELS.to_string(),
                    title: match &open_action {
                        HostAction::OpenPluginTab { title, .. } => title.clone(),
                        _ => "SSH Tunnels".to_string(),
                    },
                    icon_path: Some(IconName::Wifi.asset_path().to_string()),
                    bound_session: match &open_action {
                        HostAction::OpenPluginTab { bound_session, .. } => *bound_session,
                        _ => None,
                    },
                },
                window,
                cx,
            );
        })
        .child(render_icon(IconName::Wifi, ICON_TOOLBAR, fg).flex_shrink_0());

    if active > 0 {
        btn = btn.child(
            div()
                .flex_shrink_0()
                .px(px(5.0))
                .py(px(1.0))
                .rounded_full()
                .bg(rgb_to_hsla(theme.palette.colors.success, 0.20))
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.success)
                .whitespace_nowrap()
                .child(active.to_string()),
        );
    }

    btn.into_any_element()
}

/// Renders the compact bottom status-bar indicator showing active tunnels & aggregate throughput.
pub fn render_status_segment(
    shared: &TunnelsSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let cfg = shared.config();
    if !cfg.show_status_segment {
        return None;
    }
    let agg = shared.aggregate_stats();
    if agg.active_count == 0 && agg.total_count == 0 {
        return None;
    }

    let theme = view.theme.as_ref();
    let hover_bg = theme.control_hover_bg;
    let label = if agg.active_count > 0 {
        let count_s = agg.active_count.to_string();
        let base = view.t_args("ssh_tunnels.status_bar.active", &[("count", &count_s)]);
        if agg.total_tx_bps > 0 || agg.total_rx_bps > 0 {
            format!(
                "{base} · ↑{} ↓{}",
                format_rate(agg.total_tx_bps),
                format_rate(agg.total_rx_bps)
            )
        } else {
            base
        }
    } else {
        view.t("ssh_tunnels.status_bar.idle").into_owned()
    };

    let dot_color = if agg.conflict_count > 0 {
        theme.warning
    } else if agg.active_count > 0 {
        theme.success
    } else {
        theme.text_muted
    };

    let title = view.t("ssh_tunnels.title").into_owned();
    let bound = view.active_session.map(|s| s.id);
    let sink = Rc::clone(sink);

    Some(
        div()
            .id("ssh-tunnels-status-segment")
            .h(px(20.0))
            .px(px(7.0))
            .rounded(px(5.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(5.0))
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_, window, cx| {
                sink(
                    HostAction::OpenPluginTab {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        view_id: VIEW_TUNNELS.to_string(),
                        title: title.clone(),
                        icon_path: Some(IconName::Wifi.asset_path().to_string()),
                        bound_session: bound,
                    },
                    window,
                    cx,
                );
            })
            .child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(dot_color),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if agg.active_count > 0 {
                        theme.text
                    } else {
                        theme.text_muted
                    })
                    .whitespace_nowrap()
                    .child(label),
            )
            .into_any_element(),
    )
}

/// Renders the full-tab SSH Tunnels management page (`view_id = "tunnels"`).
pub fn render_tunnels_page(
    ui: &TunnelsUiState,
    shared: &TunnelsSharedState,
    bound_session: Option<SessionId>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let cfg = shared.config();
    let agg = shared.aggregate_stats();

    // 1. Header with actions
    let mut header_actions = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(icon_action_button(
            "ssh-tunnels-new-btn",
            IconName::Plus,
            view.t("ssh_tunnels.action.new").into_owned(),
            true,
            theme,
            dispatch_msg(sink, TunnelsUiMsg::StartCreate(TunnelModeChoice::Local)),
        ))
        .child(icon_action_button(
            "ssh-tunnels-import-btn",
            IconName::Download,
            view.t("ssh_tunnels.action.import").into_owned(),
            false,
            theme,
            dispatch_msg(sink, TunnelsUiMsg::ImportSshConfig),
        ))
        .child(icon_action_button(
            "ssh-tunnels-reprobe-btn",
            IconName::RefreshCw,
            view.t("ssh_tunnels.action.reprobe").into_owned(),
            false,
            theme,
            dispatch_msg(sink, TunnelsUiMsg::ReprobeConflicts),
        ));

    if agg.active_count > 0 {
        header_actions = header_actions.child(danger_action_button(
            "ssh-tunnels-stop-all-btn",
            IconName::Close,
            view.t("ssh_tunnels.action.stop_all").into_owned(),
            theme,
            dispatch_msg(sink, TunnelsUiMsg::StopAll),
        ));
    }

    let header = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex_1()
                .min_w(px(220.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .w(px(34.0))
                        .h(px(34.0))
                        .flex_shrink_0()
                        .rounded(px(8.0))
                        .bg(theme.accent_subtle_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(render_icon(IconName::Wifi, ICON_SECTION, theme.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .truncate()
                                .child(view.t("ssh_tunnels.title").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(view.t("ssh_tunnels.subtitle").into_owned()),
                        ),
                ),
        )
        .child(header_actions);

    // 2. Summary KPI cards
    let conflict_caption = if agg.conflict_count > 0 {
        let cs = agg.conflict_count.to_string();
        Some(view.t_args("ssh_tunnels.kpi.conflicts", &[("count", &cs)]))
    } else {
        None
    };

    let kpi_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_stretch()
        .gap(px(10.0))
        .child(kpi_card(
            view.t("ssh_tunnels.kpi.active").into_owned(),
            format!("{} / {}", agg.active_count, agg.total_count),
            conflict_caption,
            if agg.active_count > 0 {
                theme.success
            } else {
                theme.text
            },
            theme,
        ))
        .child(kpi_card(
            view.t("ssh_tunnels.kpi.upload").into_owned(),
            format_rate(agg.total_tx_bps),
            Some(format_bytes(agg.total_tx_bytes)),
            theme.accent,
            theme,
        ))
        .child(kpi_card(
            view.t("ssh_tunnels.kpi.download").into_owned(),
            format_rate(agg.total_rx_bps),
            Some(format_bytes(agg.total_rx_bytes)),
            theme.success,
            theme,
        ))
        .child(kpi_card(
            view.t("ssh_tunnels.kpi.connections").into_owned(),
            agg.active_connections.to_string(),
            None,
            theme.text,
            theme,
        ));

    // 3. Mode filter tabs
    let mut filter_bar = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for f in TunnelFilter::ALL {
        let count = cfg
            .tunnels
            .iter()
            .filter(|t| {
                let tv = shared.traffic_for(&t.id);
                f.matches(&t.spec, &tv.state)
            })
            .count();
        let label = format!("{} ({count})", view.t(f.i18n_key()));
        filter_bar = filter_bar.child(quiet_chip(
            format!("ssh-tunnels-filter-{f:?}"),
            label,
            ui.filter == f,
            false,
            theme,
            dispatch_msg(sink, TunnelsUiMsg::SetFilter(f)),
        ));
    }

    // 4. Main body container
    let mut content = div()
        .w_full()
        .max_w(px(1040.0))
        .mx_auto()
        .p(px(20.0))
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(header)
        .child(kpi_row)
        .child(filter_bar);

    // Optional transient feedback banner
    if let Some(ref banner) = ui.banner {
        let accent = if banner.is_error {
            theme.palette.colors.danger
        } else {
            theme.palette.colors.accent
        };
        let fg = if banner.is_error {
            theme.danger
        } else {
            theme.accent
        };
        content = content.child(
            div()
                .w_full()
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(rgb_to_hsla(accent, 0.12))
                .border_1()
                .border_color(rgb_to_hsla(accent, 0.30))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(banner.message.clone()),
                )
                .child(div().flex_shrink_0().child(quiet_icon_button(
                    "ssh-tunnels-banner-dismiss",
                    IconName::Close,
                    ICON_SM,
                    22.0,
                    false,
                    theme,
                    dispatch_msg(sink, TunnelsUiMsg::DismissBanner),
                ))),
        );
    }

    // 5. Inline Create / Edit Drawer
    if let Some(ref draft) = ui.draft {
        content = content.child(render_editor_drawer(draft, shared, view, sink));
    }

    // 6. Tunnel cards list or empty state
    let visible_tunnels: Vec<&TunnelConfig> = cfg
        .tunnels
        .iter()
        .filter(|t| {
            let tv = shared.traffic_for(&t.id);
            ui.filter.matches(&t.spec, &tv.state)
        })
        .collect();

    if visible_tunnels.is_empty() {
        let (empty_title, empty_desc) = if cfg.tunnels.is_empty() {
            (
                view.t("ssh_tunnels.empty.title").into_owned(),
                view.t("ssh_tunnels.empty.desc").into_owned(),
            )
        } else {
            (
                view.t("ssh_tunnels.empty.filtered").into_owned(),
                String::new(),
            )
        };
        let mut empty_card = div()
            .w_full()
            .py(px(36.0))
            .px(px(24.0))
            .rounded(px(10.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.subtle_border)
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .child(render_icon(IconName::Wifi, ICON_EMPTY, theme.text_muted))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(empty_title),
            );
        if !empty_desc.is_empty() {
            empty_card = empty_card.child(
                div()
                    .max_w(px(460.0))
                    .text_size(px(12.0))
                    .text_color(theme.text_muted)
                    .child(empty_desc),
            );
        }
        if cfg.tunnels.is_empty() {
            empty_card = empty_card.child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon_action_button(
                        "ssh-tunnels-empty-new",
                        IconName::Plus,
                        view.t("ssh_tunnels.action.new").into_owned(),
                        true,
                        theme,
                        dispatch_msg(sink, TunnelsUiMsg::StartCreate(TunnelModeChoice::Local)),
                    ))
                    .child(icon_action_button(
                        "ssh-tunnels-empty-import",
                        IconName::Download,
                        view.t("ssh_tunnels.action.import").into_owned(),
                        false,
                        theme,
                        dispatch_msg(sink, TunnelsUiMsg::ImportSshConfig),
                    )),
            );
        }
        content = content.child(empty_card);
    } else {
        let mut list = div().w_full().flex().flex_col().gap(px(10.0));
        for tunnel in visible_tunnels {
            let tv = shared.traffic_for(&tunnel.id);
            list = list.child(render_tunnel_card(
                tunnel,
                &tv,
                shared,
                bound_session,
                view,
                sink,
            ));
        }
        content = content.child(list);
    }

    div()
        .id("ssh-tunnels-page-scroll")
        .size_full()
        .bg(theme.window_bg)
        .overflow_y_scroll()
        .child(content)
        .into_any_element()
}

fn kpi_card(
    label: String,
    value: String,
    caption: Option<String>,
    value_color: Hsla,
    theme: &ResolvedTheme,
) -> impl IntoElement {
    let mut card = div()
        .flex_1()
        .min_w(px(140.0))
        .px(px(14.0))
        .py(px(11.0))
        .rounded(px(9.0))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .truncate()
                .child(label),
        )
        .child(
            div()
                .text_size(px(17.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(value_color)
                .truncate()
                .child(value),
        );
    if let Some(cap) = caption {
        card = card.child(
            div()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .truncate()
                .child(cap),
        );
    }
    card
}

fn danger_action_button(
    id: impl Into<SharedString>,
    icon: IconName,
    label: impl Into<SharedString>,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let bg = rgb_to_hsla(theme.palette.colors.danger, 0.14);
    let hover_bg = rgb_to_hsla(theme.palette.colors.danger, 0.24);
    let fg = theme.danger;
    div()
        .id(id.into())
        .px(px(9.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(bg)
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.0))
        .whitespace_nowrap()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(render_icon(icon, ICON_SM, fg).flex_shrink_0())
        .child(label.into())
}

fn render_tunnel_card(
    tunnel: &TunnelConfig,
    tv: &TunnelTrafficView,
    shared: &TunnelsSharedState,
    bound_session: Option<SessionId>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> impl IntoElement {
    let theme = view.theme.as_ref();
    let tid_hash = tunnel.id.as_u64();

    let (mode_rgb, mode_fg) = match tunnel.spec {
        TunnelSpec::Local { .. } => (theme.palette.colors.accent, theme.accent),
        TunnelSpec::Remote { .. } => (theme.palette.colors.warning, theme.warning),
        TunnelSpec::Dynamic { .. } => (theme.palette.colors.success, theme.success),
    };

    let bound_port = match tv.state {
        TunnelState::Active { bound_port } => Some(bound_port),
        _ => None,
    };
    let diagram = format_endpoint_diagram(&tunnel.spec, bound_port);

    let (status_label, status_rgb, status_fg) = match &tv.state {
        TunnelState::Stopped => (
            view.t("ssh_tunnels.status.stopped").into_owned(),
            theme.palette.colors.text_muted,
            theme.text_muted,
        ),
        TunnelState::Starting => (
            view.t("ssh_tunnels.status.starting").into_owned(),
            theme.palette.colors.accent,
            theme.accent,
        ),
        TunnelState::Active { bound_port } => {
            let p = bound_port.to_string();
            (
                view.t_args("ssh_tunnels.status.active_port", &[("port", &p)]),
                theme.palette.colors.success,
                theme.success,
            )
        }
        TunnelState::Reconnecting => (
            view.t("ssh_tunnels.status.reconnecting").into_owned(),
            theme.palette.colors.warning,
            theme.warning,
        ),
        TunnelState::Error { .. } => (
            view.t("ssh_tunnels.status.error").into_owned(),
            theme.palette.colors.danger,
            theme.danger,
        ),
    };

    let host_label = shared
        .profile_display_label(&tunnel.profile_id)
        .map_or_else(
            || view.t("ssh_tunnels.badge.unassigned_host").into_owned(),
            |(l, _)| l,
        );

    let is_running = tv.state.is_running();

    // Top row: badges + title + toggle/edit/delete controls
    let mut title_meta = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(7.0))
        .child(
            div()
                .flex_shrink_0()
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .bg(rgb_to_hsla(mode_rgb, 0.16))
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(mode_fg)
                .whitespace_nowrap()
                .child(tunnel.spec.flag_label()),
        )
        .child(
            div()
                .min_w_0()
                .max_w_full()
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .truncate()
                .child(tunnel.name.clone()),
        )
        .child(
            div()
                .flex_shrink_0()
                .px(px(7.0))
                .py(px(2.0))
                .rounded_full()
                .bg(rgb_to_hsla(status_rgb, 0.15))
                .flex()
                .items_center()
                .gap(px(4.0))
                .whitespace_nowrap()
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(status_fg),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(status_fg)
                        .whitespace_nowrap()
                        .child(status_label),
                ),
        );

    if is_running {
        let mode_badge = if tv.is_standalone {
            view.t("ssh_tunnels.badge.standalone").into_owned()
        } else {
            view.t("ssh_tunnels.badge.live_session").into_owned()
        };
        title_meta = title_meta.child(
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(theme.pill_bg)
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .child(mode_badge),
        );
    }
    if tunnel.auto_start {
        title_meta = title_meta.child(
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(theme.pill_bg)
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .child(view.t("ssh_tunnels.badge.auto_start").into_owned()),
        );
    }

    let toggle_btn = if is_running {
        danger_action_button(
            format!("ssh-tunnel-toggle-{tid_hash}"),
            IconName::Close,
            view.t("ssh_tunnels.action.disable").into_owned(),
            theme,
            dispatch_msg(
                sink,
                TunnelsUiMsg::ToggleTunnel {
                    id: tunnel.id.clone(),
                    bound_session,
                },
            ),
        )
        .into_any_element()
    } else {
        icon_action_button(
            format!("ssh-tunnel-toggle-{tid_hash}"),
            IconName::Zap,
            view.t("ssh_tunnels.action.enable").into_owned(),
            true,
            theme,
            dispatch_msg(
                sink,
                TunnelsUiMsg::ToggleTunnel {
                    id: tunnel.id.clone(),
                    bound_session,
                },
            ),
        )
        .into_any_element()
    };

    let controls = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(toggle_btn)
        .child(quiet_icon_button(
            format!("ssh-tunnel-edit-{tid_hash}"),
            IconName::Edit,
            ICON_SM,
            26.0,
            false,
            theme,
            dispatch_msg(sink, TunnelsUiMsg::StartEdit(tunnel.id.clone())),
        ))
        .child(quiet_icon_button(
            format!("ssh-tunnel-del-{tid_hash}"),
            IconName::Trash,
            ICON_SM,
            26.0,
            false,
            theme,
            dispatch_msg(sink, TunnelsUiMsg::DeleteTunnel(tunnel.id.clone())),
        ));

    // Middle row: Endpoint diagram + SSH Host badge
    let endpoint_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div()
                .max_w_full()
                .min_w_0()
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(theme.control_bg)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .truncate()
                .child(diagram),
        )
        .child(
            div()
                .max_w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(5.0))
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(render_icon(IconName::Server, ICON_SM, theme.text_muted).flex_shrink_0())
                .child(div().min_w_0().truncate().child(host_label)),
        );

    // Traffic stats row
    let stats = tv.stats;
    let mut stats_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(14.0))
        .text_size(px(11.0))
        .text_color(theme.text_muted)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .whitespace_nowrap()
                .child(render_icon(IconName::ArrowUp, 12.0, theme.accent).flex_shrink_0())
                .child(format!(
                    "{}: {} ({})",
                    view.t("ssh_tunnels.stats.tx"),
                    format_bytes(stats.bytes_tx),
                    format_rate(stats.tx_bytes_per_sec)
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .whitespace_nowrap()
                .child(render_icon(IconName::ArrowDown, 12.0, theme.success).flex_shrink_0())
                .child(format!(
                    "{}: {} ({})",
                    view.t("ssh_tunnels.stats.rx"),
                    format_bytes(stats.bytes_rx),
                    format_rate(stats.rx_bytes_per_sec)
                )),
        )
        .child(div().whitespace_nowrap().child(format!(
            "{}: {} / {}",
            view.t("ssh_tunnels.stats.conns"),
            stats.active_connections,
            stats.total_connections
        )));

    if stats.failed_connections > 0 {
        stats_row = stats_row.child(div().whitespace_nowrap().text_color(theme.warning).child(
            format!(
                "{}: {}",
                view.t("ssh_tunnels.stats.failed"),
                stats.failed_connections
            ),
        ));
    }

    let mut card = div()
        .w_full()
        .p(px(14.0))
        .rounded(px(10.0))
        .bg(theme.surface)
        .border_1()
        .border_color(if tv.conflict.is_some() {
            rgb_to_hsla(theme.palette.colors.warning, 0.45)
        } else if is_running {
            rgb_to_hsla(theme.palette.colors.success, 0.35)
        } else {
            theme.subtle_border
        })
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(9.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(title_meta)
                .child(controls),
        )
        .child(endpoint_row)
        .child(stats_row);

    // Non-conflict error message banner
    if let TunnelState::Error {
        message,
        conflict: None,
    } = &tv.state
    {
        card = card.child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(rgb_to_hsla(theme.palette.colors.danger, 0.12))
                .text_size(px(11.5))
                .text_color(theme.danger)
                .child(message.clone()),
        );
    }

    // Local Port Conflict Hint banner + one-click "Switch to :NNNN" quick-fix
    if let Some(ref conflict) = tv.conflict {
        card = card.child(render_conflict_banner(
            &tunnel.id, tid_hash, conflict, view, sink,
        ));
    }

    if let Some(ref notes) = tunnel.notes
        && !notes.trim().is_empty()
    {
        card = card.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(notes.clone()),
        );
    }

    card
}

fn render_conflict_banner(
    tunnel_id: &pawsh_ssh::TunnelId,
    tid_hash: u64,
    conflict: &PortConflictHint,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> impl IntoElement {
    let theme = view.theme.as_ref();
    let warn_rgb = theme.palette.colors.warning;

    let mut row = div()
        .w_full()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .bg(rgb_to_hsla(warn_rgb, 0.13))
        .border_1()
        .border_color(rgb_to_hsla(warn_rgb, 0.35))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(7.0))
                .child(
                    render_icon(IconName::ShieldAlert, ICON_INLINE, theme.warning).flex_shrink_0(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.warning)
                                .truncate()
                                .child(view.t("ssh_tunnels.conflict.title").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text)
                                .child(conflict.detail.clone()),
                        ),
                ),
        );

    if let Some(suggested) = conflict.suggested_port {
        let port_s = suggested.to_string();
        let btn_label = view.t_args("ssh_tunnels.action.switch_port", &[("port", &port_s)]);
        row = row.child(div().flex_shrink_0().child(icon_action_button(
            format!("ssh-tunnel-fix-port-{tid_hash}-{suggested}"),
            IconName::Check,
            btn_label,
            true,
            theme,
            dispatch_msg(
                sink,
                TunnelsUiMsg::ApplySuggestedPort {
                    id: tunnel_id.clone(),
                    port: suggested,
                },
            ),
        )));
    }

    row
}

fn render_editor_drawer(
    draft: &TunnelEditorDraft,
    shared: &TunnelsSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> impl IntoElement {
    let theme = view.theme.as_ref();
    let title = if draft.editing_id.is_some() {
        view.t("ssh_tunnels.form.title_edit").into_owned()
    } else {
        view.t("ssh_tunnels.form.title_new").into_owned()
    };

    // 1. Mode segmented picker
    let mut mode_seg = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(4.0));
    for mode in TunnelModeChoice::ALL {
        mode_seg = mode_seg.child(segmented_option(
            format!("ssh-tunnel-draft-mode-{mode:?}"),
            view.t(mode.i18n_key()).into_owned(),
            None,
            draft.mode == mode,
            theme,
            dispatch_msg(sink, TunnelsUiMsg::DraftSetMode(mode)),
        ));
    }

    // 2. Host profile picker chips
    let profiles = shared.known_profiles();
    let host_picker: AnyElement = if profiles.is_empty() {
        div()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(6.0))
            .bg(theme.control_bg)
            .text_size(px(11.5))
            .text_color(theme.text_muted)
            .child(view.t("ssh_tunnels.form.no_hosts").into_owned())
            .into_any_element()
    } else {
        let mut chips = div()
            .id("ssh-tunnel-draft-hosts")
            .w_full()
            .max_h(px(120.0))
            .overflow_y_scroll()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.0));
        for profile in &profiles {
            let selected = draft.profile_id.as_ref() == Some(&profile.id);
            let live = shared.has_live_session_for_profile(&profile.id);
            let label = if live {
                format!(
                    "● {} ({})",
                    profile.display_name(),
                    profile.display_address()
                )
            } else {
                format!("{} ({})", profile.display_name(), profile.display_address())
            };
            chips = chips.child(quiet_chip(
                format!("ssh-tunnel-draft-host-{}", profile.id.as_u64()),
                label,
                selected,
                false,
                theme,
                dispatch_msg(sink, TunnelsUiMsg::DraftSelectProfile(profile.id.clone())),
            ));
        }
        chips.into_any_element()
    };

    // 3. Mode-adapted bind/target fields
    let (bind_host_key, bind_port_key, target_host_key, target_port_key) = match draft.mode {
        TunnelModeChoice::Local => (
            "ssh_tunnels.form.bind_host",
            "ssh_tunnels.form.local_port",
            "ssh_tunnels.form.target_host",
            "ssh_tunnels.form.target_port",
        ),
        TunnelModeChoice::Remote => (
            "ssh_tunnels.form.remote_bind_host",
            "ssh_tunnels.form.remote_port",
            "ssh_tunnels.form.local_target_host",
            "ssh_tunnels.form.local_target_port",
        ),
        TunnelModeChoice::Dynamic => (
            "ssh_tunnels.form.bind_host",
            "ssh_tunnels.form.local_port",
            "",
            "",
        ),
    };

    let mut form_fields = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(render_text_input(
            "ssh-tunnel-draft-name",
            view.t("ssh_tunnels.form.name").into_owned(),
            &draft.name,
            &view.t("ssh_tunnels.form.name_placeholder"),
            draft.focused_field == Some(TunnelDraftField::Name),
            theme,
            dispatch_msg(sink, TunnelsUiMsg::DraftFocusField(TunnelDraftField::Name)),
        ))
        .child(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(10.0))
                .child(div().flex_1().min_w_0().child(render_text_input(
                    "ssh-tunnel-draft-bind-host",
                    view.t(bind_host_key).into_owned(),
                    &draft.bind_host,
                    "127.0.0.1",
                    draft.focused_field == Some(TunnelDraftField::BindHost),
                    theme,
                    dispatch_msg(
                        sink,
                        TunnelsUiMsg::DraftFocusField(TunnelDraftField::BindHost),
                    ),
                )))
                .child(div().w(px(140.0)).flex_shrink_0().child(render_text_input(
                    "ssh-tunnel-draft-local-port",
                    view.t(bind_port_key).into_owned(),
                    &draft.local_port,
                    "5432",
                    draft.focused_field == Some(TunnelDraftField::LocalPort),
                    theme,
                    dispatch_msg(
                        sink,
                        TunnelsUiMsg::DraftFocusField(TunnelDraftField::LocalPort),
                    ),
                ))),
        );

    if draft.mode != TunnelModeChoice::Dynamic {
        form_fields = form_fields.child(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(10.0))
                .child(div().flex_1().min_w_0().child(render_text_input(
                    "ssh-tunnel-draft-target-host",
                    view.t(target_host_key).into_owned(),
                    &draft.target_host,
                    "127.0.0.1",
                    draft.focused_field == Some(TunnelDraftField::TargetHost),
                    theme,
                    dispatch_msg(
                        sink,
                        TunnelsUiMsg::DraftFocusField(TunnelDraftField::TargetHost),
                    ),
                )))
                .child(div().w(px(140.0)).flex_shrink_0().child(render_text_input(
                    "ssh-tunnel-draft-target-port",
                    view.t(target_port_key).into_owned(),
                    &draft.target_port,
                    "5432",
                    draft.focused_field == Some(TunnelDraftField::TargetPort),
                    theme,
                    dispatch_msg(
                        sink,
                        TunnelsUiMsg::DraftFocusField(TunnelDraftField::TargetPort),
                    ),
                ))),
        );
    }

    form_fields = form_fields.child(render_text_input(
        "ssh-tunnel-draft-notes",
        view.t("ssh_tunnels.form.notes").into_owned(),
        &draft.notes,
        "",
        draft.focused_field == Some(TunnelDraftField::Notes),
        theme,
        dispatch_msg(sink, TunnelsUiMsg::DraftFocusField(TunnelDraftField::Notes)),
    ));

    let mut drawer = div()
        .w_full()
        .p(px(16.0))
        .rounded(px(10.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(theme.elevated_border)
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .truncate()
                        .child(title),
                )
                .child(div().flex_shrink_0().child(quiet_icon_button(
                    "ssh-tunnel-draft-close",
                    IconName::Close,
                    ICON_SM,
                    24.0,
                    false,
                    theme,
                    dispatch_msg(sink, TunnelsUiMsg::CancelDraft),
                ))),
        )
        .child(section_header(
            view.t("ssh_tunnels.form.mode").into_owned(),
            None,
            theme,
        ))
        .child(mode_seg)
        .child(section_header(
            view.t("ssh_tunnels.form.host_profile").into_owned(),
            None,
            theme,
        ))
        .child(host_picker)
        .child(form_fields)
        .child(toggle_row(
            "ssh-tunnel-draft-autostart",
            view.t("ssh_tunnels.form.auto_start").into_owned(),
            view.t("ssh_tunnels.form.auto_start_desc").into_owned(),
            draft.auto_start,
            theme,
            dispatch_msg(sink, TunnelsUiMsg::DraftToggleAutoStart),
        ));

    if let Some(ref err_key) = draft.validation_error {
        drawer = drawer.child(
            div()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(rgb_to_hsla(theme.palette.colors.danger, 0.14))
                .text_size(px(11.5))
                .text_color(theme.danger)
                .child(view.t(err_key).into_owned()),
        );
    }

    drawer.child(
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .child(icon_action_button(
                "ssh-tunnel-draft-cancel",
                IconName::Close,
                view.t("ssh_tunnels.action.cancel").into_owned(),
                false,
                theme,
                dispatch_msg(sink, TunnelsUiMsg::CancelDraft),
            ))
            .child(icon_action_button(
                "ssh-tunnel-draft-save",
                IconName::Check,
                view.t("ssh_tunnels.action.save").into_owned(),
                true,
                theme,
                dispatch_msg(sink, TunnelsUiMsg::SaveDraft),
            )),
    )
}

fn render_text_input(
    id: impl Into<SharedString>,
    label: String,
    value: &str,
    placeholder: &str,
    focused: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let display = if value.is_empty() && !focused {
        placeholder.to_string()
    } else if focused {
        format!("{value}|")
    } else {
        value.to_string()
    };
    let text_color = if value.is_empty() && !focused {
        theme.text_muted
    } else {
        theme.text
    };

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .truncate()
                .child(label),
        )
        .child(
            div()
                .id(id.into())
                .w_full()
                .h(px(30.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .bg(theme.control_bg)
                .border_1()
                .border_color(if focused {
                    theme.focus_ring
                } else {
                    theme.subtle_border
                })
                .overflow_hidden()
                .flex()
                .items_center()
                .cursor_text()
                .text_size(px(12.0))
                .text_color(text_color)
                .when(focused, |d| d.bg(theme.control_active_bg))
                .on_click(move |_, window, cx| on_click(window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(display),
                ),
        )
}

/// Renders the Preferences -> `SSH Tunnels` tab.
pub fn render_settings_tab(
    shared: &TunnelsSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let cfg = shared.config();

    let mut refresh_chips = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for (ms, label) in [
        (500u64, "0.5s"),
        (1_000, "1s"),
        (2_000, "2s"),
        (5_000, "5s"),
    ] {
        refresh_chips = refresh_chips.child(quiet_chip(
            format!("ssh-tunnels-interval-{ms}"),
            label,
            cfg.stats_interval_ms == ms,
            false,
            theme,
            dispatch_msg(sink, TunnelsUiMsg::SetStatsIntervalMs(ms)),
        ));
    }

    let title = view.t("ssh_tunnels.title").into_owned();
    let bound = view.active_session.map(|s| s.id);
    let open_sink = Rc::clone(sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(section_header(
            view.t("ssh_tunnels.settings.section_behavior").into_owned(),
            None,
            theme,
        ))
        .child(toggle_row(
            "ssh-tunnels-set-autostart",
            view.t("ssh_tunnels.settings.auto_start_title").into_owned(),
            view.t("ssh_tunnels.settings.auto_start_desc").into_owned(),
            cfg.auto_start_on_session_connect,
            theme,
            dispatch_msg(
                sink,
                TunnelsUiMsg::SetAutoStartOnConnect(!cfg.auto_start_on_session_connect),
            ),
        ))
        .child(toggle_row(
            "ssh-tunnels-set-conflict",
            view.t("ssh_tunnels.settings.conflict_title").into_owned(),
            view.t("ssh_tunnels.settings.conflict_desc").into_owned(),
            cfg.proactive_conflict_probe,
            theme,
            dispatch_msg(
                sink,
                TunnelsUiMsg::SetProactiveConflictProbe(!cfg.proactive_conflict_probe),
            ),
        ))
        .child(toggle_row(
            "ssh-tunnels-set-status-bar",
            view.t("ssh_tunnels.settings.status_bar_title").into_owned(),
            view.t("ssh_tunnels.settings.status_bar_desc").into_owned(),
            cfg.show_status_segment,
            theme,
            dispatch_msg(
                sink,
                TunnelsUiMsg::SetShowStatusSegment(!cfg.show_status_segment),
            ),
        ))
        .child(section_divider(theme))
        .child(section_header(
            view.t("ssh_tunnels.settings.refresh_title").into_owned(),
            None,
            theme,
        ))
        .child(refresh_chips)
        .child(section_divider(theme))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(icon_action_button(
                    "ssh-tunnels-settings-open-page",
                    IconName::Wifi,
                    view.t("ssh_tunnels.action.open_page").into_owned(),
                    true,
                    theme,
                    move |window, cx| {
                        open_sink(
                            HostAction::OpenPluginTab {
                                plugin_id: PluginId::from(PLUGIN_ID),
                                view_id: VIEW_TUNNELS.to_string(),
                                title: title.clone(),
                                icon_path: Some(IconName::Wifi.asset_path().to_string()),
                                bound_session: bound,
                            },
                            window,
                            cx,
                        );
                    },
                ))
                .child(icon_action_button(
                    "ssh-tunnels-settings-import",
                    IconName::Download,
                    view.t("ssh_tunnels.action.import").into_owned(),
                    false,
                    theme,
                    dispatch_msg(sink, TunnelsUiMsg::ImportSshConfig),
                )),
        )
        .into_any_element()
}
