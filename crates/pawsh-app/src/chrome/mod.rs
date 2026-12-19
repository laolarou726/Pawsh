//! Workspace window chrome: unified custom titlebar, frosted tab bar, collapsible
//! SSH/sessions sidebar, recursive split-pane container, and compact bottom status bar.
//!
//! Phase 2 (`ui-chrome`) expands this directory into dedicated submodules (`titlebar.rs`,
//! `tab_bar.rs`, `sidebar.rs`, `split_view.rs`, `status_bar.rs`).

use crate::theme_runtime::ResolvedTheme;
use gpui::{IntoElement, ParentElement, Styled, div, px};

/// Placeholder top glass titlebar + tab strip rendered by the initial GPUI skeleton.
pub fn render_titlebar(title: &str, theme: &ResolvedTheme) -> impl IntoElement {
    // macOS reserves left padding for native traffic-light window buttons.
    #[cfg(target_os = "macos")]
    let left_pad = px(78.0);
    #[cfg(not(target_os = "macos"))]
    let left_pad = px(14.0);

    div()
        .h(px(38.0))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .pl(left_pad)
        .pr(px(14.0))
        .bg(theme.chrome_bg)
        .border_b_1()
        .border_color(theme.border)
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

/// Placeholder compact bottom status bar.
pub fn render_status_bar(theme_name: &str, opacity: f32, theme: &ResolvedTheme) -> impl IntoElement {
    div()
        .h(px(26.0))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .bg(theme.chrome_bg)
        .border_t_1()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.text_muted)
        .child("Local Shell · Connected")
        .child(format!(
            "{theme_name} · {:.0}% opacity",
            opacity * 100.0
        ))
}
