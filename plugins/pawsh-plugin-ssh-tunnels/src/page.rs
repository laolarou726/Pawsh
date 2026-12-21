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
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, CardRow, Chip, Divider, DrawerContainer,
    DrawerDock, EmptyState, IconButton, SectionHeader, SegmentedControl, SegmentedItem, StatusDot,
    TextInput, ToggleRow, TooltipView,
};
use pawsh_ui::motion::{
    MotionChannel, MotionPolicy, MotionTokens, SmoothScrollExt, SpringPreset, lerp_hsla,
    with_hover_motion, with_motion_value,
};
use pawsh_ui::{
    ControlSize, HostActionSink, ICON_SECTION, ICON_SM, ICON_TOOLBAR, IconName, ResolvedTheme,
    TextEditState, Tone, WorkspaceRenderView, render_icon,
};
use std::rc::Rc;

#[inline]
const fn platform_mono_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "monospace"
    }
}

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
    let motion = view.effective_motion();
    let agg = shared.aggregate_stats();
    let active = agg.active_count;
    let tab_active = view
        .tabs
        .iter()
        .any(|tab| tab.is_active && tab.transport_id == PLUGIN_ID);
    let open_action = open_tunnels_tab_action(view);
    let sink = Rc::clone(sink);
    let rest_bg = if tab_active {
        theme.accent_subtle_bg
    } else {
        gpui::transparent_black()
    };
    let hover_bg = if tab_active {
        theme.components.accent_subtle_hover()
    } else {
        theme.control_hover_bg
    };
    let active_bg = if tab_active {
        theme.components.accent_subtle_pressed()
    } else {
        theme.control_active_bg
    };
    let fg = if tab_active || active > 0 {
        theme.accent
    } else {
        theme.text_muted
    };

    let tip = view.t("ssh_tunnels.title").into_owned();
    let comp_copy = theme.components;
    with_hover_motion(
        "ssh-tunnels-titlebar-hover",
        true,
        &motion,
        move |hover_t| {
            let mut btn = div()
                .id("ssh-tunnels-titlebar-btn")
                .h(px(26.0))
                .px(px(7.0))
                .rounded(px(6.0))
                .bg(lerp_hsla(rest_bg, hover_bg, hover_t))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.0))
                .whitespace_nowrap()
                .cursor_pointer()
                .active(move |s| s.bg(active_bg))
                .tooltip(TooltipView::for_text(tip, &comp_copy, motion))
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
                    Badge::new(active.to_string(), &comp_copy)
                        .tone(Tone::Success)
                        .size(ControlSize::Xs),
                );
            }

            btn
        },
    )
    .into_any_element()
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
    let motion = view.effective_motion();
    let hover_bg = theme.control_hover_bg;
    let active_bg = theme.control_active_bg;
    let base_label = if agg.active_count > 0 {
        let count_s = agg.active_count.to_string();
        view.t_args("ssh_tunnels.status_bar.active", &[("count", &count_s)])
    } else {
        view.t("ssh_tunnels.status_bar.idle").into_owned()
    };
    let rate_label =
        (agg.active_count > 0 && (agg.total_tx_bps > 0 || agg.total_rx_bps > 0)).then(|| {
            format!(
                "↑{} ↓{}",
                format_rate(agg.total_tx_bps),
                format_rate(agg.total_rx_bps)
            )
        });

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

    let tip = view.t("ssh_tunnels.action.open_page").into_owned();
    let comp_copy = theme.components;
    let text_fg = theme.text;
    let muted_fg = theme.text_muted;
    let is_pulsing = agg.active_count > 0 && agg.conflict_count == 0;
    let has_active = agg.active_count > 0;

    Some(
        with_hover_motion("ssh-tunnels-status-hover", true, &motion, move |hover_t| {
            let mut seg = div()
                .id("ssh-tunnels-status-segment")
                .h(px(22.0))
                .px(px(7.0))
                .rounded(px(5.0))
                .bg(lerp_hsla(gpui::transparent_black(), hover_bg, hover_t))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.0))
                .whitespace_nowrap()
                .cursor_pointer()
                .active(move |s| s.bg(active_bg))
                .tooltip(TooltipView::for_text(tip, &comp_copy, motion))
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
                    StatusDot::new(dot_color)
                        .size(6.0)
                        .pulsing("ssh-tunnels-status-bar-dot", is_pulsing)
                        .motion(motion),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if has_active { text_fg } else { muted_fg })
                        .whitespace_nowrap()
                        .child(base_label),
                );

            if let Some(rates) = rate_label {
                seg = seg.child(
                    div()
                        .font_family(platform_mono_font())
                        .text_size(px(10.5))
                        .text_color(muted_fg)
                        .whitespace_nowrap()
                        .child(format!("· {rates}")),
                );
            }

            seg
        })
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
    let ct = &theme.components;
    let motion = view.effective_motion();
    let cfg = shared.config();
    let agg = shared.aggregate_stats();
    let drawer_open = ui.draft.is_some();
    let viewport_w = f32::from(view.viewport_size.width);
    let drawer_w = if viewport_w.is_finite() && viewport_w > 520.0 {
        410.0f32.min((viewport_w * 0.45).max(320.0))
    } else if viewport_w.is_finite() && viewport_w > 0.0 {
        (viewport_w - 32.0).clamp(260.0, 380.0)
    } else {
        380.0
    };
    let effective_page_w = if viewport_w.is_finite() && viewport_w > 0.0 {
        (viewport_w - if drawer_open { drawer_w } else { 0.0 }).max(240.0)
    } else {
        960.0
    };

    // 1. Header with actions
    let mut header_actions = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(
            Button::new(
                "ssh-tunnels-new-btn",
                view.t("ssh_tunnels.action.new").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::Plus)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                TunnelsUiMsg::StartCreate(TunnelModeChoice::Local),
            )),
        )
        .child(
            Button::new(
                "ssh-tunnels-import-btn",
                view.t("ssh_tunnels.action.import").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Download)
            .motion(motion)
            .on_click(dispatch_msg(sink, TunnelsUiMsg::ImportSshConfig)),
        )
        .child(
            Button::new(
                "ssh-tunnels-reprobe-btn",
                view.t("ssh_tunnels.action.reprobe").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::RefreshCw)
            .motion(motion)
            .on_click(dispatch_msg(sink, TunnelsUiMsg::ReprobeConflicts)),
        );

    if agg.active_count > 0 {
        header_actions = header_actions.child(
            Button::new(
                "ssh-tunnels-stop-all-btn",
                view.t("ssh_tunnels.action.stop_all").into_owned(),
                ct,
            )
            .variant(ButtonVariant::DangerOutline)
            .size(ControlSize::Sm)
            .icon(IconName::Close)
            .motion(motion)
            .on_click(dispatch_msg(sink, TunnelsUiMsg::StopAll)),
        );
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
                                .min_w_0()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .truncate()
                                .child(view.t("ssh_tunnels.title").into_owned()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(11.5))
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(view.t("ssh_tunnels.subtitle").into_owned()),
                        ),
                ),
        )
        .child(header_actions);

    // 2. Summary KPI cards (equal-height `CardRow`, adapting 4-col -> 2x2 on narrow viewports)
    let conflict_caption = if agg.conflict_count > 0 {
        let cs = agg.conflict_count.to_string();
        Some((
            view.t_args("ssh_tunnels.kpi.conflicts", &[("count", &cs)]),
            theme.warning,
        ))
    } else {
        None
    };

    let card_active = kpi_card(
        view.t("ssh_tunnels.kpi.active").into_owned(),
        format!("{} / {}", agg.active_count, agg.total_count),
        conflict_caption,
        if agg.active_count > 0 {
            theme.success
        } else {
            theme.text
        },
        theme,
        motion,
    );
    let card_upload = kpi_card(
        view.t("ssh_tunnels.kpi.upload").into_owned(),
        format_rate(agg.total_tx_bps),
        Some((format_bytes(agg.total_tx_bytes), theme.text_muted)),
        theme.accent,
        theme,
        motion,
    );
    let card_download = kpi_card(
        view.t("ssh_tunnels.kpi.download").into_owned(),
        format_rate(agg.total_rx_bps),
        Some((format_bytes(agg.total_rx_bytes), theme.text_muted)),
        theme.success,
        theme,
        motion,
    );
    let card_conns = kpi_card(
        view.t("ssh_tunnels.kpi.connections").into_owned(),
        agg.active_connections.to_string(),
        None,
        theme.text,
        theme,
        motion,
    );

    let kpi_section: AnyElement = if effective_page_w < 680.0 {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                CardRow::new()
                    .gap(10.0)
                    .child(card_active)
                    .child(card_conns),
            )
            .child(
                CardRow::new()
                    .gap(10.0)
                    .child(card_upload)
                    .child(card_download),
            )
            .into_any_element()
    } else {
        CardRow::new()
            .gap(10.0)
            .child(card_active)
            .child(card_upload)
            .child(card_download)
            .child(card_conns)
            .into_any_element()
    };

    // 3. Mode filter switcher (`SegmentedControl` inside scroll-safe strip so labels never squish)
    let filter_items: Vec<SegmentedItem> = TunnelFilter::ALL
        .iter()
        .map(|&f| {
            let count = cfg
                .tunnels
                .iter()
                .filter(|t| {
                    let tv = shared.traffic_for(&t.id);
                    f.matches(&t.spec, &tv.state)
                })
                .count();
            SegmentedItem::new(format!("{} ({count})", view.t(f.i18n_key())))
        })
        .collect();
    let active_filter_idx = TunnelFilter::ALL
        .iter()
        .position(|&f| f == ui.filter)
        .unwrap_or(0);
    let sink_filter = Rc::clone(sink);
    let filter_bar = div()
        .id("ssh-tunnels-filter-scroll")
        .w_full()
        .min_w_0()
        .overflow_x_scroll()
        .flex()
        .items_center()
        .child(
            SegmentedControl::new(
                "ssh-tunnels-filter-seg",
                filter_items,
                active_filter_idx,
                ct,
            )
            .size(ControlSize::Sm)
            .full_width(false)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(&f) = TunnelFilter::ALL.get(idx) {
                    sink_filter(
                        HostAction::plugin_message(PLUGIN_ID, TunnelsUiMsg::SetFilter(f)),
                        window,
                        cx,
                    );
                }
            }),
        )
        .smooth_scroll();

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
        .child(kpi_section)
        .child(filter_bar);

    // Optional transient feedback banner
    if let Some(ref banner) = ui.banner {
        content = content.child(
            Banner::new("ssh-tunnels-feedback-banner", banner.message.clone(), ct)
                .tone(if banner.is_error {
                    Tone::Danger
                } else {
                    Tone::Accent
                })
                .icon(if banner.is_error {
                    IconName::ShieldAlert
                } else {
                    IconName::Check
                })
                .dismiss(
                    IconName::Close,
                    dispatch_msg(sink, TunnelsUiMsg::DismissBanner),
                )
                .motion(motion),
        );
    }

    // 5. Tunnel cards list or empty state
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
        let mut empty_state = EmptyState::new(empty_title, ct)
            .icon(IconName::Wifi)
            .motion(motion);
        if !empty_desc.is_empty() {
            empty_state = empty_state.description(empty_desc);
        }

        let mut empty_card = Card::new(ct)
            .padding(16.0)
            .motion(motion)
            .child(empty_state);
        if cfg.tunnels.is_empty() {
            empty_card = empty_card.child(
                div()
                    .w_full()
                    .pb(px(8.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .child(
                        Button::new(
                            "ssh-tunnels-empty-new",
                            view.t("ssh_tunnels.action.new").into_owned(),
                            ct,
                        )
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .icon(IconName::Plus)
                        .motion(motion)
                        .on_click(dispatch_msg(
                            sink,
                            TunnelsUiMsg::StartCreate(TunnelModeChoice::Local),
                        )),
                    )
                    .child(
                        Button::new(
                            "ssh-tunnels-empty-import",
                            view.t("ssh_tunnels.action.import").into_owned(),
                            ct,
                        )
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .icon(IconName::Download)
                        .motion(motion)
                        .on_click(dispatch_msg(sink, TunnelsUiMsg::ImportSshConfig)),
                    ),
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

    // 6. Animated right-docked Create / Edit Drawer (`DrawerContainer` + retargetable motion)
    let rendered_draft = ui.draft.as_ref().or(ui.closing_draft.as_ref());
    let drawer_content = rendered_draft.map(|draft| {
        render_editor_drawer(draft, drawer_open, shared, view, sink).into_any_element()
    });
    let ct_copy = *ct;
    let editor_drawer = with_motion_value(
        "ssh-tunnels-editor-drawer-motion",
        div().h_full().flex_shrink_0(),
        if drawer_open { 1.0 } else { 0.0 },
        &motion,
        SpringPreset::Smooth,
        MotionTokens::DEFAULT.panel,
        move |wrap, progress| {
            if let Some(body) = drawer_content
                && progress > 0.001
            {
                wrap.child(
                    DrawerContainer::new(DrawerDock::Right, drawer_w, progress, &ct_copy)
                        .shadowed(true)
                        .motion(motion)
                        .child(body),
                )
            } else {
                wrap
            }
        },
    )
    .channel(MotionChannel::Panel);

    div()
        .size_full()
        .flex()
        .flex_row()
        .items_stretch()
        .overflow_hidden()
        .child(
            div()
                .id("ssh-tunnels-page-scroll")
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .bg(theme.window_bg)
                .overflow_y_scroll()
                .child(content)
                .smooth_scroll(),
        )
        .child(editor_drawer)
        .into_any_element()
}

fn kpi_card(
    label: String,
    value: String,
    caption: Option<(String, Hsla)>,
    value_color: Hsla,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
) -> impl IntoElement {
    let mut inner = div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .min_w_0()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .truncate()
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .font_family(platform_mono_font())
                .text_size(px(16.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(value_color)
                .truncate()
                .child(value),
        );
    if let Some((cap, cap_color)) = caption {
        inner = inner.child(
            div()
                .min_w_0()
                .font_family(platform_mono_font())
                .text_size(px(10.5))
                .text_color(cap_color)
                .truncate()
                .child(cap),
        );
    }
    Card::new(&theme.components)
        .fill_height(true)
        .padding(12.0)
        .motion(motion)
        .child(inner)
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
    let ct = &theme.components;
    let motion = view.effective_motion();
    let tid_hash = tunnel.id.as_u64();

    let mode_tone = match tunnel.spec {
        TunnelSpec::Local { .. } => Tone::Accent,
        TunnelSpec::Remote { .. } => Tone::Warning,
        TunnelSpec::Dynamic { .. } => Tone::Success,
    };

    let bound_port = match tv.state {
        TunnelState::Active { bound_port } => Some(bound_port),
        _ => None,
    };
    let diagram = format_endpoint_diagram(&tunnel.spec, bound_port);

    let (status_label, status_tone, status_fg, pulsing) = match &tv.state {
        TunnelState::Stopped => (
            view.t("ssh_tunnels.status.stopped").into_owned(),
            Tone::Neutral,
            theme.text_muted,
            false,
        ),
        TunnelState::Starting => (
            view.t("ssh_tunnels.status.starting").into_owned(),
            Tone::Accent,
            theme.accent,
            true,
        ),
        TunnelState::Active { bound_port } => {
            let p = bound_port.to_string();
            (
                view.t_args("ssh_tunnels.status.active_port", &[("port", &p)]),
                Tone::Success,
                theme.success,
                false,
            )
        }
        TunnelState::Reconnecting => (
            view.t("ssh_tunnels.status.reconnecting").into_owned(),
            Tone::Warning,
            theme.warning,
            true,
        ),
        TunnelState::Error { .. } => (
            view.t("ssh_tunnels.status.error").into_owned(),
            Tone::Danger,
            theme.danger,
            false,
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
            Badge::new(tunnel.spec.flag_label(), ct)
                .tone(mode_tone)
                .size(ControlSize::Sm),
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
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    StatusDot::new(status_fg)
                        .size(6.0)
                        .pulsing(("ssh-tunnel-dot", tid_hash), pulsing)
                        .motion(motion),
                )
                .child(
                    Badge::new(status_label, ct)
                        .tone(status_tone)
                        .size(ControlSize::Xs),
                ),
        );

    if is_running {
        let mode_badge = if tv.is_standalone {
            view.t("ssh_tunnels.badge.standalone").into_owned()
        } else {
            view.t("ssh_tunnels.badge.live_session").into_owned()
        };
        title_meta = title_meta.child(
            Badge::new(mode_badge, ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    }
    if tunnel.auto_start {
        title_meta = title_meta.child(
            Badge::new(view.t("ssh_tunnels.badge.auto_start").into_owned(), ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    }

    let toggle_btn = if is_running {
        Button::new(
            format!("ssh-tunnel-toggle-{tid_hash}"),
            view.t("ssh_tunnels.action.disable").into_owned(),
            ct,
        )
        .variant(ButtonVariant::DangerOutline)
        .size(ControlSize::Sm)
        .icon(IconName::Close)
        .motion(motion)
        .on_click(dispatch_msg(
            sink,
            TunnelsUiMsg::ToggleTunnel {
                id: tunnel.id.clone(),
                bound_session,
            },
        ))
    } else {
        Button::new(
            format!("ssh-tunnel-toggle-{tid_hash}"),
            view.t("ssh_tunnels.action.enable").into_owned(),
            ct,
        )
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Sm)
        .icon(IconName::Zap)
        .motion(motion)
        .on_click(dispatch_msg(
            sink,
            TunnelsUiMsg::ToggleTunnel {
                id: tunnel.id.clone(),
                bound_session,
            },
        ))
    };

    let controls = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(toggle_btn)
        .child(
            IconButton::new(format!("ssh-tunnel-edit-{tid_hash}"), IconName::Edit, ct)
                .box_size(26.0)
                .icon_size(ICON_SM)
                .tooltip(view.t("ssh_tunnels.action.edit").into_owned())
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    TunnelsUiMsg::StartEdit(tunnel.id.clone()),
                )),
        )
        .child(
            IconButton::new(format!("ssh-tunnel-del-{tid_hash}"), IconName::Trash, ct)
                .box_size(26.0)
                .icon_size(ICON_SM)
                .danger_hover(true)
                .tooltip(view.t("ssh_tunnels.action.delete").into_owned())
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    TunnelsUiMsg::DeleteTunnel(tunnel.id.clone()),
                )),
        );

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
                .rounded(px(ct.radius_sm))
                .bg(theme.control_bg)
                .border_1()
                .border_color(ct.border_subtle)
                .font_family(platform_mono_font())
                .text_size(px(11.5))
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
        .font_family(platform_mono_font())
        .text_size(px(10.5))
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

    let mut inner = div()
        .w_full()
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
        inner = inner.child(
            Banner::new(("ssh-tunnel-err", tid_hash), message.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::ShieldAlert)
                .motion(motion),
        );
    }

    // Local Port Conflict Hint banner + one-click "Switch to :NNNN" quick-fix
    if let Some(ref conflict) = tv.conflict {
        inner = inner.child(render_conflict_banner(
            &tunnel.id, tid_hash, conflict, view, sink,
        ));
    }

    if let Some(ref notes) = tunnel.notes
        && !notes.trim().is_empty()
    {
        inner = inner.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(notes.clone()),
        );
    }

    Card::new(ct).padding(14.0).motion(motion).child(inner)
}

fn render_conflict_banner(
    tunnel_id: &pawsh_ssh::TunnelId,
    tid_hash: u64,
    conflict: &PortConflictHint,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> impl IntoElement {
    let ct = &view.theme.components;
    let mut banner = Banner::new(
        ("ssh-tunnel-conflict", tid_hash),
        conflict.detail.clone(),
        ct,
    )
    .title(view.t("ssh_tunnels.conflict.title").into_owned())
    .tone(Tone::Warning)
    .icon(IconName::ShieldAlert)
    .motion(view.effective_motion());

    if let Some(suggested) = conflict.suggested_port {
        let port_s = suggested.to_string();
        let btn_label = view.t_args("ssh_tunnels.action.switch_port", &[("port", &port_s)]);
        banner = banner.action(
            btn_label,
            dispatch_msg(
                sink,
                TunnelsUiMsg::ApplySuggestedPort {
                    id: tunnel_id.clone(),
                    port: suggested,
                },
            ),
        );
    }

    banner
}

fn render_editor_drawer(
    draft: &TunnelEditorDraft,
    interactive: bool,
    shared: &TunnelsSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> impl IntoElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let invalid_field = draft.invalid_field();
    let title = if draft.editing_id.is_some() {
        view.t("ssh_tunnels.form.title_edit").into_owned()
    } else {
        view.t("ssh_tunnels.form.title_new").into_owned()
    };

    // 1. Mode segmented picker (`SegmentedControl`)
    let mode_items: Vec<SegmentedItem> = TunnelModeChoice::ALL
        .iter()
        .map(|&mode| {
            SegmentedItem::new(view.t(mode.i18n_key()).into_owned()).disabled(!interactive)
        })
        .collect();
    let active_mode_idx = TunnelModeChoice::ALL
        .iter()
        .position(|&m| m == draft.mode)
        .unwrap_or(0);
    let sink_mode = Rc::clone(sink);
    let mode_seg =
        SegmentedControl::new("ssh-tunnel-draft-mode-seg", mode_items, active_mode_idx, ct)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(&mode) = TunnelModeChoice::ALL.get(idx) {
                    sink_mode(
                        HostAction::plugin_message(PLUGIN_ID, TunnelsUiMsg::DraftSetMode(mode)),
                        window,
                        cx,
                    );
                }
            });

    // 2. Host profile picker chips
    let profiles = shared.known_profiles();
    let host_picker: AnyElement = if profiles.is_empty() {
        Banner::new(
            "ssh-tunnel-draft-no-hosts",
            view.t("ssh_tunnels.form.no_hosts").into_owned(),
            ct,
        )
        .tone(Tone::Neutral)
        .motion(motion)
        .into_any_element()
    } else {
        let mut chips = div()
            .id("ssh-tunnel-draft-hosts")
            .w_full()
            .min_h_0()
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
            chips = chips.child(
                Chip::new(
                    format!("ssh-tunnel-draft-host-{}", profile.id.as_u64()),
                    label.clone(),
                    ct,
                )
                .size(ControlSize::Xs)
                .active(selected)
                .bordered(true)
                .max_width(340.0)
                .tooltip(label)
                .disabled(!interactive)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    TunnelsUiMsg::DraftSelectProfile(profile.id.clone()),
                )),
            );
        }
        chips.smooth_scroll().into_any_element()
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
            TunnelDraftField::Name,
            view.t("ssh_tunnels.form.name").into_owned(),
            &draft.name,
            &view.t("ssh_tunnels.form.name_placeholder"),
            interactive && draft.focused_field == Some(TunnelDraftField::Name),
            !interactive,
            invalid_field == Some(TunnelDraftField::Name),
            theme,
            motion,
            sink,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .items_end()
                .gap(px(10.0))
                .child(div().flex_1().min_w_0().child(render_text_input(
                    "ssh-tunnel-draft-bind-host",
                    TunnelDraftField::BindHost,
                    view.t(bind_host_key).into_owned(),
                    &draft.bind_host,
                    "127.0.0.1",
                    interactive && draft.focused_field == Some(TunnelDraftField::BindHost),
                    !interactive,
                    invalid_field == Some(TunnelDraftField::BindHost),
                    theme,
                    motion,
                    sink,
                )))
                .child(div().w(px(142.0)).flex_shrink_0().child(render_text_input(
                    "ssh-tunnel-draft-local-port",
                    TunnelDraftField::LocalPort,
                    view.t(bind_port_key).into_owned(),
                    &draft.local_port,
                    "5432",
                    interactive && draft.focused_field == Some(TunnelDraftField::LocalPort),
                    !interactive,
                    invalid_field == Some(TunnelDraftField::LocalPort),
                    theme,
                    motion,
                    sink,
                ))),
        );

    if draft.mode != TunnelModeChoice::Dynamic {
        form_fields = form_fields.child(
            div()
                .w_full()
                .flex()
                .items_end()
                .gap(px(10.0))
                .child(div().flex_1().min_w_0().child(render_text_input(
                    "ssh-tunnel-draft-target-host",
                    TunnelDraftField::TargetHost,
                    view.t(target_host_key).into_owned(),
                    &draft.target_host,
                    "127.0.0.1",
                    interactive && draft.focused_field == Some(TunnelDraftField::TargetHost),
                    !interactive,
                    invalid_field == Some(TunnelDraftField::TargetHost),
                    theme,
                    motion,
                    sink,
                )))
                .child(div().w(px(142.0)).flex_shrink_0().child(render_text_input(
                    "ssh-tunnel-draft-target-port",
                    TunnelDraftField::TargetPort,
                    view.t(target_port_key).into_owned(),
                    &draft.target_port,
                    "5432",
                    interactive && draft.focused_field == Some(TunnelDraftField::TargetPort),
                    !interactive,
                    invalid_field == Some(TunnelDraftField::TargetPort),
                    theme,
                    motion,
                    sink,
                ))),
        );
    }

    form_fields = form_fields.child(render_text_input(
        "ssh-tunnel-draft-notes",
        TunnelDraftField::Notes,
        view.t("ssh_tunnels.form.notes").into_owned(),
        &draft.notes,
        "",
        interactive && draft.focused_field == Some(TunnelDraftField::Notes),
        !interactive,
        invalid_field == Some(TunnelDraftField::Notes),
        theme,
        motion,
        sink,
    ));

    let body = div()
        .id("ssh-tunnel-draft-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .px(px(16.0))
        .py(px(14.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(SectionHeader::new(
            view.t("ssh_tunnels.form.mode").into_owned(),
            ct,
        ))
        .child(mode_seg)
        .child(SectionHeader::new(
            view.t("ssh_tunnels.form.host_profile").into_owned(),
            ct,
        ))
        .child(host_picker)
        .child(form_fields)
        .child(
            ToggleRow::new(
                "ssh-tunnel-draft-autostart",
                view.t("ssh_tunnels.form.auto_start").into_owned(),
                draft.auto_start,
                ct,
            )
            .subtitle(view.t("ssh_tunnels.form.auto_start_desc").into_owned())
            .disabled(!interactive)
            .motion(motion)
            .on_toggle(dispatch_msg(sink, TunnelsUiMsg::DraftToggleAutoStart)),
        );

    let validation_banner = draft.validation_error.as_ref().map(|err_key| {
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .pt(px(8.0))
            .child(
                Banner::new("ssh-tunnel-draft-err", view.t(err_key).into_owned(), ct)
                    .tone(Tone::Danger)
                    .icon(IconName::ShieldAlert)
                    .motion(motion),
            )
    });

    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(px(16.0))
        .py(px(12.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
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
        .child(
            IconButton::new("ssh-tunnel-draft-close", IconName::Close, ct)
                .box_size(24.0)
                .icon_size(ICON_SM)
                .disabled(!interactive)
                .tooltip(view.t("ssh_tunnels.tooltip.close").into_owned())
                .motion(motion)
                .on_click(dispatch_msg(sink, TunnelsUiMsg::CancelDraft)),
        );

    let footer = div()
        .w_full()
        .flex_shrink_0()
        .px(px(16.0))
        .py(px(12.0))
        .border_t_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .child(
            Button::new(
                "ssh-tunnel-draft-cancel",
                view.t("ssh_tunnels.action.cancel").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Close)
            .disabled(!interactive)
            .motion(motion)
            .on_click(dispatch_msg(sink, TunnelsUiMsg::CancelDraft)),
        )
        .child(
            Button::new(
                "ssh-tunnel-draft-save",
                view.t("ssh_tunnels.action.save").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::Check)
            .disabled(!interactive)
            .motion(motion)
            .on_click(dispatch_msg(sink, TunnelsUiMsg::SaveDraft)),
        );

    let mut drawer_root = div()
        .size_full()
        .bg(theme.elevated)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header)
        .child(body.smooth_scroll());
    if let Some(banner) = validation_banner {
        drawer_root = drawer_root.child(banner);
    }
    drawer_root.child(footer)
}

#[allow(clippy::too_many_arguments)]
fn render_text_input(
    id: impl Into<SharedString>,
    field: TunnelDraftField,
    label: String,
    state: &TextEditState,
    placeholder: &str,
    focused: bool,
    disabled: bool,
    invalid: bool,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> impl IntoElement {
    let sel_sink = Rc::clone(sink);
    let mut input = TextInput::from_state(id.into(), state, &theme.components)
        .focused(focused)
        .disabled(disabled)
        .invalid(invalid)
        .size(ControlSize::Sm)
        .motion(motion)
        .on_focus(dispatch_msg(sink, TunnelsUiMsg::DraftFocusField(field)))
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    TunnelsUiMsg::DraftSetSelection {
                        field,
                        anchor,
                        cursor,
                    },
                ),
                window,
                cx,
            );
        });
    if !placeholder.is_empty() {
        input = input.placeholder(placeholder.to_string());
    }

    let label_color = if invalid {
        theme.danger
    } else if focused {
        theme.accent
    } else {
        theme.text_muted
    };

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .min_w_0()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(label_color)
                .whitespace_nowrap()
                .truncate()
                .child(label),
        )
        .child(input)
}

