//! Cross-platform pure-Rust Serial Port transport plugin (`"pawsh.serial"`) for Pawsh.
//!
//! Exports both the zero-UI domain plugin ([`SerialPlugin`]) and GPUI foreground-thread UI plugin
//! ([`SerialUiPlugin`]) backed by a shared `Arc<RwLock<SerialSharedState>>` via [`create_plugin`].

pub mod config;
pub mod hex;
pub mod i18n;
pub mod plugin;
pub mod quick_connect;
pub mod sys;
pub mod transport;
pub mod ui_plugin;

pub use config::{
    DataBits, DiscoveredSerialPort, FlowControl, LineEnding, MAX_BAUD_RATE, MIN_BAUD_RATE, Parity,
    SERIAL_TRANSPORT_ID, STANDARD_BAUD_RATES, SerialConfigError, SerialPluginConfig, SerialProfile,
    StopBits, format_windows_device_path, is_unix_serial_path, is_windows_com_name,
    normalize_port_name, parse_serial_uri, validate_baud_rate,
};
pub use hex::{
    HEX_DUMP_ROW_BYTES, HexDumpFormatter, HexParseError, format_hex_row, parse_hex_send,
};
pub use i18n::{SerialCmdKey, SerialKey};
pub use plugin::{SerialPlugin, SerialSharedState, serial_capabilities};
pub use quick_connect::SerialQuickConnectProvider;
pub use sys::{OsSerialPort, discover_serial_ports};
pub use transport::{
    SERIAL_CONTROL_KIND, SERIAL_EVENT_STATUS, SerialPluginEvent, SerialSessionStatus,
    SerialTransport, SerialTransportControl, SerialTransportProvider,
};
pub use ui_plugin::{SerialDraftState, SerialInputFocus, SerialUiMsg, SerialUiPlugin};

use parking_lot::RwLock;
use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::UiPlugin;
use std::sync::Arc;

/// Stable plugin identifier registered with `PluginHost` and `UiExtensionRegistry`.
pub const PLUGIN_ID: &str = "pawsh.serial";

/// Preferences drawer tab slug contributed by `"pawsh.serial"`.
pub const TAB_SERIAL: &str = "serial";

/// Overlay ID for the Serial Port Connection & Saved Profiles Z5 modal.
pub const OVERLAY_SERIAL_PANEL: &str = "pawsh.serial.panel";

/// Command ID opening the Serial Port connection & settings modal.
pub const CMD_OPEN_PANEL: &str = "pawsh.serial.open_panel";

/// Command ID toggling canonical Hex+ASCII display on the active serial session.
pub const CMD_TOGGLE_HEX_MODE: &str = "pawsh.serial.toggle_hex_mode";

/// Command ID toggling live DTR signal on the active serial session.
pub const CMD_TOGGLE_DTR: &str = "pawsh.serial.toggle_dtr";

/// Command ID toggling live RTS signal on the active serial session.
pub const CMD_TOGGLE_RTS: &str = "pawsh.serial.toggle_rts";

/// Command ID refreshing locally discovered COM / tty serial ports.
pub const CMD_REFRESH_PORTS: &str = "pawsh.serial.refresh_ports";

/// Embedded SVG icon asset path registered in [`pawsh_ui::PawshAssets`] during `init()`.
pub const ICON_SERIAL_PATH: &str = "icons/serial-port.svg";

/// Crisp 24×24 Lucide-style DB9 / serial port vector SVG icon.
pub const ICON_SERIAL_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M5 6h14a2 2 0 0 1 1.94 2.48l-1.2 5A3 3 0 0 1 16.82 16H7.18a3 3 0 0 1-2.92-2.52l-1.2-5A2 2 0 0 1 5 6Z"/><path d="M7.5 10h.01"/><path d="M10.5 10h.01"/><path d="M13.5 10h.01"/><path d="M16.5 10h.01"/><path d="M9 13h.01"/><path d="M12 13h.01"/><path d="M15 13h.01"/><path d="M9 16v3"/><path d="M15 16v3"/></svg>"##;

/// Creates the paired boxed domain ([`PawshPlugin`]) and UI ([`UiPlugin`]) plugins for
/// `"pawsh.serial"` sharing a single thread-safe [`SerialSharedState`].
///
/// Construction and activation perform zero synchronous OS port scanning or I/O; discovery runs
/// lazily on panel open, manual refresh, or first Quick Connect search.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let (domain, ui) = create_plugin_pair();
    (Box::new(domain), Box::new(ui))
}

/// Creates the concrete paired `(`[`SerialPlugin`]`, `[`SerialUiPlugin`]`)` sharing fresh state.
pub fn create_plugin_pair() -> (SerialPlugin, SerialUiPlugin) {
    let shared = Arc::new(RwLock::new(SerialSharedState::default()));
    (
        SerialPlugin::new(Arc::clone(&shared)),
        SerialUiPlugin::new(shared),
    )
}
