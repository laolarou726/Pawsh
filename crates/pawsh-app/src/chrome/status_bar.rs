//! Compact 26px bottom workspace status bar (`docs/design-spec.md` §2.7).
//!
//! Displays:
//! - **Left:** protocol pill (`LOCAL` / `SSH`), active session host or shell label,
//!   live connection status dot + detail, inline `Reconnect` action when disconnected,
//!   and terminal grid dimensions (`cols × rows`).
//! - **Right:** optional font zoom reset pill, interactive Acrylic opacity badge
//!   (`Blur 82%` / `Transparent 82%` / `Opaque`), interactive Active Theme pill
//!   (3 swatch dots + theme name), and Settings quick-button.

use crate::chrome::{
    ChromeAction, ChromeActionHandler, GlassTokens, STATUSBAR_HEIGHT, status_dot_color,
    status_label,
};
use crate::state::{ActiveModal, PawshState};
use crate::theme_runtime::ResolvedTheme;
use gpui::{
    FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px, rgba,
};
use pawsh_config::BackdropMode;
use pawsh_core::{ConnectionState, ConnectionTarget, TerminalSize};

/// View-model properties for [`render_workspace_status_bar`].
#[derive(Clone, Debug)]
pub struct StatusBarProps {
    pub is_ssh: bool,
    pub session_label: String,
    pub detail_text: Option<String>,
    pub connection_state: ConnectionState,
    pub dimensions: TerminalSize,
    pub theme_name: String,
    pub backdrop_mode: BackdropMode,
    pub window_opacity: f32,
    pub font_zoom_percent: Option<u16>,
    pub theme_popover_open: bool,
    pub acrylic_popover_open: bool,
    pub settings_open: bool,
}

impl StatusBarProps {
    /// Constructs [`StatusBarProps`] from [`PawshState`].
    pub fn from_state(state: &PawshState) -> Self {
        let theme = state.themes.get_or_default(&state.config.active_theme);
        let (is_ssh, session_label, detail_text, connection_state, dimensions) =
            match state.active_session() {
                Some(session) => match &session.target {
                    ConnectionTarget::Ssh(profile) => (
                        true,
                        profile.display_address(),
                        if profile.name.is_empty() || profile.name == profile.display_address() {
                            None
                        } else {
                            Some(profile.name.clone())
                        },
                        session.connection_state.clone(),
                        session.snapshot.size,
                    ),
                    ConnectionTarget::LocalShell(_) => (
                        false,
                        session.target.display_label(),
                        session
                            .snapshot
                            .title
                            .clone()
                            .filter(|t| !t.is_empty() && t != &session.target.display_label()),
                        session.connection_state.clone(),
                        session.snapshot.size,
                    ),
                },
                None => (
                    false,
                    "No Session".to_string(),
                    None,
                    ConnectionState::Disconnected { reason: None },
                    TerminalSize::default(),
                ),
            };

        Self {
            is_ssh,
            session_label,
            detail_text,
            connection_state,
            dimensions,
            theme_name: theme.name,
            backdrop_mode: state.config.acrylic.backdrop_mode,
            window_opacity: state.config.acrylic.window_opacity,
            font_zoom_percent: None,
            theme_popover_open: false,
            acrylic_popover_open: false,
            settings_open: matches!(state.active_modal, ActiveModal::Settings),
        }
    }
}

/// Formats the compact backdrop + opacity readout (`Blur 82%`, `Transparent 82%`, `Opaque`).
pub fn format_backdrop_badge(mode: BackdropMode, window_opacity: f32) -> String {
    let pct = (window_opacity.clamp(0.0, 1.0) * 100.0).round() as u16;
    match mode {
        BackdropMode::Acrylic => format!("Blur {pct}%"),
        BackdropMode::Transparent => format!("Transparent {pct}%"),
        BackdropMode::Opaque => "Opaque".to_string(),
    }
}

