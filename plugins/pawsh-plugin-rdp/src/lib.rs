//! High-performance, settings-adjustable pure-Rust RDP connection plugin (`"pawsh.rdp"`) for Pawsh.
//!
//! Exports both the zero-UI domain plugin ([`RdpPlugin`]) and GPUI foreground-thread UI plugin
//! ([`RdpUiPlugin`]) backed by a shared `Arc<RwLock<RdpSharedState>>` via [`create_plugin`].

pub mod config;
pub mod connect_modal;
pub mod gateway;
pub mod i18n;
pub mod live_controls;
pub mod multi_monitor;
pub mod plugin;
pub mod prompt_modal;
pub mod quick_connect;
pub mod rdp;
pub mod rdpdr;
pub mod rdpsnd;
pub mod settings_tab;
pub mod ui_plugin;
pub mod via_ssh;

pub use config::{
    DEFAULT_CONNECT_TIMEOUT_SECS, DEFAULT_DPI_SCALE_PERCENT, DEFAULT_RDP_PORT, DEFAULT_TARGET_FPS,
    DPI_SCALE_PRESETS, EXTRA_AUDIO_MUTED, FPS_PRESETS, RdpAudioMode, RdpBulkCompression,
    RdpColorDepth, RdpConfigError, RdpExperienceFlags, RdpGraphicsPipeline, RdpKeyboardMode,
    RdpKnownHost, RdpLiveRuntimeSettings, RdpNetworkPreset, RdpPluginConfig, RdpProfile,
    RdpReconnectPolicy, RdpResolutionMode, RdpResolutionPreset, RdpSecurityProtocol,
    RdpTlsCertPolicy, clamp_rdp_dimensions, parse_rdp_uri,
};
pub use gateway::{
    DEFAULT_RDG_PORT, RdgConnectParams, RdgCredentialVault, RdgError, RdgTunnelStream,
    RdpGatewayConfig, TsguPacket, gateway_credential_key, gateway_launch_secret_key,
};
pub use i18n::{RdpCmdKey, RdpKey};
pub use multi_monitor::{
    MAX_RDP_MONITORS, MonitorDef, RdpMonitorLayoutError, RdpMonitorLayoutMode, RdpMonitorSpec,
};
pub use plugin::{
    ActiveRdpPrompt, RdpCredentialSubmission, RdpPlugin, RdpSharedState, rdp_capabilities,
};
pub use quick_connect::RdpQuickConnectProvider;
pub use rdp::session::{RdpPluginEvent, RdpSession, RdpSessionDiagnostics, RdpSessionProvider};
pub use rdp::tls::{TlsCertPromptInfo, TlsTrustDecision};
pub use rdpdr::{
    DEFAULT_DRIVE_SHARE_NAME, MAX_RDPDR_IO_CHUNK_BYTES, PawshRdpdrProcessor,
    RdpDriveRedirectConfig, RdpdrError, RdpdrSharedState, SandboxedDriveRoot,
};
pub use rdpsnd::{
    AudioFormat, AudioSink, AudioSinkStats, BufferedAudioSink, NullAudioSink, PawshRdpsndProcessor,
    PcmAudioFrame, RdpAudioShared, RdpsndError, RdpsndPdu,
};
pub use ui_plugin::{RdpInputFocus, RdpProfileDraft, RdpPromptInputState, RdpUiMsg, RdpUiPlugin};

use parking_lot::RwLock;
use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::UiPlugin;
use std::sync::Arc;

/// Stable plugin identifier registered in `PluginHost` and `config.toml`.
pub const PLUGIN_ID: &str = "pawsh.rdp";

/// Transport scheme handled by this plugin (`rdp://...`).
pub const SCHEME_RDP: &str = "rdp";

/// Command ID: open the RDP Connect / Saved Profiles modal (`Cmd+Alt+Y` / `Ctrl+Alt+Y`).
pub const CMD_OPEN_CONNECT: &str = "pawsh.rdp.open_connect";

/// Command ID prefix: open the RDP Connect modal pre-populated for a saved profile ID.
pub const CMD_EDIT_PROFILE_PREFIX: &str = "pawsh.rdp:edit:";

/// Command ID prefix: delete a saved RDP profile by ID.
pub const CMD_DELETE_PROFILE_PREFIX: &str = "pawsh.rdp:delete:";

/// Command ID: open the RDP global preferences tab.
pub const CMD_SETTINGS: &str = "pawsh.rdp.settings";

/// Overlay ID for the RDP connection & profile manager Z5 modal.
pub const OVERLAY_RDP_CONNECT: &str = "pawsh.rdp.connect_modal";

/// Overlay ID for interactive RDP credentials / TLS TOFU certificate verification Z5 modal.
pub const OVERLAY_RDP_PROMPT: &str = "pawsh.rdp.prompt_modal";

/// Settings tab slug in Core's Preferences drawer (`SettingsNavGroup::Remote`).
pub const TAB_RDP: &str = "rdp";

/// Creates the paired boxed domain ([`PawshPlugin`]) and UI ([`UiPlugin`]) plugins for
/// `"pawsh.rdp"` sharing a single thread-safe [`RdpSharedState`].
///
/// Performs zero disk or network I/O at construction time.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let (domain, ui) = create_plugin_pair();
    (Box::new(domain), Box::new(ui))
}

/// Creates the concrete paired `(`[`RdpPlugin`]`, `[`RdpUiPlugin`]`)` sharing fresh state.
pub fn create_plugin_pair() -> (RdpPlugin, RdpUiPlugin) {
    let shared = Arc::new(RwLock::new(RdpSharedState::default()));
    create_plugin_with_state(shared)
}

/// Creates the concrete paired plugins backed by an explicit shared state (useful for tests).
pub fn create_plugin_with_state(shared: Arc<RwLock<RdpSharedState>>) -> (RdpPlugin, RdpUiPlugin) {
    (
        RdpPlugin::new(Arc::clone(&shared)),
        RdpUiPlugin::new(shared),
    )
}
