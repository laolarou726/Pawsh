//! GPU-accelerated terminal grid canvas element and input handler.
//!
//! Phase 2 (`term-canvas` / UI worker) implements custom `gpui::Element` batched cell
//! background & glyph painting, cursor shapes, mouse selection, scrollback wheel handling,
//! and keyboard-to-VT input forwarding.

use crate::theme_runtime::ResolvedTheme;
use gpui::{IntoElement, ParentElement, Styled, div, px};
use pawsh_core::TerminalSnapshot;

/// Renders a placeholder terminal viewport surface until Phase 2 replaces it with the
/// custom batched `gpui::Element` terminal canvas.
pub fn render_terminal_placeholder(
    snapshot: &TerminalSnapshot,
    theme: &ResolvedTheme,
) -> impl IntoElement {
    let dims = format!("{} × {}", snapshot.size.cols, snapshot.size.rows);
    div()
        .size_full()
        .flex()
        .flex_col()
        .justify_center()
        .items_center()
        .gap(px(8.0))
        .p(px(theme.acrylic.terminal_padding))
        .bg(theme.term_bg)
        .text_color(theme.term_fg)
        .child(
            div()
                .text_sm()
                .text_color(theme.accent)
                .child("Pawsh Terminal Canvas Ready"),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child(format!("Grid {dims} · Acrylic Vibrancy Active")),
        )
}
