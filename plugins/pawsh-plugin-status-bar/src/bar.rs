//! Quiet 26px bottom workspace status bar shell hosting core session metadata,
//! OSC 9;4 terminal progress pills, and plugin-contributed left/right status segments.

use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{ConnectionState, I18nSnapshot, TerminalSize};
use pawsh_plugin_api::{HostAction, TerminalProgressState, TerminalProgressUpdate};
use pawsh_ui::components::{
    Badge, ButtonVariant, Chip, ControlSize, Divider, Icon, IconButton, IconSource, ProgressBar,
    StatusDot, Tone, TooltipView,
};
use pawsh_ui::motion::{MotionExt, MotionPolicy, TransitionPreset};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, ComponentTheme, GlassTokens, HostActionSink, ICON_SM,
    IconName, STATUSBAR_HEIGHT, WorkspaceRenderView, status_dot_color, status_label_i18n,
};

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
    pub label: String,
    pub tooltip: String,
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
                || i18n.t("status_bar.progress.busy_label").into_owned(),
                |p| format!("{p}%"),
            );
            let tooltip = match pct {
                Some(p) => {
                    let pct_s = p.to_string();
                    i18n.t_args("status_bar.progress.tooltip.normal", &[("pct", &pct_s)])
                }
                None => i18n
                    .t("status_bar.progress.tooltip.normal_unknown")
                    .into_owned(),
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
                || i18n.t("status_bar.progress.error_label").into_owned(),
                |p| format!("{p}%"),
            );
            let tooltip = match pct {
                Some(p) => {
                    let pct_s = p.to_string();
                    i18n.t_args("status_bar.progress.tooltip.error", &[("pct", &pct_s)])
                }
                None => i18n
                    .t("status_bar.progress.tooltip.error_unknown")
                    .into_owned(),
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
            label: i18n.t("status_bar.progress.busy_label").into_owned(),
            tooltip: i18n
                .t("status_bar.progress.tooltip.indeterminate")
                .into_owned(),
        }),
        TerminalProgressState::Paused => {
            let pct = clamped.progress;
            let fill = pct.map_or(0.5, |p| f32::from(p) / 100.0);
            let label = pct.map_or_else(
                || i18n.t("status_bar.progress.paused_label").into_owned(),
                |p| format!("‖ {p}%"),
            );
            let tooltip = match pct {
                Some(p) => {
                    let pct_s = p.to_string();
                    i18n.t_args("status_bar.progress.tooltip.paused", &[("pct", &pct_s)])
                }
                None => i18n
                    .t("status_bar.progress.tooltip.paused_unknown")
                    .into_owned(),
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
        .h(px(18.0))
        .px(px(6.0))
        .rounded(px(components.radius_xs))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .tooltip(TooltipView::for_text(
            spec.tooltip.clone(),
            components,
            policy,
        ));

    match spec.state {
        TerminalProgressState::Error => {
            pill = pill.child(Icon::new(IconSource::from(IconName::ShieldAlert), 11.0, fg));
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
                .w(px(34.0))
                .h(px(4.0))
                .rounded_full()
                .bg(components.border_divider)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(div().w(px(16.0)).h_full().rounded_full().bg(fg)),
        );
    } else {
        pill = pill.child(
            div().w(px(42.0)).flex_shrink_0().child(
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
            .text_size(px(10.5))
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
    let theme = view.theme;
    let components = &theme.components;
    let policy = view.effective_motion();
    let glass = GlassTokens::from_theme(theme);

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
                    label,
                    detail,
                    session.connection_state.clone(),
                    session.size,
                )
            }
            None => (
                false,
                None,
                view.t("status_bar.no_session").into_owned(),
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
        .min_w(px(0.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.0))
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
                .min_w(px(0.0))
                .max_w(px(240.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .whitespace_nowrap()
                .truncate()
                .child(session_label),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(format_dimensions(dimensions)),
        );

    if !is_connected {
        left = left.child(
            div()
                .min_w(px(0.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(
                    Badge::new(status_label_i18n(&connection_state, view.i18n), components)
                        .tone(status_tone)
                        .size(ControlSize::Xs)
                        .max_width(140.0),
                ),
        );
    } else if let Some(detail) = detail_text {
        left = left.child(
            div()
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .max_w(px(320.0))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(format!("·  {detail}")),
        );
    }

    if !left_segments.is_empty() {
        left = left.child(
            div()
                .h(px(12.0))
                .flex_shrink_0()
                .child(Divider::vertical(components).margin(1.0)),
        );
        for seg in left_segments {
            left = left.child(seg);
        }
    }

    // Right cluster: optional OSC 9;4 progress pill + optional font zoom chip + plugin segments,
    // followed by pinned divider + Settings quick icon so Settings never clips off on narrow viewports.
    let progress_spec =
        active_progress.and_then(|update| build_progress_display(update, view.i18n.as_ref()));
    let vw = f32::from(view.viewport_size.width);
    let has_leading_right =
        progress_spec.is_some() || view.font_zoom_percent.is_some() || !right_segments.is_empty();

    let mut right = div()
        .h_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0();

    if has_leading_right {
        let mut right_items = div()
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .overflow_hidden();
        if vw > 1.0 {
            right_items = right_items.max_w(px((vw - 156.0).max(120.0)));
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
                            .tooltip(view.t("status_bar.reset_zoom_tooltip").into_owned())
                            .motion(policy)
                            .on_click(move |window, cx| {
                                zoom_sink(HostAction::ResetFontZoom, window, cx);
                            }),
                    )
                    .motion_enter("statusbar-font-zoom-enter", &policy, TransitionPreset::Fade),
            );
        }

        for seg in right_segments {
            right_items = right_items.child(seg);
        }

        right = right.child(right_items).child(
            div()
                .h(px(12.0))
                .flex_shrink_0()
                .child(Divider::vertical(components).margin(1.0)),
        );
    }

    let settings_sink = sink.clone();
    right = right.child(
        IconButton::new("statusbar-settings", IconName::Settings, components)
            .variant(ButtonVariant::Ghost)
            .box_size(20.0)
            .icon_size(ICON_SM)
            .radius(4.0)
            .active(view.settings_open)
            .rotate_deg(if view.settings_open { 45.0 } else { 0.0 })
            .animate_rotation(true)
            .tooltip(view.t("status_bar.settings_tooltip").into_owned())
            .motion(policy)
            .on_click(move |window, cx| {
                settings_sink(HostAction::ToggleSettings, window, cx);
            }),
    );

    div()
        .id("pawsh-status-bar")
        .relative()
        .h(px(STATUSBAR_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .px(px(10.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .bg(glass.status_bar_bg)
        .border_t_1()
        .border_color(components.border_divider)
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::DockedPanel,
            glass.status_bar_bg,
            components,
        ))
        .child(left)
        .child(right)
        .motion_enter("pawsh-status-bar-enter", &policy, TransitionPreset::Fade)
}
