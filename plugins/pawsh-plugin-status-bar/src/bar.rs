//! Quiet 26px bottom workspace status bar shell hosting core session metadata,
//! OSC 9;4 terminal progress pills, and plugin-contributed left/right status segments.

use crate::connection_info::{ConnectionInfoSettings, render_connection_info_pill};
use crate::i18n::StatusBarKey;
#[cfg(target_os = "macos")]
use gpui_kit::px;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div,
};
use pawsh_core::{ConnectionState, I18nSnapshot, SessionConnectionInfo, TerminalSize};
use pawsh_plugin_api::{HostAction, TerminalProgressState, TerminalProgressUpdate};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Chip, ControlSize, Divider, Icon, IconButton, IconSource,
    ProgressBar, StatusDot, Tone, TooltipView,
};
use pawsh_ui::motion::{MotionExt, MotionPolicy, TransitionPreset};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, ComponentTheme, HostActionSink, I18nUiExt, ICON_SM,
    IconName, WorkspaceRenderView, status_dot_color, status_label_shared,
};
use std::rc::Rc;

/// Formats the compact terminal dimensions segment (`·  149×38`).
#[inline]
pub fn format_dimensions(size: TerminalSize) -> String {
    format!("·  {}×{}", size.cols, size.rows)
}

/// Resolved visual specification for an active session's OSC 9;4 progress indicator.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgressDisplaySpec {
    pub state: TerminalProgressState,
    pub percent: Option<u8>,
    pub fill_fraction: f32,
    pub tone: Tone,
    pub is_indeterminate: bool,
    pub label: SharedString,
    pub tooltip: SharedString,
}

/// Converts a [`TerminalProgressUpdate`] into a localized [`ProgressDisplaySpec`],
/// returning `None` whenever the progress indicator is [`TerminalProgressState::Hidden`].
pub fn build_progress_display(
    update: TerminalProgressUpdate,
    i18n: &I18nSnapshot,
) -> Option<ProgressDisplaySpec> {
    let clamped = update.clamped();
    match clamped.state {
        TerminalProgressState::Hidden => None,
        TerminalProgressState::Normal => {
            let pct = clamped.progress;
            let fill = pct.map_or(0.0, |p| f32::from(p) / 100.0);
            let label = pct.map_or_else(
                || i18n.msg_shared(StatusBarKey::ProgressBusyLabel),
                |p| SharedString::from(format!("{p}%")),
            );
            let tooltip = match pct {
                Some(p) => i18n.fmt_shared(StatusBarKey::progress_tooltip_normal(p)),
                None => i18n.msg_shared(StatusBarKey::ProgressTooltipNormalUnknown),
            };
            Some(ProgressDisplaySpec {
                state: clamped.state,
                percent: pct,
                fill_fraction: fill,
                tone: Tone::Accent,
                is_indeterminate: false,
                label,
                tooltip,
            })
        }
        TerminalProgressState::Error => {
            let pct = clamped.progress;
            let fill = pct.map_or(1.0, |p| f32::from(p) / 100.0);
            let label = pct.map_or_else(
                || i18n.msg_shared(StatusBarKey::ProgressErrorLabel),
                |p| SharedString::from(format!("{p}%")),
            );
            let tooltip = match pct {
                Some(p) => i18n.fmt_shared(StatusBarKey::progress_tooltip_error(p)),
                None => i18n.msg_shared(StatusBarKey::ProgressTooltipErrorUnknown),
            };
            Some(ProgressDisplaySpec {
                state: clamped.state,
                percent: pct,
                fill_fraction: fill,
                tone: Tone::Danger,
                is_indeterminate: false,
                label,
                tooltip,
            })
        }
        TerminalProgressState::Indeterminate => Some(ProgressDisplaySpec {
            state: clamped.state,
            percent: None,
            fill_fraction: 0.45,
            tone: Tone::Accent,
            is_indeterminate: true,
            label: i18n.msg_shared(StatusBarKey::ProgressBusyLabel),
            tooltip: i18n.msg_shared(StatusBarKey::ProgressTooltipIndeterminate),
        }),
        TerminalProgressState::Paused => {
            let pct = clamped.progress;
            let fill = pct.map_or(0.5, |p| f32::from(p) / 100.0);
            let label = pct.map_or_else(
                || i18n.msg_shared(StatusBarKey::ProgressPausedLabel),
                |p| SharedString::from(format!("‖ {p}%")),
            );
            let tooltip = match pct {
                Some(p) => i18n.fmt_shared(StatusBarKey::progress_tooltip_paused(p)),
                None => i18n.msg_shared(StatusBarKey::ProgressTooltipPausedUnknown),
            };
            Some(ProgressDisplaySpec {
                state: clamped.state,
                percent: pct,
                fill_fraction: fill,
                tone: Tone::Warning,
                is_indeterminate: false,
                label,
                tooltip,
            })
        }
    }
}

