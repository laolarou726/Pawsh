//! SSH UI overlays & sidebar: collapsible 264px SSH/Sessions sidebar, Quick Connect &
//! Command Palette (`Cmd/Ctrl+Shift+K`), Add/Edit SSH Host modal, and Z5 security dialogs
//! for host-key verification and interactive SSH authentication.

pub mod auth_modals;
pub mod host_editor;
pub mod quick_connect;
pub mod sidebar;
pub mod state;

use crate::theme_runtime::ResolvedTheme;
use gpui::{App, IntoElement, ParentElement, Styled, Window, div, px};
use std::rc::Rc;

pub use auth_modals::{render_auth_modal, render_host_key_modal};
pub use host_editor::render_host_editor_modal;
pub use quick_connect::render_quick_connect_modal;
pub use sidebar::{ActiveSessionItem, SidebarProps, render_ssh_sidebar};
pub use state::{
    HostAuthChoice, HostDraftField, HostEditorDraft, QuickCommand, QuickConnectItem,
    SshInputFocus, SshUiAction, SshUiState, build_quick_connect_items,
    parse_quick_connect_target, profile_matches_query,
};

/// Shared callback signature for dispatching [`SshUiAction`] events back to `PawshApp`.
pub type SshUiActionHandler = Rc<dyn Fn(SshUiAction, &mut Window, &mut App) + 'static>;

/// Wraps a closure in an [`SshUiActionHandler`].
pub fn ssh_ui_handler(
    f: impl Fn(SshUiAction, &mut Window, &mut App) + 'static,
) -> SshUiActionHandler {
    Rc::new(f)
}

/// Phase 1/2 compatibility stub for the Quick Connect overlay (kept intact for `main.rs`).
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
