//! Toggleable Mosh UDP roaming transport wrapper, Windows WSL fallback, profile manager,
//! and built-in Local Predictive Echo Engine plugin (`"pawsh.mosh"`) for Pawsh.
//!
//! Exports both the zero-UI domain plugin ([`MoshPlugin`]) and GPUI foreground-thread UI plugin
//! ([`MoshUiPlugin`]) backed by a shared `Arc<RwLock<MoshSharedState>>` via [`create_plugin`].

pub mod argv;
pub mod i18n;
pub mod modal;
pub mod model;
pub mod plugin;
pub mod prediction;
pub mod quick_connect;
pub mod settings_tab;
pub mod transport;
pub mod ui_plugin;

pub use argv::{
    MoshCommandSpec, MoshEnvironmentStatus, build_mosh_argv, build_mosh_argv_with_env,
    detect_binary_on_path, detect_mosh_environment, missing_mosh_install_guidance,
    normalize_identity_path_for_wsl,
};
pub use i18n::{MoshCmdKey, MoshKey};
pub use model::{
    MoshPluginConfig, MoshPredictMode, MoshProfile, MoshUdpPortRange, parse_mosh_quick_connect,
    parse_mosh_uri,
};
pub use plugin::{MoshPlugin, MoshSharedState, mosh_capabilities};
pub use prediction::{
    PredictedChar, PredictionDisplayStyle, PredictionMetrics, PredictionThresholds,
    PredictiveEchoEngine, RoamingState,
};
pub use quick_connect::MoshQuickConnectProvider;
pub use transport::{MoshTransport, MoshTransportProvider};
pub use ui_plugin::{MoshDraftField, MoshProfileDraft, MoshUiMsg, MoshUiPlugin, MoshUiState};

use parking_lot::RwLock;
use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::UiPlugin;
use std::sync::Arc;

/// Stable plugin identifier registered with `PluginHost` and `UiExtensionRegistry`.
pub const PLUGIN_ID: &str = "pawsh.mosh";

/// Transport scheme handled by this plugin (`mosh://`).
pub const SCHEME_MOSH: &str = "mosh";

/// Preferences drawer tab slug contributed by `"pawsh.mosh"`.
pub const TAB_MOSH: &str = "mosh";

/// Overlay ID for the Mosh Quick Connect & Profile Editor Z5 modal.
pub const OVERLAY_MOSH_CONNECT: &str = "pawsh.mosh.connect";

/// Command ID opening the Mosh Quick Connect & Profile Editor modal (`Cmd+Alt+M` / `Ctrl+Alt+M`).
pub const CMD_CONNECT: &str = "pawsh.mosh.connect";

/// Command ID prefix opening the Mosh modal pre-populated for a saved profile ID.
pub const CMD_EDIT_PROFILE_PREFIX: &str = "pawsh.mosh:edit:";

/// Command ID prefix deleting a saved Mosh profile by ID.
pub const CMD_DELETE_PROFILE_PREFIX: &str = "pawsh.mosh:delete:";

/// Command ID opening Preferences -> Mosh transport settings.
pub const CMD_SETTINGS: &str = "pawsh.mosh.settings";

/// Creates the paired boxed domain ([`PawshPlugin`]) and UI ([`UiPlugin`]) plugins for
/// `"pawsh.mosh"` sharing a single thread-safe [`MoshSharedState`].
///
/// Performs zero disk, subprocess, or network I/O at construction or activation time; environment
/// probing runs lazily when opening the Mosh modal, settings tab, or launching a session.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let (domain, ui) = create_plugin_pair();
    (Box::new(domain), Box::new(ui))
}

/// Creates the concrete paired `(`[`MoshPlugin`]`, `[`MoshUiPlugin`]`)`.
pub fn create_plugin_pair() -> (MoshPlugin, MoshUiPlugin) {
    let shared = Arc::new(RwLock::new(MoshSharedState::default()));
    create_plugin_with_state(shared)
}

/// Creates the concrete paired plugins backed by an explicit shared state (useful for tests).
pub fn create_plugin_with_state(
    shared: Arc<RwLock<MoshSharedState>>,
) -> (MoshPlugin, MoshUiPlugin) {
    (
        MoshPlugin::new(Arc::clone(&shared)),
        MoshUiPlugin::new(shared),
    )
}
