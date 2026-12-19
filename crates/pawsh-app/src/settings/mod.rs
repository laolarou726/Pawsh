//! Live Theme & Color Settings panel (Themes, Colors, Acrylic & Appearance, Typography).
//!
//! Phase 2 (`ui-settings`) owns this directory and implements live color editing,
//! opacity sliders, preset switching, duplication, and export/import.

use crate::theme_runtime::ResolvedTheme;
use gpui::{IntoElement, ParentElement, Styled, div, px};

/// Stub settings overlay banner rendered when `ActiveModal::Settings` is active.
pub fn render_settings_stub(theme: &ResolvedTheme) -> impl IntoElement {
    div()
        .p(px(16.0))
        .rounded(px(10.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(theme.border)
        .text_sm()
        .text_color(theme.text)
        .child("Theme & Color Settings (Phase 2 module)")
}