/// Renders the compact OSC 9;4 progress pill segment for the active session.
pub fn render_progress_pill(
    spec: &ProgressDisplaySpec,
    components: &ComponentTheme,
    policy: MotionPolicy,
) -> AnyElement {
    let (bg, fg, border) = components.tone_colors(spec.tone);

    let mut pill = div()
        .id("statusbar-osc-progress-pill")
        .h(ui_rem(18.0))
        .px(ui_rem(6.0))
        .rounded(ui_rem(components.radius_xs))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(5.0))
        .tooltip(TooltipView::for_text(
            spec.tooltip.clone(),
            components,
            policy,
        ));

    match spec.state {
        TerminalProgressState::Error => {
            pill = pill.child(Icon::new(IconSource::from(IconName::AlertCircle), 11.0, fg));
        }
        TerminalProgressState::Indeterminate => {
            pill = pill.child(
                StatusDot::from_tone(spec.tone, components)
                    .size(5.5)
                    .pulsing("statusbar-osc-progress-pulse", true)
                    .motion(policy),
            );
        }
        TerminalProgressState::Normal | TerminalProgressState::Paused => {
            pill = pill.child(StatusDot::from_tone(spec.tone, components).size(5.5));
        }
        TerminalProgressState::Hidden => {}
    }

    if spec.is_indeterminate {
        pill = pill.child(
            div()
                .w(ui_rem(34.0))
                .h(ui_rem(4.0))
                .rounded_full()
                .bg(components.border_divider)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(div().w(ui_rem(16.0)).h_full().rounded_full().bg(fg)),
        );
    } else {
        pill = pill.child(
            div().w(ui_rem(42.0)).flex_shrink_0().child(
                ProgressBar::new("statusbar-osc-progress-bar", spec.fill_fraction, components)
                    .height(4.0)
                    .tone(spec.tone)
                    .motion(policy),
            ),
        );
    }

    pill.child(
        div()
            .whitespace_nowrap()
            .text_size(ui_rem(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(spec.label.clone()),
    )
    .motion_enter(
        "statusbar-osc-progress-enter",
        &policy,
        TransitionPreset::Fade,
    )
    .into_any_element()
}

/// Renders the quiet 26px native bottom status bar shell without an active progress pill.
pub fn render_status_bar(
    view: &WorkspaceRenderView<'_>,
    left_segments: Vec<AnyElement>,
    right_segments: Vec<AnyElement>,
    sink: &HostActionSink,
) -> AnyElement {
    render_status_bar_with_progress(view, None, left_segments, right_segments, sink)
}

/// Renders the quiet 26px native bottom status bar shell with active session dot/icon/label/size,
/// optional OSC 9;4 progress indicator pill, dynamically collected `left_segments` and
/// `right_segments` from other active plugins, optional font zoom reset chip, and Settings button.
pub fn render_status_bar_with_progress(
    view: &WorkspaceRenderView<'_>,
    active_progress: Option<TerminalProgressUpdate>,
    left_segments: Vec<AnyElement>,
    right_segments: Vec<AnyElement>,
    sink: &HostActionSink,
) -> AnyElement {
    render_status_bar_full(
        view,
        active_progress,
        None,
        ConnectionInfoSettings::default(),
        false,
        left_segments,
        right_segments,
        sink,
    )
}

/// Renders the quiet 26px native bottom status bar shell with active session dot/icon/label/size,
/// optional connection technical info pill, optional OSC 9;4 progress indicator pill, dynamically
/// collected `left_segments` and `right_segments` from other active plugins, optional font zoom
/// reset chip, and Settings button.
#[allow(
    clippy::too_many_arguments,
    reason = "status bar shell threads progress, connection info, display settings, segments, and action sink"
)]
pub fn render_status_bar_full(
    view: &WorkspaceRenderView<'_>,
    active_progress: Option<TerminalProgressUpdate>,
    active_connection_info: Option<&SessionConnectionInfo>,
    connection_info_settings: ConnectionInfoSettings,
    conn_info_popover_open: bool,
    left_segments: Vec<AnyElement>,
    right_segments: Vec<AnyElement>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let components = &theme.components;
    let policy = view.effective_motion();
    let chrome = view.chrome_layout;
    let chrome_metrics = view.chrome_metrics();
    let bar_h = if chrome.status_bar_height() > 0.0 {
        chrome.status_bar_height()
    } else {
        chrome_metrics.status_bar_h
    };
    let status_at_top = chrome.status_bar_at_top();

    let (is_remote, icon_path, session_label, detail_text, connection_state, dimensions) =
        match view.active_session {
            Some(session) => {
                let label = session.target.display_label();
                let detail = session.detail_text.clone().or_else(|| {
                    (!session.title.is_empty() && session.title != label)
                        .then(|| session.title.clone())
                });
                (
                    !session.target.is_local(),
                    session.target.icon_path.clone(),
                    SharedString::from(label),
                    detail,
                    session.connection_state.clone(),
                    session.size,
                )
            }
            None => (
                false,
                None,
                view.msg(StatusBarKey::NoSession),
                None,
                ConnectionState::Disconnected { reason: None },
                TerminalSize::default(),
            ),
        };

    let dot_color = status_dot_color(&connection_state, theme);
    let is_connected = matches!(connection_state, ConnectionState::Connected);
    let is_connecting = matches!(
        connection_state,
        ConnectionState::Connecting
            | ConnectionState::Authenticating
            | ConnectionState::Reconnecting { .. }
    );

    let status_tone = match connection_state {
        ConnectionState::Connected | ConnectionState::Disconnected { reason: None } => {
            Tone::Neutral
        }
        ConnectionState::Connecting
        | ConnectionState::Authenticating
        | ConnectionState::Reconnecting { .. } => Tone::Warning,
        ConnectionState::Failed { .. } | ConnectionState::Disconnected { reason: Some(_) } => {
            Tone::Danger
        }
    };

    let icon_color = if is_remote {
        theme.accent
    } else {
        theme.text_muted
    };
    let protocol_icon_source = if let Some(path) = icon_path {
        IconSource::from(path)
    } else if is_remote {
        IconSource::from(IconName::Server)
    } else {
        IconSource::from(IconName::Terminal)
    };

    // Left cluster: quiet dot + 14px SVG icon + concise label + cols×rows + status/detail + plugin segments
    let mut left = div()
        .h_full()
        .flex_1()
        .min_w(ui_rem(0.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(7.0))
        .child(
            StatusDot::new(dot_color)
                .size(6.0)
                .pulsing("statusbar-session-dot", is_connecting)
                .motion(policy),
        )
        .child(Icon::new(protocol_icon_source, ICON_SM, icon_color))
        .child(
            div()
                .flex_shrink(1.0)
                .min_w(ui_rem(0.0))
                .max_w(ui_rem(240.0))
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .whitespace_nowrap()
                .truncate()
                .child(session_label),
        );

    if !chrome.hide_status_dimensions {
        left = left.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(format_dimensions(dimensions)),
        );
    }

    if !is_connected {
        left = left.child(
            div()
                .min_w(ui_rem(0.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(
                    Badge::new(
                        status_label_shared(&connection_state, view.i18n),
                        components,
                    )
                    .tone(status_tone)
                    .size(ControlSize::Xs)
                    .max_width(140.0),
                ),
        );
        // Surface a one-click reconnect/restart action for non-SSH sessions (SSH contributes its
        // own Reconnect / Now / Cancel controls in `left_segments`).
        if let Some(session) = view.active_session
            && session.target.transport_id != "ssh"
            && (connection_state.is_inactive() || connection_state.is_reconnecting())
        {
            let sid = session.id;
            let reconnect_sink = Rc::clone(sink);
            let label = if connection_state.is_reconnecting() {
                view.msg(StatusBarKey::ActionReconnectNow)
            } else if session.target.is_local() {
                view.msg(StatusBarKey::ActionRestart)
            } else {
                view.msg(StatusBarKey::ActionReconnect)
            };
            left = left.child(
                div()
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new(
                            ("statusbar-reconnect-session", sid.as_u64()),
                            label,
                            components,
                        )
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Xs)
                        .icon(IconName::RefreshCw)
                        .motion(policy)
                        .on_click(move |window, cx| {
                            cx.stop_propagation();
                            reconnect_sink(HostAction::ReconnectSession(sid), window, cx);
                        }),
                    ),
            );
        }
    } else if !chrome.hide_status_detail
        && let Some(detail) = detail_text
    {
        left = left.child(
            div()
                .flex_shrink(1.0)
                .min_w(ui_rem(0.0))
                .max_w(ui_rem(320.0))
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(format!("·  {detail}")),
        );
    }

    let conn_info_pill = if is_connected && !chrome.hide_status_plugins {
        active_connection_info.and_then(|info| {
            render_connection_info_pill(
                info,
                connection_info_settings,
                !is_remote,
                conn_info_popover_open,
                view,
                policy,
                sink,
            )
        })
    } else {
        None
    };

    if conn_info_pill.is_some() || (!chrome.hide_status_plugins && !left_segments.is_empty()) {
        left = left.child(
            div()
                .h(ui_rem(12.0))
                .flex_shrink_0()
                .child(Divider::vertical(components).margin(1.0)),
        );
        if let Some(pill) = conn_info_pill {
            left = left.child(pill);
        }
        if !chrome.hide_status_plugins {
            for seg in left_segments {
                left = left.child(seg);
            }
        }
    }

    // Right cluster: optional OSC 9;4 progress pill + optional font zoom chip + plugin segments,
    // followed by pinned divider + Settings quick icon so Settings never clips off on narrow viewports.
    let progress_spec =
        active_progress.and_then(|update| build_progress_display(update, view.i18n.as_ref()));
    let vp = view.viewport_metrics();
    let show_right_plugins = !chrome.hide_status_plugins && !right_segments.is_empty();
    let has_leading_right =
        progress_spec.is_some() || view.font_zoom_percent.is_some() || show_right_plugins;

    let mut right = div()
        .h_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .flex_shrink_0();

    if has_leading_right {
        let mut right_items = div()
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(4.0))
            .overflow_hidden();
        if vp.has_valid_width() {
            let max_right_w = vp.clamp_width_px(
                vp.design_width(),
                120.0,
                vp.design_width(),
                vp.scale.to_px_f32(156.0),
            );
            right_items = right_items.max_w(max_right_w);
        }

        if let Some(ref spec) = progress_spec {
            right_items = right_items.child(render_progress_pill(spec, components, policy));
        }

        if let Some(zoom_pct) = view.font_zoom_percent {
            let zoom_sink = sink.clone();
            right_items = right_items.child(
                div()
                    .flex_shrink_0()
                    .child(
                        Chip::new("statusbar-font-zoom", format!("{zoom_pct}%"), components)
                            .active(true)
                            .tone(Tone::Accent)
                            .size(ControlSize::Xs)
                            .tooltip(view.msg(StatusBarKey::ResetZoomTooltip))
                            .motion(policy)
                            .on_click(move |window, cx| {
                                zoom_sink(HostAction::ResetFontZoom, window, cx);
                            }),
                    )
                    .motion_enter("statusbar-font-zoom-enter", &policy, TransitionPreset::Fade),
            );
        }

        if !chrome.hide_status_plugins {
            for seg in right_segments {
                right_items = right_items.child(seg);
            }
        }

        right = right.child(right_items).child(
            div()
                .h(ui_rem(12.0))
                .flex_shrink_0()
                .child(Divider::vertical(components).margin(1.0)),
        );
    }

    let settings_sink = sink.clone();
    right = right.child(
        IconButton::new("statusbar-settings", IconName::Settings, components)
            .variant(ButtonVariant::Ghost)
            .box_size(chrome_metrics.status_btn_box)
            .icon_size(ICON_SM)
            .radius(components.radius_xs)
            .active(view.settings_open)
            .rotate_deg(if view.settings_open { 45.0 } else { 0.0 })
            .animate_rotation(true)
            .tooltip(view.msg(StatusBarKey::SettingsTooltip))
            .motion(policy)
            .on_click(move |window, cx| {
                settings_sink(HostAction::ToggleSettings, window, cx);
            }),
    );

    let mut bar = div()
        .id("pawsh-status-bar")
        .relative()
        .h(ui_rem(bar_h))
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(10.0))
        .bg(theme.status_bar_bg)
        .border_color(components.border_divider);

    #[cfg(target_os = "macos")]
    {
        bar = if status_at_top {
            bar.pl(px(pawsh_ui::MACOS_TRAFFIC_LIGHT_INSET))
                .pr(ui_rem(10.0))
        } else {
            bar.px(ui_rem(10.0))
        };
    }
    #[cfg(not(target_os = "macos"))]
    {
        bar = bar.px(ui_rem(10.0));
    }

    bar = if status_at_top {
        bar.border_b_1()
    } else {
        bar.border_t_1()
    };

    bar.child(AcrylicBackdrop::new(
        AcrylicSurfaceKind::DockedPanel,
        theme.status_bar_bg,
        components,
    ))
    .child(left)
    .child(right)
    .motion_enter("pawsh-status-bar-enter", &policy, TransitionPreset::Fade)
}
