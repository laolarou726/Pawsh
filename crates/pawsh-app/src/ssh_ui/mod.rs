//! SSH UI overlays: Quick Connect / Command Palette (`Cmd/Ctrl+K`), Add/Edit SSH Host
//! form, unknown/changed host-key fingerprint confirmation modal, and interactive password /
//! passphrase / keyboard-interactive auth dialogs.
//!
//! Phase 2 (`ui-ssh`) owns this directory.

use crate::theme_runtime::ResolvedTheme;
use gpui::{IntoElement, ParentElement, Styled, div, px};

/// Stub Quick Connect modal placeholder.
pub fn render_quick_connect_stub(theme: &ResolvedTheme) -> impl IntoElement {
    div()
        .p(px(16.0))
        .rounded(px(10.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(theme.border)
        .text_sm()
        .text_color(theme.text)
        .child("Quick Connect / SSH Prompts (Phase 2 module)")
}
