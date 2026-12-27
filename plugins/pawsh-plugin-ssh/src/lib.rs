//! Toggleable built-in SSH plugin (`"pawsh.ssh"`) for Pawsh.
//!
//! Exports both the zero-UI domain plugin ([`SshPlugin`]) and GPUI foreground-thread UI plugin
//! ([`SshUiPlugin`]) backed by a shared `Arc<RwLock<SshSharedState>>` via [`create_plugin`].

pub mod auth_modals;
pub mod ephemeral_tunnel;
pub mod folders;
pub mod host_appearance;
pub mod host_editor;
pub mod host_importer;
pub mod i18n;
pub mod key_manager;
pub mod latency;
pub mod plugin;
pub mod quick_connect;
pub mod session_banner;
pub mod settings_tab;
pub mod sidebar;
pub mod state;
pub mod totp_ui;
pub mod ui_plugin;

pub use ephemeral_tunnel::SshEphemeralTunnelProvider;
pub use folders::{
    FolderTreeNode, MAX_FOLDER_DEPTH, MAX_FOLDER_SEGMENT_LEN, MoveToFolderState,
    SavedHostsFolderTree, SshHostDragPayload, build_folder_tree, collect_all_folder_paths,
    folder_ancestors, folder_leaf_name, migrate_profile_group, normalize_folder_path,
    normalize_optional_folder_path,
};
pub use host_importer::{
    DuplicatePolicy, HostImporterUiState, ImportBanner, ImportFormatChoice, ImportHostsField,
    ImportInputMode, ImportMergeSummary, ImportPreviewEntry,
};
pub use key_manager::{
    CopyIdTarget, GenerateKeyRequest, KeyManagerBanner, KeyManagerBannerTone, KeyManagerField,
    KeyManagerRuntime, KeyManagerTab, KeyManagerUiState, default_ssh_dir,
};
pub use latency::{
    DEFAULT_LATENCY_INTERVAL_SECS, DEFAULT_LATENCY_TIMEOUT_MS, LATENCY_ELEVATED_MAX_MS,
    LATENCY_GOOD_THRESHOLD_MS, LATENCY_INTERVAL_PRESETS, LatencyBadgeColors, LatencyBadgeVariant,
    LatencyTier, LatencyUiSnapshot, SessionLatencySample, SshLatencySettings, SshLatencyTracker,
    ensure_ssh_latency_monitor_task, format_rtt_ms, render_latency_badge,
    resolve_latency_badge_colors,
};
pub use pawsh_ssh;
pub use plugin::{
    SshConfigSyncSettings, SshConfigSyncStatus, SshCredentialSettings, SshPlugin, SshPluginConfig,
    SshRemoteCommandRunner, SshSharedState, SshTransportProvider, ssh_capabilities,
};
pub use quick_connect::{
    SshQuickConnectProvider, build_quick_connect_profile, parse_quick_connect_target,
    profile_matches_query,
};
pub use state::{
    HardwareKeyTouchPrompt, HostAgentChoice, HostAuthChoice, HostCredentialEdit, HostDraftField,
    HostEditorDraft, HostEnvironmentChoice, HostProxyChoice, InputOutcome, SidebarFilterCache,
    SshInputFocus, SshUiMessage, SshUiState, format_certificate_files, format_send_env,
    format_set_env, parse_certificate_files, parse_send_env, parse_set_env, profile_openssh_badges,
    profile_sidebar_subtitle,
};
pub use totp_ui::{TotpLoadError, TotpViewerState};
pub use ui_plugin::SshUiPlugin;

use parking_lot::RwLock;
use pawsh_plugin_api::PawshPlugin;
use pawsh_ssh::CredentialStore;
use pawsh_ui::UiPlugin;
use std::sync::Arc;

/// Stable plugin identifier registered with `PluginHost` and `UiExtensionRegistry`.
pub const PLUGIN_ID: &str = "pawsh.ssh";

/// Preferences drawer tab slug contributed by `"pawsh.ssh"`.
pub const TAB_SSH: &str = "ssh";

/// Overlay ID for the Add / Edit SSH Host Z5 modal.
pub const OVERLAY_HOST_EDITOR: &str = "pawsh.ssh.host_editor";