/// Renders the Preferences -> `SSH Tunnels` tab.
pub fn render_settings_tab(
    shared: &TunnelsSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let cfg = shared.config();

    let intervals: [(u64, &str); 4] = [(500, "0.5s"), (1_000, "1s"), (2_000, "2s"), (5_000, "5s")];
    let interval_items: Vec<SegmentedItem> = intervals
        .iter()
        .map(|(_, label)| SegmentedItem::new(*label))
        .collect();
    let active_interval_idx = intervals
        .iter()
        .position(|(ms, _)| *ms == cfg.stats_interval_ms)
        .unwrap_or(1);
    let sink_interval = Rc::clone(sink);
    let refresh_seg = SegmentedControl::new(
        "ssh-tunnels-interval-seg",
        interval_items,
        active_interval_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .full_width(false)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&(ms, _)) = intervals.get(idx) {
            sink_interval(
                HostAction::plugin_message(PLUGIN_ID, TunnelsUiMsg::SetStatsIntervalMs(ms)),
                window,
                cx,
            );
        }
    });

    let title = view.t("ssh_tunnels.title").into_owned();
    let bound = view.active_session.map(|s| s.id);
    let open_sink = Rc::clone(sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(SectionHeader::new(
            view.t("ssh_tunnels.settings.section_behavior").into_owned(),
            ct,
        ))
        .child(
            ToggleRow::new(
                "ssh-tunnels-set-autostart",
                view.t("ssh_tunnels.settings.auto_start_title").into_owned(),
                cfg.auto_start_on_session_connect,
                ct,
            )
            .subtitle(view.t("ssh_tunnels.settings.auto_start_desc").into_owned())
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                TunnelsUiMsg::SetAutoStartOnConnect(!cfg.auto_start_on_session_connect),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-tunnels-set-conflict",
                view.t("ssh_tunnels.settings.conflict_title").into_owned(),
                cfg.proactive_conflict_probe,
                ct,
            )
            .subtitle(view.t("ssh_tunnels.settings.conflict_desc").into_owned())
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                TunnelsUiMsg::SetProactiveConflictProbe(!cfg.proactive_conflict_probe),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-tunnels-set-status-bar",
                view.t("ssh_tunnels.settings.status_bar_title").into_owned(),
                cfg.show_status_segment,
                ct,
            )
            .subtitle(view.t("ssh_tunnels.settings.status_bar_desc").into_owned())
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                TunnelsUiMsg::SetShowStatusSegment(!cfg.show_status_segment),
            )),
        )
        .child(Divider::horizontal(ct))
        .child(
            Card::new(ct).padding(12.0).motion(motion).child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(120.0))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .child(view.t("ssh_tunnels.settings.refresh_title").into_owned()),
                    )
                    .child(refresh_seg),
            ),
        )
        .child(Divider::horizontal(ct))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    Button::new(
                        "ssh-tunnels-settings-open-page",
                        view.t("ssh_tunnels.action.open_page").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Wifi)
                    .motion(motion)
                    .on_click(move |window, cx| {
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
                    }),
                )
                .child(
                    Button::new(
                        "ssh-tunnels-settings-import",
                        view.t("ssh_tunnels.action.import").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Download)
                    .motion(motion)
                    .on_click(dispatch_msg(sink, TunnelsUiMsg::ImportSshConfig)),
                ),
        )
        .into_any_element()
}
