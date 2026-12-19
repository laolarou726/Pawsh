//! Workspace window chrome: unified custom 38px titlebar + seamless glass tab bar,
//! recursive binary split-pane layout container, and quiet 26px bottom status bar.
//!
//! All user interactions are emitted through a single [`ChromeAction`] enum and
//! [`ChromeActionHandler`] callback so the root `PawshApp` view wires chrome with
//! one clean dispatcher.

pub mod split_layout;
pub mod status_bar;
pub mod titlebar;

use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use crate::window_effects;
use gpui::{App, BoxShadow, Hsla, IntoElement, ParentElement, Styled, Window, div, point, px};
use pawsh_core::{ConnectionState, PaneId, RgbColor, SplitDirection, TabId};
use std::rc::Rc;

pub use split_layout::{
    PaneMetadata, SplitLayoutProps, pane_metadata_from_sessions, render_split_layout,
};
pub use status_bar::{StatusBarProps, render_workspace_status_bar};
pub use titlebar::{TabBarItem, TitlebarProps, render_workspace_titlebar};

/// Height of the unified custom titlebar across macOS, Windows, and Linux.
pub const TITLEBAR_HEIGHT: f32 = window_effects::TITLEBAR_HEIGHT;
/// Height of the compact bottom status bar.
pub const STATUSBAR_HEIGHT: f32 = window_effects::STATUSBAR_HEIGHT;
/// Height of the conditional split-pane header bar (rendered when a tab has >1 pane).
pub const PANE_HEADER_HEIGHT: f32 = 24.0;
/// Left spacer reserved for native macOS traffic-light buttons.
pub const MACOS_TRAFFIC_LIGHT_SPACER: f32 = window_effects::MACOS_TRAFFIC_LIGHT_INSET;
/// Left brand mark inset on Windows and Linux.
pub const NON_MACOS_BRAND_SPACER: f32 = window_effects::NON_MACOS_LEFT_BRAND_INSET;

/// Single unified action enum emitted by all workspace chrome controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChromeAction {
    SelectTab(TabId),
    CloseTab(TabId),
    NewLocalTab,
    OpenQuickConnect,
    ToggleSidebar,
    SplitActive(SplitDirection),
    FocusPane(PaneId),
    ClosePane(PaneId),
    ToggleSettings,
    ToggleThemePopover,
    ToggleAcrylicPopover,
    WindowMinimize,
    WindowMaximize,
    WindowClose,
    /// Split a specific pane (used by per-pane header micro-actions).
    SplitPane(PaneId, SplitDirection),
    /// Temporarily maximize or un-maximize a pane within the current tab.
    ToggleZoomPane(PaneId),
    /// Reconnect the currently active disconnected/failed SSH session.
    ReconnectActive,
    /// Reset terminal font zoom back to configured base size.
    ResetFontZoom,
}

/// Shared callback signature for dispatching [`ChromeAction`] events back to `PawshApp`.
pub type ChromeActionHandler = Rc<dyn Fn(ChromeAction, &mut Window, &mut App) + 'static>;

/// Wraps a closure in a [`ChromeActionHandler`].
pub fn chrome_handler(
    f: impl Fn(ChromeAction, &mut Window, &mut App) + 'static,
) -> ChromeActionHandler {
    Rc::new(f)
}

/// Pre-computed quiet flagship glass tokens derived from [`ResolvedTheme`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct GlassTokens {
    pub titlebar_bg: Hsla,
    pub sidebar_bg: Hsla,
    pub status_bar_bg: Hsla,
    pub pane_header_bg: Hsla,
    pub tab_active_bg: Hsla,
    pub control_bg: Hsla,
    pub control_hover_bg: Hsla,
    pub control_active_bg: Hsla,
    pub pill_bg: Hsla,
    pub tab_inactive_text: Hsla,
    pub z5_modal: Hsla,
    pub z5_scrim: Hsla,
    pub divider: Hsla,
    pub subtle_border: Hsla,
    pub specular_top: Hsla,
    pub accent_tint: Hsla,
    pub danger_tint: Hsla,
    pub danger_border: Hsla,
    pub warning_tint: Hsla,
    pub warning_border: Hsla,
    pub shadow_alpha: f32,
    pub is_light: bool,
}

impl GlassTokens {
    pub(crate) fn from_theme(theme: &ResolvedTheme) -> Self {
        let is_light = theme.theme.is_light;
        let c = &theme.theme.colors;
        Self {
            titlebar_bg: theme.titlebar_bg,
            sidebar_bg: theme.sidebar_bg,
            status_bar_bg: theme.status_bar_bg,
            pane_header_bg: theme.pane_header_bg,
            tab_active_bg: theme.tab_active_bg,
            control_bg: theme.control_bg,
            control_hover_bg: theme.control_hover_bg,
            control_active_bg: theme.control_active_bg,
            pill_bg: theme.pill_bg,
            tab_inactive_text: theme.tab_inactive_text,
            z5_modal: theme.modal_bg,
            z5_scrim: theme.modal_scrim,
            divider: theme.divider_hairline,
            subtle_border: theme.subtle_border,
            specular_top: theme.specular_rim,
            accent_tint: theme.accent_subtle_bg,
            danger_tint: rgb_to_hsla(c.danger, if is_light { 0.12 } else { 0.15 }),
            danger_border: rgb_to_hsla(c.danger, if is_light { 0.44 } else { 0.46 }),
            warning_tint: rgb_to_hsla(c.warning, if is_light { 0.13 } else { 0.15 }),
            warning_border: rgb_to_hsla(c.warning, if is_light { 0.48 } else { 0.50 }),
            shadow_alpha: theme.elevation_shadow_alpha,
            is_light,
        }
    }

