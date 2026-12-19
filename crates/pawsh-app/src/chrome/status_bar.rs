//! Quiet Zed / Ghostty-style 26px bottom workspace status bar.
//!
//! Displays:
//! - **Left:** subtle `6px` status dot, `14px` SVG protocol icon (`Terminal` / `Server`),
//!   concise session label + terminal dimensions (`zsh · 149×38` or `user@host · 149×38`),
//!   connection detail when connecting/errored, and understated `Reconnect` action when dropped.
//! - **Right:** optional font zoom reset indicator, quiet hoverable Acrylic control
//!   (`14px` `IconName::Layers` + `82%`), quiet Theme switcher (accent dot + theme name),
//!   and `14px` `IconName::Settings` button.

use crate::chrome::{
    ChromeAction, ChromeActionHandler, GlassTokens, STATUSBAR_HEIGHT, status_dot_color,
    status_label,
};
use crate::icons::{ICON_SM, IconName, render_icon};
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

/// Formats the concise backdrop + opacity readout (`82%`, `Glass 82%`, `Opaque`).
pub fn format_backdrop_badge(mode: BackdropMode, window_opacity: f32) -> String {
    let pct = (window_opacity.clamp(0.0, 1.0) * 100.0).round() as u16;
    match mode {
        BackdropMode::Acrylic => format!("{pct}%"),
        BackdropMode::Transparent => format!("Glass {pct}%"),
        BackdropMode::Opaque => "Opaque".to_string(),
    }
}

/// Renders the quiet 26px native bottom status bar.
pub fn render_workspace_status_bar(
    props: &StatusBarProps,
    theme: &ResolvedTheme,
    on_action: &ChromeActionHandler,
) -> impl IntoElement {
    let glass = GlassTokens::from_theme(theme);
    let dot_color = status_dot_color(&props.connection_state, theme);
    let is_connected = matches!(props.connection_state, ConnectionState::Connected);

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

    // Left cluster: quiet dot + 14px SVG icon + concise label + cols×rows
    let mut left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .min_w(px(0.0))
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        )
        .child(render_icon(
            if props.is_ssh {
                IconName::Server
            } else {
                IconName::Terminal
            },
            ICON_SM,
            if props.is_ssh {
                theme.accent
            } else {
                theme.text_muted
            },
        ))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .truncate()
                .child(props.session_label.clone()),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(format!(
                    "·  {}×{}",
                    props.dimensions.cols, props.dimensions.rows
                )),
        );

    // Show status state explicitly when not cleanly connected, or optional detail (cwd / host alias)
    if !is_connected {
        left = left.child(
            div()
                .text_size(px(11.0))
                .text_color(status_text_color)
                .truncate()
                .child(format!("·  {}", status_label(&props.connection_state))),
        );
    } else if let Some(detail) = &props.detail_text {
        left = left.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .truncate()
                .child(format!("·  {detail}")),
        );
    }

    if show_reconnect {
        let reconnect_action = on_action.clone();
        let hover_bg = glass.control_hover_bg;
        left = left.child(
            div()
                .id("statusbar-reconnect")
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_ev, window, cx| {
                    reconnect_action(ChromeAction::ReconnectActive, window, cx);
                })
                .child(render_icon(IconName::RefreshCw, ICON_SM, theme.accent))
                .child("Reconnect"),
        );
    }

    // Right cluster: quiet hoverable controls (no heavy box borders)
    let mut right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0();

    let hover_bg = glass.control_hover_bg;
    let hover_fg = theme.text;

    if let Some(zoom_pct) = props.font_zoom_percent {
        let zoom_action = on_action.clone();
        right = right.child(
            div()
                .id("statusbar-font-zoom")
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .flex()
                .items_center()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_ev, window, cx| {
                    zoom_action(ChromeAction::ResetFontZoom, window, cx);
                })
                .child(format!("{zoom_pct}%")),
        );
    }

    // Quiet Acrylic opacity control (`14px` Layers SVG + `82%`)
    let acrylic_action = on_action.clone();
    let acrylic_label = format_backdrop_badge(props.backdrop_mode, props.window_opacity);
    let acrylic_fg = if props.acrylic_popover_open {
        theme.accent
    } else {
        theme.text_muted
    };
    right = right.child(
        div()
            .id("statusbar-acrylic-popover")
            .h(px(20.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .bg(if props.acrylic_popover_open {
                glass.control_active_bg
            } else {
                rgba(0x00000000).into()
            })
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .text_size(px(11.0))
            .text_color(acrylic_fg)
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
            .on_click(move |_ev, window, cx| {
                acrylic_action(ChromeAction::ToggleAcrylicPopover, window, cx);
            })
            .child(render_icon(IconName::Layers, ICON_SM, acrylic_fg))
            .child(acrylic_label),
    );

    // Quiet Active Theme switcher (subtle accent dot + theme name)
    let theme_action = on_action.clone();
    right = right.child(
        div()
            .id("statusbar-theme-popover")
            .h(px(20.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .bg(if props.theme_popover_open {
                glass.control_active_bg
            } else {
                rgba(0x00000000).into()
            })
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .text_size(px(11.0))
            .text_color(if props.theme_popover_open {
                theme.text
            } else {
                theme.text_muted
            })
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
            .on_click(move |_ev, window, cx| {
                theme_action(ChromeAction::ToggleThemePopover, window, cx);
            })
            .child(div().w(px(6.5)).h(px(6.5)).rounded_full().bg(theme.accent))
            .child(props.theme_name.clone()),
    );

    // Quiet Settings quick-button (`14px` Settings SVG)
    let settings_action = on_action.clone();
    let settings_fg = if props.settings_open {
        theme.accent
    } else {
        theme.text_muted
    };
    right = right.child(
        div()
            .id("statusbar-settings")
            .w(px(22.0))
            .h(px(20.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .bg(if props.settings_open {
                glass.control_active_bg
            } else {
                rgba(0x00000000).into()
            })
            .flex()
            .items_center()
            .justify_center()
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_ev, window, cx| {
                settings_action(ChromeAction::ToggleSettings, window, cx);
            })
            .child(render_icon(IconName::Settings, ICON_SM, settings_fg)),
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
        .bg(glass.status_bar_bg)
        .border_t_1()
        .border_color(glass.divider)
        .child(left)
        .child(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_badge_formats_cleanly() {
        assert_eq!(format_backdrop_badge(BackdropMode::Acrylic, 0.82), "82%");
        assert_eq!(
            format_backdrop_badge(BackdropMode::Transparent, 0.75),
            "Glass 75%"
        );
        assert_eq!(format_backdrop_badge(BackdropMode::Opaque, 0.50), "Opaque");
    }
}