/// Renders the compact 26px frosted bottom status bar.
pub fn render_workspace_status_bar(
    props: &StatusBarProps,
    theme: &ResolvedTheme,
    on_action: &ChromeActionHandler,
) -> impl IntoElement {
    let glass = GlassTokens::from_theme(theme);
    let dot_color = status_dot_color(&props.connection_state, theme);
    let state_text = status_label(&props.connection_state);

    let show_reconnect = props.is_ssh
        && matches!(
            props.connection_state,
            ConnectionState::Disconnected { .. } | ConnectionState::Failed { .. }
        );

    let status_text_color = match props.connection_state {
        ConnectionState::Connected => theme.text_muted,
        ConnectionState::Connecting
        | ConnectionState::Authenticating
        | ConnectionState::Reconnecting { .. } => theme.warning,
        ConnectionState::Failed { .. } | ConnectionState::Disconnected { reason: Some(_) } => {
            theme.danger
        }
        ConnectionState::Disconnected { reason: None } => theme.text_muted,
    };

    // Left cluster: protocol pill + session host/shell + status + optional reconnect + dims
    let mut left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_w(px(0.0))
        .child(
            div()
                .h(px(18.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .bg(glass.z3_elevated)
                .border_1()
                .border_color(glass.hairline)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .flex_shrink_0()
                .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot_color))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if props.is_ssh {
                            theme.accent
                        } else {
                            theme.success
                        })
                        .child(if props.is_ssh { "SSH" } else { "LOCAL" }),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(props.session_label.clone()),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(status_text_color)
                .truncate()
                .child(state_text),
        );

    if let Some(detail) = &props.detail_text {
        left = left.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .truncate()
                .child(format!("· {detail}")),
        );
    }

    if show_reconnect {
        let reconnect_action = on_action.clone();
        let rc_hover = glass.accent_border;
        left = left.child(
            div()
                .id("statusbar-reconnect")
                .h(px(18.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .bg(glass.accent_tint)
                .border_1()
                .border_color(glass.accent_border)
                .flex()
                .items_center()
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .hover(move |s| s.border_color(rc_hover))
                .on_click(move |_ev, window, cx| {
                    reconnect_action(ChromeAction::ReconnectActive, window, cx);
                })
                .child("↻ Reconnect"),
        );
    }

    left = left.child(
        div()
            .flex_shrink_0()
            .text_size(px(11.0))
            .text_color(theme.text_muted)
            .child(format!(
                "{} × {}",
                props.dimensions.cols, props.dimensions.rows
            )),
    );

    // Right cluster: optional zoom badge + acrylic badge + theme pill + settings button
    let mut right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0();

    let pill_hover_bg = glass.z3_hover;
    let pill_hover_border = glass.accent_border;

    if let Some(zoom_pct) = props.font_zoom_percent {
        let zoom_action = on_action.clone();
        right = right.child(
            div()
                .id("statusbar-font-zoom")
                .h(px(18.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .bg(glass.z3_elevated)
                .border_1()
                .border_color(glass.hairline)
                .flex()
                .items_center()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .hover(move |s| s.border_color(pill_hover_border))
                .on_click(move |_ev, window, cx| {
                    zoom_action(ChromeAction::ResetFontZoom, window, cx);
                })
                .child(format!("{zoom_pct}%")),
        );
    }

    // Interactive Acrylic opacity badge (`Blur 82%` / `Transparent` / `Opaque`)
    let acrylic_action = on_action.clone();
    let acrylic_badge_label = format_backdrop_badge(props.backdrop_mode, props.window_opacity);
    right = right.child(
        div()
            .id("statusbar-acrylic-popover")
            .h(px(18.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .bg(if props.acrylic_popover_open {
                glass.accent_tint
            } else {
                glass.z3_elevated
            })
            .border_1()
            .border_color(if props.acrylic_popover_open {
                glass.accent_border
            } else {
                glass.hairline
            })
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .text_size(px(11.0))
            .text_color(if props.acrylic_popover_open {
                theme.accent
            } else {
                theme.text_muted
            })
            .hover(move |s| s.bg(pill_hover_bg).border_color(pill_hover_border))
            .on_click(move |_ev, window, cx| {
                acrylic_action(ChromeAction::ToggleAcrylicPopover, window, cx);
            })
            .child(div().text_size(px(10.0)).text_color(theme.accent).child("◐"))
            .child(acrylic_badge_label),
    );

    // Interactive Active Theme pill (3 miniature color swatches + theme name)
    let theme_action = on_action.clone();
    right = right.child(
        div()
            .id("statusbar-theme-popover")
            .h(px(18.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .bg(if props.theme_popover_open {
                glass.accent_tint
            } else {
                glass.z3_elevated
            })
            .border_1()
            .border_color(if props.theme_popover_open {
                glass.accent_border
            } else {
                glass.hairline
            })
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .hover(move |s| s.bg(pill_hover_bg).border_color(pill_hover_border))
            .on_click(move |_ev, window, cx| {
                theme_action(ChromeAction::ToggleThemePopover, window, cx);
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .bg(theme.term_bg)
                            .border_1()
                            .border_color(glass.hairline),
                    )
                    .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(theme.accent))
                    .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(theme.success)),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child(props.theme_name.clone()),
            ),
    );

    // Settings quick-button
    let settings_action = on_action.clone();
    let settings_hover_fg = theme.text;
    right = right.child(
        div()
            .id("statusbar-settings")
            .w(px(20.0))
            .h(px(18.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .bg(if props.settings_open {
                glass.accent_tint
            } else {
                rgba(0x00000000).into()
            })
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.0))
            .text_color(if props.settings_open {
                theme.accent
            } else {
                theme.text_muted
            })
            .hover(move |s| s.bg(pill_hover_bg).text_color(settings_hover_fg))
            .on_click(move |_ev, window, cx| {
                settings_action(ChromeAction::ToggleSettings, window, cx);
            })
            .child("⚙"),
    );

    div()
        .id("pawsh-status-bar")
        .h(px(STATUSBAR_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .bg(glass.z2_chrome)
        .border_t_1()
        .border_color(glass.hairline)
        .child(left)
        .child(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_badge_formats_cleanly() {
        assert_eq!(format_backdrop_badge(BackdropMode::Acrylic, 0.82), "Blur 82%");
        assert_eq!(
            format_backdrop_badge(BackdropMode::Transparent, 0.75),
            "Transparent 75%"
        );
        assert_eq!(format_backdrop_badge(BackdropMode::Opaque, 0.50), "Opaque");
    }
}