/// Overlay ID for the Unknown Host / MITM Host Key Verification Z5 modal.
pub const OVERLAY_HOST_KEY: &str = "pawsh.ssh.host_key";

/// Overlay ID for the Interactive Password / Key Passphrase / KBI Z5 modal.
pub const OVERLAY_AUTH: &str = "pawsh.ssh.auth";

/// Overlay ID for the non-blocking FIDO2 / YubiKey touch prompt banner/modal.
pub const OVERLAY_HARDWARE_TOUCH: &str = "pawsh.ssh.hardware_touch";

/// Overlay ID for the live per-host TOTP (RFC 6238) 6/8-digit code & countdown modal.
pub const OVERLAY_TOTP_CODE: &str = "pawsh.ssh.totp_code";

/// Overlay ID for the built-in SSH Key Manager Z5 modal.
pub const OVERLAY_KEY_MANAGER: &str = "pawsh.ssh.key_manager";

/// Overlay ID for the Competitor SSH Host Importer Z5 modal.
pub const OVERLAY_IMPORT_HOSTS: &str = "pawsh.ssh.import_hosts";

/// Overlay ID for the keyboard-accessible "Move to folder…" Z5 modal.
pub const OVERLAY_MOVE_TO_FOLDER: &str = "pawsh.ssh.move_to_folder";

/// Popover ID for the dynamic multi-protocol "New Connection" submenu anchored to the sidebar `+` button.
pub const OVERLAY_NEW_CONNECTION_MENU: &str = "pawsh.ssh.new_connection_menu";

/// Popover ID for the compact multi-protocol "Filter by Type" popover anchored to the sidebar filter button.
pub const OVERLAY_TYPE_FILTER_MENU: &str = "pawsh.ssh.type_filter_menu";

/// Peer plugin ID for SSH SFTP File Manager (`pawsh-plugin-sftp`).
pub const PEER_SFTP_PLUGIN_ID: &str = "pawsh.sftp";

/// Peer plugin ID for SSH Port Forwarding Tunnels (`pawsh-plugin-ssh-tunnels`).
pub const PEER_TUNNELS_PLUGIN_ID: &str = "pawsh.ssh_tunnels";

/// Command ID toggling the SSH & Sessions sidebar (`Cmd+B` / `Ctrl+Shift+B`).
pub const CMD_TOGGLE_SIDEBAR: &str = "ssh.toggle_sidebar";

/// Idempotent command ID ensuring the SSH & Sessions sidebar is open.
pub const CMD_OPEN_SIDEBAR: &str = "ssh.open_sidebar";

/// Command ID opening the New SSH Host modal (`Cmd+Shift+H` / `Ctrl+Shift+H`).
pub const CMD_NEW_HOST: &str = "ssh.new_host";

/// Command ID reconnecting the active disconnected/failed SSH session (`Cmd+Shift+R` / `Ctrl+Shift+R`).
pub const CMD_RECONNECT: &str = "ssh.reconnect";

/// Command ID running a manual two-way sync with `~/.ssh/config`.
pub const CMD_SYNC_SSH_CONFIG: &str = "ssh.sync_config";

/// Command ID opening the built-in SSH Key Manager modal.
pub const CMD_KEY_MANAGER: &str = "pawsh.ssh.key_manager";

/// Command ID opening the Competitor SSH Host Importer wizard modal.
pub const CMD_IMPORT_HOSTS: &str = "pawsh.ssh.import_hosts";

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

/// Creates the concrete paired `(`[`SshPlugin`]`, `[`SshUiPlugin`]`)` backed by an explicit
/// [`CredentialStore`] (useful for deterministic testing).
pub fn create_plugin_with_credential_store(
    credential_store: Arc<dyn CredentialStore>,
) -> (SshPlugin, SshUiPlugin) {
    let shared = Arc::new(RwLock::new(SshSharedState {
        credential_store,
        ..Default::default()
    }));
    create_plugin_with_state(shared)
}

/// Creates the concrete paired `(`[`SshPlugin`]`, `[`SshUiPlugin`]`)` backed by an explicit shared state
/// (useful for tests and custom embedding).
pub fn create_plugin_with_state(shared: Arc<RwLock<SshSharedState>>) -> (SshPlugin, SshUiPlugin) {
    (
        SshPlugin::new(Arc::clone(&shared)),
        SshUiPlugin::new(shared),
    )
}
