//! Quiet 26px bottom workspace status bar shell hosting core session metadata and
//! plugin-contributed left/right status segments.

use gpui::{AnyElement, FontWeight, InteractiveElement, ParentElement, Styled, div, px};
use pawsh_core::{ConnectionState, TerminalSize};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, ButtonVariant, Chip, ControlSize, Divider, Icon, IconButton, IconSource, StatusDot, Tone,
};
use pawsh_ui::motion::{MotionExt, TransitionPreset};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, GlassTokens, HostActionSink, ICON_SM, IconName,
    STATUSBAR_HEIGHT, WorkspaceRenderView, status_dot_color, status_label_i18n,
};

/// Formats the compact terminal dimensions segment (`·  149×38`).
#[inline]
pub fn format_dimensions(size: TerminalSize) -> String {
    format!("·  {}×{}", size.cols, size.rows)
}

/// Renders the quiet 26px native bottom status bar shell with active session dot/icon/label/size,
/// dynamically collected `left_segments` and `right_segments` from other active plugins,
/// optional font zoom reset chip, and the Settings quick button.
pub fn render_status_bar(
    view: &WorkspaceRenderView<'_>,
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

    // Right cluster: clipped optional font zoom chip + plugin segments, followed by pinned
    // divider + Settings quick icon so Settings never clips off on narrow viewports.
    let vw = f32::from(view.viewport_size.width);
    let has_leading_right = view.font_zoom_percent.is_some() || !right_segments.is_empty();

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
