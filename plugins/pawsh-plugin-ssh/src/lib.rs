//! Toggleable built-in SSH plugin (`"pawsh.ssh"`) for Pawsh.
//!
//! Exports both the zero-UI domain plugin ([`SshPlugin`]) and GPUI foreground-thread UI plugin
//! ([`SshUiPlugin`]) backed by a shared `Arc<RwLock<SshSharedState>>` via [`create_plugin`].

pub mod auth_modals;
pub mod host_editor;
pub mod plugin;
pub mod quick_connect;
pub mod sidebar;
pub mod state;
pub mod ui_plugin;

pub use plugin::{
    SshPlugin, SshPluginConfig, SshSharedState, SshTransportProvider, ssh_capabilities,
};
pub use quick_connect::{
    SshQuickConnectProvider, build_quick_connect_profile, parse_quick_connect_target,
    profile_matches_query,
};
pub use state::{
    HostAuthChoice, HostDraftField, HostEditorDraft, InputOutcome, SidebarFilterCache,
    SshInputFocus, SshUiMessage, SshUiState,
};
pub use ui_plugin::SshUiPlugin;

use parking_lot::RwLock;
use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::UiPlugin;
use std::sync::Arc;

/// Stable plugin identifier registered with `PluginHost` and `UiExtensionRegistry`.
pub const PLUGIN_ID: &str = "pawsh.ssh";

/// Overlay ID for the Add / Edit SSH Host Z5 modal.
pub const OVERLAY_HOST_EDITOR: &str = "pawsh.ssh.host_editor";

/// Overlay ID for the Unknown Host / MITM Host Key Verification Z5 modal.
pub const OVERLAY_HOST_KEY: &str = "pawsh.ssh.host_key";

/// Overlay ID for the Interactive Password / Key Passphrase / KBI Z5 modal.
pub const OVERLAY_AUTH: &str = "pawsh.ssh.auth";

/// Command ID toggling the SSH & Sessions sidebar (`Cmd+B` / `Ctrl+Shift+B`).
pub const CMD_TOGGLE_SIDEBAR: &str = "ssh.toggle_sidebar";

/// Command ID opening the New SSH Host modal (`Cmd+Shift+H` / `Ctrl+Shift+H`).
pub const CMD_NEW_HOST: &str = "ssh.new_host";

/// Command ID reconnecting the active disconnected/failed SSH session (`Cmd+Shift+R` / `Ctrl+Shift+R`).
pub const CMD_RECONNECT: &str = "ssh.reconnect";

/// CLI flag forcing the SSH sidebar visible on launch.
pub const CLI_OPEN_SIDEBAR: &str = "--open-sidebar";

/// CLI flag hiding the SSH sidebar on launch.
pub const CLI_NO_SIDEBAR: &str = "--no-sidebar";

/// Creates the paired boxed domain ([`PawshPlugin`]) and UI ([`UiPlugin`]) plugins for `"pawsh.ssh"`
/// sharing a single thread-safe [`SshSharedState`].
///
/// Performs zero disk or network I/O at construction time; `~/.ssh/config` is loaded lazily
/// only when [`PawshPlugin::activate`] runs.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let (domain, ui) = create_plugin_pair();
    (Box::new(domain), Box::new(ui))
}

/// Creates the concrete paired `(`[`SshPlugin`]`, `[`SshUiPlugin`]`)` sharing a fresh [`SshSharedState`].
pub fn create_plugin_pair() -> (SshPlugin, SshUiPlugin) {
    let shared = Arc::new(RwLock::new(SshSharedState::default()));
    create_plugin_with_state(shared)
}

/// Creates the concrete paired `(`[`SshPlugin`]`, `[`SshUiPlugin`]`)` backed by an explicit shared state
/// (useful for tests and custom embedding).
pub fn create_plugin_with_state(shared: Arc<RwLock<SshSharedState>>) -> (SshPlugin, SshUiPlugin) {
    (SshPlugin::new(Arc::clone(&shared)), SshUiPlugin::new(shared))
}
