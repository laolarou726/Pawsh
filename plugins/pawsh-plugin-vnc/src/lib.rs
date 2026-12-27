//! High-performance pure-Rust RFB 3.8 VNC remote desktop plugin (`"pawsh.vnc"`) for Pawsh.
//!
//! Exports both the zero-UI domain plugin ([`VncPlugin`]) and GPUI foreground-thread UI plugin
//! ([`VncUiPlugin`]) backed by a shared `Arc<RwLock<VncSharedState>>` via [`create_plugin`].

pub mod config;
pub mod i18n;
pub mod plugin;
pub mod quick_connect;
pub mod rfb;
mod ui_insecure_auth;
pub mod ui_plugin;
pub mod via_ssh;

pub use config::{
    DEFAULT_COMPRESSION_LEVEL, DEFAULT_CONNECT_TIMEOUT_SECS, DEFAULT_JPEG_QUALITY,
    DEFAULT_KEEPALIVE_SECS, DEFAULT_TARGET_FPS, DEFAULT_VNC_PORT, EXTRA_CONTINUOUS_UPDATES,
    EXTRA_ENCODING_PRESET, EXTRA_JPEG_ENABLED, EXTRA_KEEPALIVE_SECS, EXTRA_KEYBOARD_MODE,
    EXTRA_PIXEL_FORMAT, VNC_TRANSPORT_ID, VNCS_TRANSPORT_ID, VncConfigError, VncEncodingPreset,
    VncKeyboardMode, VncLiveConfig, VncPixelFormatPreset, VncPluginConfig, VncProfile,
    VncSecurityMode, VncTlsCertPolicy, normalize_vnc_port_or_display, parse_vnc_uri,
};
pub use i18n::{VncCmdKey, VncKey};
pub use plugin::{
    VNC_EVENT_AUTH_PROMPT, VNC_EVENT_INSECURE_AUTH_DISMISSED, VNC_EVENT_INSECURE_AUTH_PROMPT,
    VNC_EVENT_TLS_CERT_PROMPT, VncAuthPromptRequest, VncDesktopSessionProvider,
    VncInsecureAuthDismissedEvent, VncInsecureAuthPromptRequest, VncLiveSessionInfo, VncPlugin,
    VncPromptBroker, VncSharedState, VncTlsCertPromptRequest, vnc_capabilities,
};
pub use quick_connect::VncQuickConnectProvider;
pub use rfb::auth::{DEFAULT_INSECURE_AUTH_PROMPT_TIMEOUT, InsecureAuthDecision};
pub use ui_plugin::{VncDraftState, VncInputFocus, VncUiMsg, VncUiPlugin};

use parking_lot::RwLock;
use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::UiPlugin;
use std::sync::Arc;

/// Stable plugin identifier registered with `PluginHost` and `UiExtensionRegistry`.
pub const PLUGIN_ID: &str = "pawsh.vnc";

/// Preferences drawer tab slug contributed by `"pawsh.vnc"`.
pub const TAB_VNC: &str = "vnc";

/// Overlay ID for the VNC Connection & Saved Hosts Z5 modal.
pub const OVERLAY_VNC_CONNECT: &str = "pawsh.vnc.connect";

/// Overlay ID for the interactive VNC Authentication Z5 modal.
pub const OVERLAY_VNC_AUTH: &str = "pawsh.vnc.auth";

/// Overlay ID for the interactive VNC TLS TOFU Certificate Verification Z5 modal.
pub const OVERLAY_VNC_TLS_CERT: &str = "pawsh.vnc.tls_cert";

/// Overlay ID for the interactive VNC Unencrypted-Authentication Warning Z5 modal.
pub const OVERLAY_VNC_INSECURE_AUTH: &str = "pawsh.vnc.insecure_auth";

/// Command ID opening the VNC Connection & Saved Hosts modal (`Cmd+Alt+V` / `Ctrl+Alt+V`).
pub const CMD_OPEN_CONNECT: &str = "pawsh.vnc.open_connect";

/// Command ID prefix opening the VNC Connection modal pre-populated for a saved host ID.
pub const CMD_EDIT_HOST_PREFIX: &str = "pawsh.vnc:edit:";

/// Command ID prefix deleting a saved VNC host by ID.
pub const CMD_DELETE_HOST_PREFIX: &str = "pawsh.vnc:delete:";

/// Command ID opening the VNC Preferences settings tab.
pub const CMD_SETTINGS: &str = "pawsh.vnc.settings";

/// Creates the paired boxed domain ([`PawshPlugin`]) and UI ([`UiPlugin`]) plugins for
/// `"pawsh.vnc"` sharing a single thread-safe [`VncSharedState`].
///
/// Construction performs zero network or disk I/O.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let (domain, ui) = create_plugin_pair();
    (Box::new(domain), Box::new(ui))
}

/// Creates the concrete paired `(`[`VncPlugin`]`, `[`VncUiPlugin`]`)` sharing fresh state.
pub fn create_plugin_pair() -> (VncPlugin, VncUiPlugin) {
    let shared = Arc::new(RwLock::new(VncSharedState::default()));
    (
        VncPlugin::new(Arc::clone(&shared)),
        VncUiPlugin::new(shared),
    )
}
