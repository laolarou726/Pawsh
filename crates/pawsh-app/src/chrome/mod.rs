//! Workspace window chrome: unified custom 38px titlebar + frosted tab bar,
//! recursive binary split-pane layout container, and compact 26px bottom status bar.
//!
//! All user interactions are emitted through a single [`ChromeAction`] enum and
//! [`ChromeActionHandler`] callback so the root `PawshApp` view wires chrome with
//! one clean dispatcher.

pub mod split_layout;
pub mod status_bar;
pub mod titlebar;

use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use crate::window_effects;
use gpui::{App, BoxShadow, Hsla, IntoElement, ParentElement, Styled, Window, div, point, px, rgba};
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

/// Pre-computed Z2–Z5 acrylic surface tokens derived directly from `ResolvedTheme`
/// per `docs/design-spec.md` §1.1–1.3.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GlassTokens {
    pub z2_chrome: Hsla,
    pub z3_elevated: Hsla,
    pub z3_hover: Hsla,
    pub z4_overlay: Hsla,
    pub z5_modal: Hsla,
    pub z5_scrim: Hsla,
    pub hairline: Hsla,
    pub elevated_border: Hsla,
    pub bright_rim: Hsla,
    pub specular_top: Hsla,
    pub accent_tint: Hsla,
    pub accent_border: Hsla,
    pub danger_tint: Hsla,
    pub danger_border: Hsla,
    pub warning_tint: Hsla,
    pub warning_border: Hsla,
    pub is_light: bool,
}

impl GlassTokens {
    pub(crate) fn from_theme(theme: &ResolvedTheme) -> Self {
        let is_light = theme.theme.is_light;
        let c = &theme.theme.colors;
        Self {
            z2_chrome: theme.titlebar_bg,
            z3_elevated: theme.tab_active_bg,
            z3_hover: theme.tab_hover_bg,
            z4_overlay: theme.popover_bg,
            z5_modal: theme.modal_bg,
            z5_scrim: theme.modal_scrim,
            hairline: theme.hairline_border,
            elevated_border: theme.elevated_border,
            bright_rim: theme.overlay_border,
            specular_top: theme.specular_rim,
            accent_tint: rgb_to_hsla(c.accent, if is_light { 0.14 } else { 0.18 }),
            accent_border: rgb_to_hsla(c.accent, if is_light { 0.42 } else { 0.40 }),
            danger_tint: rgb_to_hsla(c.danger, if is_light { 0.14 } else { 0.18 }),
            danger_border: rgb_to_hsla(c.danger, if is_light { 0.50 } else { 0.55 }),
            warning_tint: rgb_to_hsla(c.warning, if is_light { 0.16 } else { 0.18 }),
            warning_border: rgb_to_hsla(c.warning, if is_light { 0.55 } else { 0.60 }),
            is_light,
        }
    }

    /// Subtle Z3 card/tab elevation shadow.
    pub(crate) fn z3_shadow(&self) -> Vec<BoxShadow> {
        let color: Hsla = if self.is_light {
            rgba(0x1E243810).into()
        } else {
            rgba(0x00000033).into()
        };
        vec![BoxShadow {
            color,
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    }

    /// Deep Z4 floating overlay shadow (Quick Connect, popovers).
    pub(crate) fn z4_shadow(&self) -> Vec<BoxShadow> {
        if self.is_light {
            vec![
                BoxShadow {
                    color: rgba(0x1E243829).into(),
                    offset: point(px(0.0), px(16.0)),
                    blur_radius: px(40.0),
                    spread_radius: px(0.0),
                    inset: false,
                },
                BoxShadow {
                    color: rgba(0x1E243814).into(),
                    offset: point(px(0.0), px(2.0)),
                    blur_radius: px(8.0),
                    spread_radius: px(0.0),
                    inset: false,
                },
            ]
        } else {
            vec![
                BoxShadow {
                    color: rgba(0x00000073).into(),
                    offset: point(px(0.0), px(16.0)),
                    blur_radius: px(40.0),
                    spread_radius: px(0.0),
                    inset: false,
                },
                BoxShadow {
                    color: rgba(0x00000047).into(),
                    offset: point(px(0.0), px(2.0)),
                    blur_radius: px(8.0),
                    spread_radius: px(0.0),
                    inset: false,
                },
            ]
        }
    }

    /// Deep Z5 blocking modal elevation shadow.
    pub(crate) fn z5_shadow(&self) -> Vec<BoxShadow> {
        let color: Hsla = if self.is_light {
            rgba(0x1E243838).into()
        } else {
            rgba(0x00000094).into()
        };
        vec![BoxShadow {
            color,
            offset: point(px(0.0), px(24.0)),
            blur_radius: px(60.0),
            spread_radius: px(0.0),
            inset: false,
        }]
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

/// Phase 1/2 compatibility stub for the top titlebar (kept intact for `main.rs`).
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
        .bg(glass.z2_chrome)
        .border_b_1()
        .border_color(glass.hairline)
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
                .child("GPUI 0.3 · Acrylic"),
        )
}

/// Phase 1/2 compatibility stub for the bottom status bar (kept intact for `main.rs`).
pub fn render_status_bar(theme_name: &str, opacity: f32, theme: &ResolvedTheme) -> impl IntoElement {
    let glass = GlassTokens::from_theme(theme);
    div()
        .h(px(STATUSBAR_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .bg(glass.z2_chrome)
        .border_t_1()
        .border_color(glass.hairline)
        .text_xs()
        .text_color(theme.text_muted)
        .child("Local Shell · Connected")
        .child(format!(
            "{theme_name} · {:.0}% opacity",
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
