//! Pure-Rust RFC 854 Telnet & Raw TCP transport plugin (`"pawsh.telnet"`) for Pawsh.
//!
//! Exports both the zero-UI domain plugin ([`TelnetPlugin`]) and GPUI foreground-thread UI plugin
//! ([`TelnetUiPlugin`]) backed by a shared `Arc<RwLock<TelnetSharedState>>` via [`create_plugin`].

pub mod config;
pub mod hex;
pub mod i18n;
pub mod iac;
pub mod plugin;
pub mod quick_connect;
pub mod transport;
pub mod ui_plugin;

pub use config::{
    DEFAULT_CONNECT_TIMEOUT_SECS, DEFAULT_KEEPALIVE_SECS, DEFAULT_TELNET_PORT, DEFAULT_TERM_TYPE,
    LineEnding, LocalEchoMode, TCP_TRANSPORT_ID, TELNET_TRANSPORT_ID, TelnetConfigError,
    TelnetPluginConfig, TelnetProfile, TransportMode, parse_telnet_or_tcp_uri,
};
pub use hex::{
    HEX_DUMP_ROW_BYTES, HexDumpFormatter, HexParseError, format_hex_row, parse_hex_send,
};
pub use i18n::{TelnetCmdKey, TelnetKey};
pub use iac::{
    AYT, BRK, DO, DONT, IAC, IacProcessOutput, NOP, OPT_BINARY, OPT_ECHO, OPT_NAWS, OPT_SGA,
    OPT_TTYPE, SB, SE, TTYPE_IS, TTYPE_SEND, TelnetIacMachine, TelnetNegotiationState, WILL, WONT,
    encode_naws, encode_ttype_is, escape_telnet_data, iac_ayt, iac_break, iac_nop,
};
pub use plugin::{TelnetPlugin, TelnetSharedState, telnet_capabilities};
pub use quick_connect::TelnetQuickConnectProvider;
pub use transport::{
    RawTcpTransportProvider, TELNET_CONTROL_KIND, TELNET_EVENT_STATUS, TelnetPluginEvent,
    TelnetSessionStatus, TelnetTcpTransport, TelnetTransportControl, TelnetTransportProvider,
};
pub use ui_plugin::{TelnetDraftState, TelnetInputFocus, TelnetUiMsg, TelnetUiPlugin};

use parking_lot::RwLock;
use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::UiPlugin;
use std::sync::Arc;

/// Stable plugin identifier registered with `PluginHost` and `UiExtensionRegistry`.
pub const PLUGIN_ID: &str = "pawsh.telnet";

/// Preferences drawer tab slug contributed by `"pawsh.telnet"`.
pub const TAB_TELNET: &str = "telnet";

/// Overlay ID for the Telnet & Raw TCP Connection + Saved Hosts Z5 modal.
pub const OVERLAY_TELNET_CONNECT: &str = "pawsh.telnet.connect";

/// Command ID opening the Telnet Connection dialog (Telnet mode pre-selected).
pub const CMD_CONNECT: &str = "pawsh.telnet.connect";

/// Command ID opening the Raw TCP Connection dialog (Raw TCP mode pre-selected).
pub const CMD_CONNECT_RAW_TCP: &str = "pawsh.telnet.connect_raw_tcp";

/// Command ID cycling Local Echo (`Auto` / `On` / `Off`) on the active Telnet or Raw TCP session.
pub const CMD_TOGGLE_LOCAL_ECHO: &str = "pawsh.telnet.toggle_local_echo";

/// Command ID toggling Hex View mode on the active Telnet or Raw TCP session.
pub const CMD_TOGGLE_HEX_MODE: &str = "pawsh.telnet.toggle_hex_mode";

/// Embedded SVG icon asset path registered in [`pawsh_ui::PawshAssets`] during `init()`.
pub const ICON_TELNET_PATH: &str = "icons/telnet-socket.svg";

/// Crisp 24×24 Lucide-style network socket / terminal wire SVG icon.
pub const ICON_TELNET_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="14" x="3" y="3" rx="2"/><path d="M7 9l3 2.5L7 14"/><path d="M13 14h4"/><path d="M12 17v4"/><path d="M8 21h8"/></svg>"##;

/// Creates the paired boxed domain ([`PawshPlugin`]) and UI ([`UiPlugin`]) plugins for
/// `"pawsh.telnet"` sharing a single thread-safe [`TelnetSharedState`].
///
/// Construction performs zero network or disk I/O.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let (domain, ui) = create_plugin_pair();
    (Box::new(domain), Box::new(ui))
}

/// Creates the concrete paired `(`[`TelnetPlugin`]`, `[`TelnetUiPlugin`]`)` sharing fresh state.
pub fn create_plugin_pair() -> (TelnetPlugin, TelnetUiPlugin) {
    let shared = Arc::new(RwLock::new(TelnetSharedState::default()));
    (
        TelnetPlugin::new(Arc::clone(&shared)),
        TelnetUiPlugin::new(shared),
    )
}
