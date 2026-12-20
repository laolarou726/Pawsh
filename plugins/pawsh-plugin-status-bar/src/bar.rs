//! Quiet 26px bottom workspace status bar shell hosting core session metadata and
//! plugin-contributed left/right status segments.

use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px, rgba,
};
use pawsh_core::{ConnectionState, TerminalSize};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_SM, IconName, STATUSBAR_HEIGHT, WorkspaceRenderView,
    render_icon, render_icon_path, status_dot_color, status_label_i18n,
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

    let status_text_color = match connection_state {
        ConnectionState::Connected | ConnectionState::Disconnected { reason: None } => {
            theme.text_muted
        }
        ConnectionState::Connecting
        | ConnectionState::Authenticating
        | ConnectionState::Reconnecting { .. } => theme.warning,
        ConnectionState::Failed { .. } | ConnectionState::Disconnected { reason: Some(_) } => {
            theme.danger
        }
    };

    let icon_color = if is_remote {
        theme.accent
    } else {
        theme.text_muted
    };
    let protocol_icon = if let Some(path) = icon_path {
        render_icon_path(path, ICON_SM, icon_color)
    } else if is_remote {
        render_icon(IconName::Server, ICON_SM, icon_color)
    } else {
        render_icon(IconName::Terminal, ICON_SM, icon_color)
    };

    // Left cluster: quiet dot + 14px SVG icon + concise label + cols×rows + detail + plugin segments
    let mut left = div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        )
        .child(protocol_icon)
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
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .text_color(status_text_color)
                .whitespace_nowrap()
                .truncate()
                .child(format!(
                    "·  {}",
                    status_label_i18n(&connection_state, view.i18n)
                )),
        );
    } else if let Some(detail) = detail_text {
        left = left.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(format!("·  {detail}")),
        );
    }

    for seg in left_segments {
        left = left.child(seg);
    }

    // Right cluster: optional font zoom chip + plugin segments + Settings quick icon
    let vw = f32::from(view.viewport_size.width);
    let mut right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0()
        .overflow_hidden();
    if vw > 1.0 {
        right = right.max_w(px((vw - 120.0).max(160.0)));
    }

    let hover_bg = glass.control_hover_bg;

    if let Some(zoom_pct) = view.font_zoom_percent {
        let zoom_sink = sink.clone();
        right = right.child(
            div()
                .id("statusbar-font-zoom")
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .cursor_pointer()
                .flex()
                .items_center()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_ev, window, cx| {
                    zoom_sink(HostAction::ResetFontZoom, window, cx);
                })
                .child(format!("{zoom_pct}%")),
        );
    }

    for seg in right_segments {
        right = right.child(seg);
    }

    let settings_sink = sink.clone();
    let settings_fg = if view.settings_open {
        theme.accent
    } else {
        theme.text_muted
    };
    right = right.child(
        div()
            .id("statusbar-settings")
            .w(px(22.0))
            .h(px(20.0))
            .flex_shrink_0()
            .rounded(px(4.0))
            .cursor_pointer()
            .bg(if view.settings_open {
                glass.control_active_bg
            } else {
                rgba(0x00000000).into()
            })
            .flex()
            .items_center()
            .justify_center()
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_ev, window, cx| {
                settings_sink(HostAction::ToggleSettings, window, cx);
            })
            .child(render_icon(IconName::Settings, ICON_SM, settings_fg)),
    );

    div()
        .id("pawsh-status-bar")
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
        .border_color(glass.divider)
        .child(left)
        .child(right)
        .into_any_element()
}