    fn shadow_ink(&self, alpha: f32) -> Hsla {
        let rgb = if self.is_light {
            RgbColor::new(24, 28, 42)
        } else {
            RgbColor::BLACK
        };
        rgb_to_hsla(rgb, alpha.clamp(0.0, 0.85))
    }

    /// Subtle tab/pill lift shadow.
    pub(crate) fn tab_shadow(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: self.shadow_ink(self.shadow_alpha * 0.32),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    }

    /// Calibrated Z4 floating overlay shadow (Quick Connect command palette).
    pub(crate) fn z4_shadow(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow {
                color: self.shadow_ink(self.shadow_alpha * 1.15),
                offset: point(px(0.0), px(18.0)),
                blur_radius: px(44.0),
                spread_radius: px(-4.0),
                inset: false,
            },
            BoxShadow {
                color: self.shadow_ink(self.shadow_alpha * 0.45),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(8.0),
                spread_radius: px(0.0),
                inset: false,
            },
        ]
    }

    /// Deep calibrated Z5 modal sheet elevation shadow.
    pub(crate) fn z5_shadow(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow {
                color: self.shadow_ink(self.shadow_alpha * 1.35),
                offset: point(px(0.0), px(24.0)),
                blur_radius: px(56.0),
                spread_radius: px(-6.0),
                inset: false,
            },
            BoxShadow {
                color: self.shadow_ink(self.shadow_alpha * 0.50),
                offset: point(px(0.0), px(4.0)),
                blur_radius: px(12.0),
                spread_radius: px(0.0),
                inset: false,
            },
        ]
    }
}

/// Resolves the semantic 6px status dot color for any [`ConnectionState`].
pub(crate) fn status_dot_color(state: &ConnectionState, theme: &ResolvedTheme) -> Hsla {
    match state {
        ConnectionState::Connected => theme.success,
        ConnectionState::Connecting
        | ConnectionState::Authenticating
        | ConnectionState::Reconnecting { .. } => theme.warning,
        ConnectionState::Failed { .. } => theme.danger,
        ConnectionState::Disconnected { reason: Some(_) } => theme.danger,
        ConnectionState::Disconnected { reason: None } => theme.text_muted,
    }
}

/// Human-readable short status label for status bars and session lists.
pub(crate) fn status_label(state: &ConnectionState) -> String {
    match state {
        ConnectionState::Connected => "Connected".to_string(),
        ConnectionState::Connecting => "Connecting…".to_string(),
        ConnectionState::Authenticating => "Authenticating…".to_string(),
        ConnectionState::Reconnecting { attempt } => format!("Reconnecting (#{attempt})…"),
        ConnectionState::Disconnected { reason: Some(r) } => format!("Disconnected · {r}"),
        ConnectionState::Disconnected { reason: None } => "Disconnected".to_string(),
        ConnectionState::Failed { error } => {
            if error.chars().count() > 36 {
                let truncated: String = error.chars().take(36).collect();
                format!("Error · {truncated}…")
            } else {
                format!("Error · {error}")
            }
        }
    }
}

/// Resolves an optional profile color tag (hex string or semantic name) to `Hsla`.
pub(crate) fn resolve_color_tag(tag: Option<&str>, theme: &ResolvedTheme) -> Option<Hsla> {
    let raw = tag?.trim();
    if raw.is_empty() {
        return None;
    }
    match raw.to_ascii_lowercase().as_str() {
        "accent" | "blue" => Some(theme.accent),
        "success" | "green" => Some(theme.success),
        "warning" | "yellow" | "amber" => Some(theme.warning),
        "danger" | "red" => Some(theme.danger),
        "magenta" | "purple" => Some(rgb_to_hsla(theme.theme.ansi.magenta, 1.0)),
        "cyan" => Some(rgb_to_hsla(theme.theme.ansi.cyan, 1.0)),
        _ => RgbColor::from_hex(raw).ok().map(|c| rgb_to_hsla(c, 1.0)),
    }
}

/// Phase 1/2 compatibility stub for the top titlebar.
pub fn render_titlebar(title: &str, theme: &ResolvedTheme) -> impl IntoElement {
    let glass = GlassTokens::from_theme(theme);
    #[cfg(target_os = "macos")]
    let left_pad = px(MACOS_TRAFFIC_LIGHT_SPACER);
    #[cfg(not(target_os = "macos"))]
    let left_pad = px(14.0);

    div()
        .h(px(TITLEBAR_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .pl(left_pad)
        .pr(px(14.0))
        .bg(glass.titlebar_bg)
        .border_b_1()
        .border_color(glass.divider)
        .child(
            div()
                .text_xs()
                .text_color(theme.text)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Pawsh"),
        )
}

/// Phase 1/2 compatibility stub for the bottom status bar.
pub fn render_status_bar(theme_name: &str, opacity: f32, theme: &ResolvedTheme) -> impl IntoElement {
    let glass = GlassTokens::from_theme(theme);
    div()
        .h(px(STATUSBAR_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .bg(glass.status_bar_bg)
        .border_t_1()
        .border_color(glass.divider)
        .text_xs()
        .text_color(theme.text_muted)
        .child("Local Shell · Connected")
        .child(format!(
            "{theme_name} · {:.0}%",
            opacity * 100.0
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_label_truncates_multibyte_utf8_safely() {
        let multi = "连接失败：主机密钥验证错误——服务器返回了非预期指纹信息—请立即检查网络环境并确认安全";
        let label = status_label(&ConnectionState::Failed {
            error: multi.to_string(),
        });
        assert!(label.starts_with("Error · "));
        assert!(label.ends_with('…'));
        assert_eq!(label.chars().count(), "Error · ".chars().count() + 36 + 1);
    }
}
