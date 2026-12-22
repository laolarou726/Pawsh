//! Toggleable Multiplexer Plugin (`"pawsh.mux"`, feature `plugin-mux`) for Pawsh:
//!
//! 1. **iTerm2-style `tmux -CC` Control Mode Integration** ([`tmux_protocol`], [`tmux_adapter`]):
//!    - Streaming line-buffered protocol parser (`%begin`/`%end`/`%error`, `%output` with exact
//!      `\NNN` octal unescaping, `%extended-output`, `%window-*`, `%layout-change`, `%session-*`,
//!      `%pause`/`%continue`, `%exit`)
//!    - Native tmux layout string (`{...}` horizontal / `[...]` vertical) -> [`pawsh_core::LayoutNode`]
//!    - Bidirectional [`TmuxControlAdapter`] translating UI actions into `send-keys -H`,
//!      `refresh-client -C`, `new-window`, `split-window -h/-v`, `kill-pane`, `detach-client`
//! 2. **Headless Persistent `pawsh-mux-server` Daemon Engine** ([`daemon`]):
//!    - Pure-Rust length-prefixed JSON IPC protocol over Unix domain sockets (`#[cfg(unix)]`) or
//!      authenticated loopback TCP (`#[cfg(windows)]` default, cross-platform)
//!    - Multi-client attach/detach, ring-buffered scrollback replay, and persistent `portable-pty`
//!      session ownership
//! 3. **Transports, Quick Connect & Bilingual UI** ([`transport`], [`plugin`], [`ui_plugin`]):
//!    - `tmux-cc://` and `mux://` [`pawsh_plugin_api::TransportProvider`]s
//!    - Bilingual (`en` + `zh-CN`) status bar badge, Control Panel modal, and Settings tab
//!    - Entry point [`create_plugin`] returning `(Box<dyn PawshPlugin>, Box<dyn UiPlugin>)`

pub mod daemon;
pub mod i18n;
pub mod panel;
pub mod plugin;
pub mod tmux_adapter;
pub mod tmux_protocol;
pub mod transport;
pub mod ui_plugin;

pub use daemon::{
    BackendEvent, CreateSessionParams, DEFAULT_SCROLLBACK_BYTES, EchoLoopbackFactory,
    MAX_MUX_FRAME_BYTES, MuxClient, MuxClientEvent, MuxDaemonError, MuxEndpoint,
    MuxProtocolMessage, MuxServer, MuxServerConfig, MuxSessionBackend, MuxSessionFactory,
    MuxSessionInfo, PortablePtyFactory, ScrollbackRingBuffer, constant_time_eq,
    generate_auth_token, read_frame, write_frame,
};
pub use i18n::{MuxCmdKey, MuxKey};
pub use plugin::{MuxPlugin, MuxSessionRuntimeInfo, MuxSharedState, mux_capabilities};
pub use tmux_adapter::{
    NativeMuxSyncEvent, TmuxControlAdapter, TmuxPaneMapper, TmuxWindowState, encode_send_keys_hex,
    escape_tmux_arg,
};
pub use tmux_protocol::{
    TmuxControlParser, TmuxEvent, TmuxLayoutError, TmuxLayoutNode, TmuxPaneId, TmuxSessionId,
    TmuxWindowId, parse_pane_id, parse_session_id, parse_tmux_layout, parse_window_id,
    unescape_tmux_octal,
};
pub use transport::{
    CONTROL_MUX_DETACH, CONTROL_MUX_NEW_WINDOW, CONTROL_MUX_SPLIT, EVENT_TMUX_SYNC, MuxMode,
    MuxPluginConfig, MuxQuickConnectProvider, MuxSavedProfile, PawshMuxTarget, PawshMuxTransport,
    PawshMuxTransportProvider, TmuxCcTarget, TmuxCcTransport, TmuxCcTransportProvider,
    is_valid_session_name, parse_mux_uri, parse_tmux_cc_uri,
};
pub use ui_plugin::{MuxDraftField, MuxPanelDraft, MuxUiMsg, MuxUiPlugin, MuxUiState};

use parking_lot::RwLock;
use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::UiPlugin;
use std::sync::Arc;

/// Stable plugin identifier registered with `PluginHost` and `UiExtensionRegistry`.
pub const PLUGIN_ID: &str = "pawsh.mux";

/// Transport scheme handled for `tmux -CC` control-mode sessions (`tmux-cc://...`).
pub const SCHEME_TMUX_CC: &str = "tmux-cc";

/// Transport scheme handled for persistent `pawsh-mux-server` sessions (`mux://...`).
pub const SCHEME_MUX: &str = "mux";

/// Preferences drawer tab slug contributed by `"pawsh.mux"`.
pub const TAB_MUX: &str = "mux";

/// Overlay ID for the Multiplexer Control Panel Z5 modal.
pub const OVERLAY_MUX_PANEL: &str = "pawsh.mux.panel";

/// Command ID opening the Multiplexer Control Panel (`Cmd+Alt+X` / `Ctrl+Alt+X`).
pub const CMD_OPEN_PANEL: &str = "pawsh.mux.open_panel";

/// Command ID opening the panel focused on attaching a `tmux -CC` control-mode session.
pub const CMD_ATTACH_TMUX_CC: &str = "pawsh.mux.attach_tmux_cc";

/// Command ID detaching cleanly from the active `tmux -CC` or `pawsh-mux-server` session.
pub const CMD_DETACH: &str = "pawsh.mux.detach";

/// Creates the paired boxed domain ([`PawshPlugin`]) and UI ([`UiPlugin`]) plugins for
/// `"pawsh.mux"` sharing a single thread-safe [`MuxSharedState`].
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let (domain, ui) = create_plugin_pair();
    (Box::new(domain), Box::new(ui))
}

/// Creates the concrete paired `(`[`MuxPlugin`]`, `[`MuxUiPlugin`]`)`.
pub fn create_plugin_pair() -> (MuxPlugin, MuxUiPlugin) {
    let shared = Arc::new(RwLock::new(MuxSharedState::default()));
    create_plugin_with_state(shared)
}

/// Creates the concrete paired plugins backed by an explicit shared state (useful for tests).
pub fn create_plugin_with_state(shared: Arc<RwLock<MuxSharedState>>) -> (MuxPlugin, MuxUiPlugin) {
    (
        MuxPlugin::new(Arc::clone(&shared)),
        MuxUiPlugin::new(shared),
    )
}
