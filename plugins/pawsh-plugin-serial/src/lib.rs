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
pub mod transfer_ui;
pub mod transport;
pub mod ui_plugin;
pub mod xymodem;

pub use config::{
    DataBits, DiscoveredSerialPort, FlowControl, LineEnding, MAX_BAUD_RATE, MIN_BAUD_RATE, Parity,
    SERIAL_TRANSPORT_ID, STANDARD_BAUD_RATES, SerialConfigError, SerialPluginConfig, SerialProfile,
    StopBits, format_windows_device_path, is_unix_serial_path, is_windows_com_name,
    normalize_port_name, parse_serial_uri, validate_baud_rate,
};
pub use hex::{HexParseError, parse_hex_send};
pub use i18n::{SerialCmdKey, SerialKey};
pub use plugin::{SerialPlugin, SerialSharedState, serial_capabilities};
pub use quick_connect::SerialQuickConnectProvider;
pub use sys::{OsSerialPort, discover_serial_ports};
pub use transport::{
    SERIAL_CONTROL_KIND, SERIAL_EVENT_STATUS, SerialPluginEvent, SerialSessionStatus,
    SerialTransport, SerialTransportControl, SerialTransportProvider,
};
pub use ui_plugin::{SerialDraftState, SerialInputFocus, SerialUiMsg, SerialUiPlugin};
pub use xymodem::{
    SerialReceiveTarget, SerialTransferDirection, SerialTransferOutcome, SerialTransferProgress,
    XyModemBlock, XyModemConfig, XyModemError, XyModemIo, XyModemProtocol,
    fuzz_decode_xymodem_block, xymodem_receive, xymodem_send,
};

use parking_lot::RwLock;
use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::{IconName, UiPlugin};
use std::sync::Arc;

/// Stable plugin identifier registered with `PluginHost` and `UiExtensionRegistry`.
pub const PLUGIN_ID: &str = "pawsh.serial";

/// Preferences drawer tab slug contributed by `"pawsh.serial"`.
pub const TAB_SERIAL: &str = "serial";

/// Overlay ID for the Serial Port Connection & Saved Profiles Z5 modal.
pub const OVERLAY_SERIAL_PANEL: &str = "pawsh.serial.panel";

/// Command ID opening the Serial Port connection & settings modal.
pub const CMD_OPEN_PANEL: &str = "pawsh.serial.open_panel";

/// Command ID prefix opening the Serial modal pre-populated for a saved profile ID.
pub const CMD_EDIT_PROFILE_PREFIX: &str = "pawsh.serial:edit:";

/// Command ID prefix deleting a saved Serial profile by ID.
pub const CMD_DELETE_PROFILE_PREFIX: &str = "pawsh.serial:delete:";

/// Command ID prefix opening the Serial modal pre-populated for a discovered OS port.
pub const CMD_CONFIGURE_PORT_PREFIX: &str = "pawsh.serial:configure_port:";

/// Command ID toggling canonical Hex+ASCII display on the active serial session.
pub const CMD_TOGGLE_HEX_MODE: &str = "pawsh.serial.toggle_hex_mode";

/// Command ID toggling live DTR signal on the active serial session.
pub const CMD_TOGGLE_DTR: &str = "pawsh.serial.toggle_dtr";

/// Command ID toggling live RTS signal on the active serial session.
pub const CMD_TOGGLE_RTS: &str = "pawsh.serial.toggle_rts";

/// Command ID refreshing locally discovered COM / tty serial ports.
pub const CMD_REFRESH_PORTS: &str = "pawsh.serial.refresh_ports";

/// Command ID cancelling an active serial XMODEM / XMODEM-1K / YMODEM file transfer.
pub const CMD_CANCEL_TRANSFER: &str = "pawsh.serial.cancel_transfer";

/// Embedded SVG icon asset path registered in [`pawsh_ui::PawshAssets`] during `init()`.
pub const ICON_SERIAL_PATH: &str = "icons/serial-port.svg";

/// Crisp 24×24 Lucide-style DB9 / serial port vector SVG icon.
pub const ICON_SERIAL_SVG: &[u8] = IconName::SerialPort.svg_bytes();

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
