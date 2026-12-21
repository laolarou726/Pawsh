//! Serial port profile types, URI parser (`serial://COM3?baud=115200`), framing validation,
//! and persisted plugin TOML configuration for `pawsh.serial`.

use pawsh_core::{SessionTarget, TransportError};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Transport scheme identifier handled by `pawsh-plugin-serial`.
pub const SERIAL_TRANSPORT_ID: &str = "serial";

/// Minimum supported baud rate (inclusive).
pub const MIN_BAUD_RATE: u32 = 50;

/// Maximum supported custom baud rate (inclusive).
pub const MAX_BAUD_RATE: u32 = 12_000_000;

/// Standard baud rate presets surfaced in the Serial Connection modal and Preferences tab.
pub const STANDARD_BAUD_RATES: &[u32] = &[
    9_600, 19_200, 38_400, 57_600, 115_200, 230_400, 460_800, 921_600,
];

/// Data bits per serial frame (`5`, `6`, `7`, or `8`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataBits {
    Five,
    Six,
    Seven,
    #[default]
    Eight,
}

impl DataBits {
    pub const ALL: [Self; 4] = [Self::Five, Self::Six, Self::Seven, Self::Eight];

    #[inline]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Five => 5,
            Self::Six => 6,
            Self::Seven => 7,
            Self::Eight => 8,
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Five => "5",
            Self::Six => "6",
            Self::Seven => "7",
            Self::Eight => "8",
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Five => 0,
            Self::Six => 1,
            Self::Seven => 2,
            Self::Eight => 3,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            0 => Self::Five,
            1 => Self::Six,
            2 => Self::Seven,
            _ => Self::Eight,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "5" | "five" => Some(Self::Five),
            "6" | "six" => Some(Self::Six),
            "7" | "seven" => Some(Self::Seven),
            "8" | "eight" => Some(Self::Eight),
            _ => None,
        }
    }
}

/// Stop bits per serial frame (`1` or `2`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopBits {
    #[default]
    One,
    Two,
}

impl StopBits {
    pub const ALL: [Self; 2] = [Self::One, Self::Two];

    #[inline]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::One => 1,
            Self::Two => 2,
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::One => "1",
            Self::Two => "2",
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two => 1,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        if idx == 1 { Self::Two } else { Self::One }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "1" | "one" => Some(Self::One),
            "2" | "two" => Some(Self::Two),
            _ => None,
        }
    }
}

/// Serial frame parity mode (`None`, `Odd`, or `Even`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Parity {
    #[default]
    None,
    Odd,
    Even,
}

impl Parity {
    pub const ALL: [Self; 3] = [Self::None, Self::Odd, Self::Even];

    #[inline]
    pub const fn short_code(self) -> char {
        match self {
            Self::None => 'N',
            Self::Odd => 'O',
            Self::Even => 'E',
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Odd => 1,
            Self::Even => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Odd,
            2 => Self::Even,
            _ => Self::None,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "n" | "none" => Some(Self::None),
            "o" | "odd" => Some(Self::Odd),
            "e" | "even" => Some(Self::Even),
            _ => None,
        }
    }
}

/// Serial hardware / software flow control strategy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowControl {
    #[default]
    None,
    /// Hardware RTS/CTS handshaking.
    Hardware,
    /// Software XON/XOFF (`0x11` / `0x13`) handshaking.
    Software,
}

impl FlowControl {
    pub const ALL: [Self; 3] = [Self::None, Self::Hardware, Self::Software];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Hardware => 1,
            Self::Software => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Hardware,
            2 => Self::Software,
            _ => Self::None,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "0" => Some(Self::None),
            "hw" | "hardware" | "rtscts" | "rts-cts" | "rts_cts" => Some(Self::Hardware),
            "sw" | "software" | "xonxoff" | "xon-xoff" | "xon_xoff" => Some(Self::Software),
            _ => None,
        }
    }
}

/// Outgoing Enter (`\r`) line-ending translation for serial consoles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    #[default]
    CrLf,
    Cr,
    Lf,
    Raw,
}

impl LineEnding {
    pub const ALL: [Self; 4] = [Self::CrLf, Self::Cr, Self::Lf, Self::Raw];

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
            Self::Lf => "LF",
            Self::Raw => "Raw",
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::CrLf => 0,
            Self::Cr => 1,
            Self::Lf => 2,
            Self::Raw => 3,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Cr,
            2 => Self::Lf,
            3 => Self::Raw,
            _ => Self::CrLf,
        }
    }

    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::CrLf => Self::Cr,
            Self::Cr => Self::Lf,
            Self::Lf => Self::Raw,
            Self::Raw => Self::CrLf,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "crlf" | "rn" => Some(Self::CrLf),
            "cr" | "r" => Some(Self::Cr),
            "lf" | "n" => Some(Self::Lf),
            "raw" | "none" => Some(Self::Raw),
            _ => None,
        }
    }

    /// Translates interactive outgoing keyboard bytes according to the configured line ending.
    pub fn transform_outgoing(self, data: &[u8]) -> Vec<u8> {
        match self {
            Self::Raw | Self::Cr => data.to_vec(),
            Self::CrLf => {
                let mut out = Vec::with_capacity(data.len() + 4);
                let mut i = 0;
                while i < data.len() {
                    if data[i] == b'\r' {
                        out.push(b'\r');
                        if data.get(i + 1) == Some(&b'\n') {
                            out.push(b'\n');
                            i += 2;
                        } else {
                            out.push(b'\n');
                            i += 1;
                        }
                    } else {
                        out.push(data[i]);
                        i += 1;
                    }
                }
                out
            }
            Self::Lf => {
                let mut out = Vec::with_capacity(data.len());
                let mut i = 0;
                while i < data.len() {
                    if data[i] == b'\r' {
                        out.push(b'\n');
                        if data.get(i + 1) == Some(&b'\n') {
                            i += 2;
                        } else {
                            i += 1;
                        }
                    } else {
                        out.push(data[i]);
                        i += 1;
                    }
                }
                out
            }
        }
    }
}

/// Metadata for an OS-discovered serial port (`COM3`, `/dev/ttyUSB0`, `/dev/cu.usbserial-*`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredSerialPort {
    /// Canonical path passed to OS open calls (e.g. `"COM3"`, `"/dev/ttyUSB0"`).
    pub port: String,
    /// Optional friendly/driver hint (e.g. `"USBSER000"`, `"USB Serial"`).
    pub description: Option<String>,
}

/// Complete saved or ad-hoc serial port connection profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerialProfile {
    pub id: String,
    pub name: String,
    pub port: String,
    pub baud_rate: u32,
    pub data_bits: DataBits,
    pub stop_bits: StopBits,
    pub parity: Parity,
    pub flow_control: FlowControl,
    pub dtr_on_open: bool,
    pub rts_on_open: bool,
    pub hex_view: bool,
    pub local_echo: bool,
    pub line_ending: LineEnding,
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_tag: Option<String>,
}

impl Default for SerialProfile {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            port: String::new(),
            baud_rate: 115_200,
            data_bits: DataBits::Eight,
            stop_bits: StopBits::One,
            parity: Parity::None,
            flow_control: FlowControl::None,
            dtr_on_open: true,
            rts_on_open: true,
            hex_view: false,
            local_echo: false,
            line_ending: LineEnding::CrLf,
            favorite: false,
            color_tag: None,
        }
    }
}

impl SerialProfile {
    /// Creates a new [`SerialProfile`] for `port` at `baud_rate` with `8N1` defaults.
    pub fn new(port: impl Into<String>, baud_rate: u32) -> Self {
        let port = normalize_port_name(port.into().trim());
        Self {
            port,
            baud_rate,
            ..Self::default()
        }
    }

    /// Compact framing shorthand such as `"8N1"`, `"7E2"`, or `"8O1"`.
    pub fn framing_summary(&self) -> String {
        format!(
            "{}{}{}",
            self.data_bits.as_u8(),
            self.parity.short_code(),
            self.stop_bits.as_u8()
        )
    }

    /// Human-readable display title (profile name or port path).
    pub fn display_name(&self) -> String {
        let trimmed = self.name.trim();
        if !trimmed.is_empty() {
            trimmed.to_string()
        } else if !self.port.trim().is_empty() {
            self.port.trim().to_string()
        } else {
            "Serial".to_string()
        }
    }

    /// Concise secondary line (e.g. `"COM3 · 115200 8N1"`).
    pub fn display_subtitle(&self) -> String {
        format!(
            "{} · {} {}",
            self.port.trim(),
            self.baud_rate,
            self.framing_summary()
        )
    }

    /// Validates port path and line parameters before opening or saving.
    pub fn validate(&self) -> Result<(), SerialConfigError> {
        let port = self.port.trim();
        if port.is_empty() {
            return Err(SerialConfigError::EmptyPort);
        }
        if port.contains('\0') || port.chars().any(char::is_control) {
            return Err(SerialConfigError::InvalidPort(port.to_string()));
        }
        validate_baud_rate(self.baud_rate)?;
        Ok(())
    }

    /// Encodes this profile as a Pawsh [`SessionTarget`] for `transport_id = "serial"`.
    pub fn to_session_target(&self) -> SessionTarget {
        let mut target = SessionTarget::custom(SERIAL_TRANSPORT_ID, self.display_name(), self)
            .unwrap_or_else(|_| SessionTarget {
                transport_id: SERIAL_TRANSPORT_ID.to_string(),
                label: self.display_name(),
                subtitle: None,
                icon_path: None,
                color_tag: None,
                env_tag: None,
                payload: serde_json::Value::Null,
            });
        target.subtitle = Some(self.display_subtitle());
        target.icon_path = Some(crate::ICON_SERIAL_PATH.to_string());
        target.color_tag.clone_from(&self.color_tag);
        target
    }

    /// Decodes a [`SerialProfile`] from a [`SessionTarget`] (structured JSON payload or URI string).
    pub fn from_session_target(target: &SessionTarget) -> Result<Self, TransportError> {
        if target.transport_id != SERIAL_TRANSPORT_ID {
            return Err(TransportError::Other(format!(
                "expected transport_id '{SERIAL_TRANSPORT_ID}', got '{}'",
                target.transport_id
            )));
        }

        if let Some(uri) = target.payload.as_str() {
            return parse_serial_uri(uri)
                .map_err(|err| TransportError::Other(format!("invalid serial URI: {err}")));
        }

        if let Some(uri) = target
            .payload
            .as_object()
            .and_then(|obj| obj.get("uri"))
            .and_then(serde_json::Value::as_str)
        {
            return parse_serial_uri(uri)
                .map_err(|err| TransportError::Other(format!("invalid serial URI: {err}")));
        }

        let profile: Self = target
            .decode_payload()
            .map_err(|err| TransportError::Other(format!("invalid serial payload: {err}")))?;
        profile
            .validate()
            .map_err(|err| TransportError::Other(err.to_string()))?;
        Ok(profile)
    }
}

/// Errors produced when validating or parsing serial port URIs and parameters.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum SerialConfigError {
    #[error("serial port path is required")]
    EmptyPort,
    #[error("invalid serial port path '{0}'")]
    InvalidPort(String),
    #[error("baud rate {0} is out of valid range ({MIN_BAUD_RATE}..={MAX_BAUD_RATE})")]
    InvalidBaudRate(u32),
    #[error("invalid query parameter '{key}={value}'")]
    InvalidQueryParam { key: String, value: String },
    #[error("unrecognized serial URI '{0}'")]
    InvalidUri(String),
}

/// Validates that `baud` lies within the supported serial baud range.
pub fn validate_baud_rate(baud: u32) -> Result<u32, SerialConfigError> {
    if (MIN_BAUD_RATE..=MAX_BAUD_RATE).contains(&baud) {
        Ok(baud)
    } else {
        Err(SerialConfigError::InvalidBaudRate(baud))
    }
}

/// Normalizes Windows `com3` -> `COM3` while preserving Unix device paths verbatim.
pub fn normalize_port_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix("\\\\.\\")
        .or_else(|| trimmed.strip_prefix("\\\\?\\"))
        && is_windows_com_name(rest)
    {
        return rest.to_ascii_uppercase();
    }
    if is_windows_com_name(trimmed) {
        return trimmed.to_ascii_uppercase();
    }
    trimmed.to_string()
}

/// Converts a logical port name into the Windows `\\.\COMn` device path (required for `COM10+`).
pub fn format_windows_device_path(port: &str) -> String {
    let trimmed = port.trim();
    if trimmed.starts_with("\\\\.\\") || trimmed.starts_with("\\\\?\\") {
        trimmed.to_string()
    } else if is_windows_com_name(trimmed) {
        format!("\\\\.\\{}", trimmed.to_ascii_uppercase())
    } else {
        trimmed.to_string()
    }
}

/// Returns `true` when `s` matches `COM<digits>` case-insensitively (e.g. `COM1`, `com12`).
pub fn is_windows_com_name(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 4 {
        return false;
    }
    let prefix_ok = bytes[0].eq_ignore_ascii_case(&b'c')
        && bytes[1].eq_ignore_ascii_case(&b'o')
        && bytes[2].eq_ignore_ascii_case(&b'm');
    prefix_ok && bytes[3..].iter().all(u8::is_ascii_digit)
}

/// Returns `true` when `s` looks like a Unix serial device path (`/dev/tty*`, `/dev/cu.*`).
pub fn is_unix_serial_path(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed.starts_with("/dev/tty")
        || trimmed.starts_with("/dev/cu.")
        || trimmed.starts_with("/dev/rfcomm")
        || trimmed.starts_with("/dev/serial/")
}

/// Parses a `serial://` URI or shorthand port target into a validated [`SerialProfile`].
///
/// Supported formats:
/// - `serial://COM3?baud=115200&data=8&parity=none&stop=1&flow=none&dtr=1&rts=1&hex=0`
/// - `serial:///dev/ttyUSB0?baud=9600&framing=8N1&eol=crlf`
/// - `COM3`, `COM3@115200`, `/dev/ttyUSB0`, `/dev/ttyUSB0@57600`, `/dev/cu.usbserial-0001@115200`
pub fn parse_serial_uri(raw: &str) -> Result<SerialProfile, SerialConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SerialConfigError::EmptyPort);
    }

    let (body, query) = if let Some(rest) = strip_serial_scheme(trimmed) {
        match rest.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (rest, None),
        }
    } else if is_windows_com_name(trimmed.split('@').next().unwrap_or(""))
        || is_unix_serial_path(trimmed.split('@').next().unwrap_or(""))
    {
        match trimmed.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (trimmed, None),
        }
    } else {
        return Err(SerialConfigError::InvalidUri(trimmed.to_string()));
    };

    let (port_raw, shorthand_baud) = match body.rsplit_once('@') {
        Some((p, b)) if !p.is_empty() && b.chars().all(|c| c.is_ascii_digit()) && !b.is_empty() => {
            let parsed = b
                .parse::<u32>()
                .map_err(|_| SerialConfigError::InvalidQueryParam {
                    key: "baud".to_string(),
                    value: b.to_string(),
                })?;
            (p, Some(validate_baud_rate(parsed)?))
        }
        _ => (body, None),
    };

    let port = normalize_port_name(port_raw);
    if port.is_empty() {
        return Err(SerialConfigError::EmptyPort);
    }

    let mut profile = SerialProfile::new(port, shorthand_baud.unwrap_or(115_200));

    if let Some(q) = query {
        for pair in q.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = pair.split_once('=').unwrap_or((pair, "1"));
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match key.as_str() {
                "baud" | "baudrate" | "baud_rate" | "speed" => {
                    let parsed =
                        val.parse::<u32>()
                            .map_err(|_| SerialConfigError::InvalidQueryParam {
                                key: key.clone(),
                                value: val.to_string(),
                            })?;
                    profile.baud_rate = validate_baud_rate(parsed)?;
                }
                "data" | "databits" | "data_bits" => {
                    profile.data_bits = DataBits::parse(val).ok_or_else(|| {
                        SerialConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        }
                    })?;
                }
                "stop" | "stopbits" | "stop_bits" => {
                    profile.stop_bits = StopBits::parse(val).ok_or_else(|| {
                        SerialConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        }
                    })?;
                }
                "parity" => {
                    profile.parity =
                        Parity::parse(val).ok_or_else(|| SerialConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        })?;
                }
                "framing" | "mode" => {
                    let chars: Vec<char> = val.chars().collect();
                    if chars.len() != 3 {
                        return Err(SerialConfigError::InvalidQueryParam {
                            key,
                            value: val.to_string(),
                        });
                    }
                    profile.data_bits =
                        DataBits::parse(&chars[0].to_string()).ok_or_else(|| {
                            SerialConfigError::InvalidQueryParam {
                                key: key.clone(),
                                value: val.to_string(),
                            }
                        })?;
                    profile.parity = Parity::parse(&chars[1].to_string()).ok_or_else(|| {
                        SerialConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        }
                    })?;
                    profile.stop_bits =
                        StopBits::parse(&chars[2].to_string()).ok_or_else(|| {
                            SerialConfigError::InvalidQueryParam {
                                key: key.clone(),
                                value: val.to_string(),
                            }
                        })?;
                }
                "flow" | "flowcontrol" | "flow_control" => {
                    profile.flow_control = FlowControl::parse(val).ok_or_else(|| {
                        SerialConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        }
                    })?;
                }
                "dtr" => {
                    profile.dtr_on_open = parse_bool_param(val).ok_or_else(|| {
                        SerialConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        }
                    })?;
                }
                "rts" => {
                    profile.rts_on_open = parse_bool_param(val).ok_or_else(|| {
                        SerialConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        }
                    })?;
                }
                "hex" | "hex_view" => {
                    profile.hex_view = parse_bool_param(val).ok_or_else(|| {
                        SerialConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        }
                    })?;
                }
                "echo" | "local_echo" => {
                    profile.local_echo = parse_bool_param(val).ok_or_else(|| {
                        SerialConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        }
                    })?;
                }
                "eol" | "line_ending" => {
                    profile.line_ending = LineEnding::parse(val).ok_or_else(|| {
                        SerialConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        }
                    })?;
                }
                "name" if !val.is_empty() => {
                    profile.name = val.to_string();
                }
                _ => {}
            }
        }
    }

    profile.validate()?;
    Ok(profile)
}

fn strip_serial_scheme(raw: &str) -> Option<&str> {
    let prefix = raw.get(..9)?;
    if prefix.eq_ignore_ascii_case("serial://") {
        Some(&raw[9..])
    } else {
        None
    }
}

fn parse_bool_param(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Persisted TOML settings stored under `[plugins.settings."pawsh.serial"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerialPluginConfig {
    pub default_baud_rate: u32,
    pub default_data_bits: DataBits,
    pub default_stop_bits: StopBits,
    pub default_parity: Parity,
    pub default_flow_control: FlowControl,
    pub default_dtr_on_open: bool,
    pub default_rts_on_open: bool,
    pub default_hex_view: bool,
    pub default_local_echo: bool,
    pub default_line_ending: LineEnding,
    pub profiles: Vec<SerialProfile>,
}

impl Default for SerialPluginConfig {
    fn default() -> Self {
        Self {
            default_baud_rate: 115_200,
            default_data_bits: DataBits::Eight,
            default_stop_bits: StopBits::One,
            default_parity: Parity::None,
            default_flow_control: FlowControl::None,
            default_dtr_on_open: true,
            default_rts_on_open: true,
            default_hex_view: false,
            default_local_echo: false,
            default_line_ending: LineEnding::CrLf,
            profiles: Vec::new(),
        }
    }
}

impl SerialPluginConfig {
    pub fn from_toml_value(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .cloned()
            .and_then(|v| v.try_into::<Self>().ok())
            .unwrap_or_default();
        if validate_baud_rate(cfg.default_baud_rate).is_err() {
            cfg.default_baud_rate = 115_200;
        }
        cfg
    }

    pub fn to_toml_value(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }

    /// Creates a new [`SerialProfile`] for `port` inheriting this config's defaults.
    pub fn profile_for_port(&self, port: &str) -> SerialProfile {
        SerialProfile {
            port: normalize_port_name(port),
            baud_rate: self.default_baud_rate,
            data_bits: self.default_data_bits,
            stop_bits: self.default_stop_bits,
            parity: self.default_parity,
            flow_control: self.default_flow_control,
            dtr_on_open: self.default_dtr_on_open,
            rts_on_open: self.default_rts_on_open,
            hex_view: self.default_hex_view,
            local_echo: self.default_local_echo,
            line_ending: self.default_line_ending,
            ..SerialProfile::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_serial_uris_and_shorthands() {
        let win = parse_serial_uri(
            "serial://com3?baud=115200&data=8&parity=none&stop=1&flow=hw&dtr=0&rts=1&hex=1",
        )
        .unwrap();
        assert_eq!(win.port, "COM3");
        assert_eq!(win.baud_rate, 115_200);
        assert_eq!(win.data_bits, DataBits::Eight);
        assert_eq!(win.parity, Parity::None);
        assert_eq!(win.stop_bits, StopBits::One);
        assert_eq!(win.flow_control, FlowControl::Hardware);
        assert!(!win.dtr_on_open);
        assert!(win.rts_on_open);
        assert!(win.hex_view);

        let unix =
            parse_serial_uri("serial:///dev/ttyUSB0?baud=9600&framing=7E2&flow=sw&eol=lf").unwrap();
        assert_eq!(unix.port, "/dev/ttyUSB0");
        assert_eq!(unix.baud_rate, 9_600);
        assert_eq!(unix.framing_summary(), "7E2");
        assert_eq!(unix.flow_control, FlowControl::Software);
        assert_eq!(unix.line_ending, LineEnding::Lf);

        let mac = parse_serial_uri("/dev/cu.usbserial-1410@921600").unwrap();
        assert_eq!(mac.port, "/dev/cu.usbserial-1410");
        assert_eq!(mac.baud_rate, 921_600);

        let bare_com = parse_serial_uri("COM12@57600").unwrap();
        assert_eq!(bare_com.port, "COM12");
        assert_eq!(bare_com.baud_rate, 57_600);
        assert_eq!(format_windows_device_path(&bare_com.port), "\\\\.\\COM12");
    }

    #[test]
    fn rejects_invalid_serial_uris_and_parameters() {
        assert!(matches!(
            parse_serial_uri(""),
            Err(SerialConfigError::EmptyPort)
        ));
        assert!(matches!(
            parse_serial_uri("serial://COM3?baud=0"),
            Err(SerialConfigError::InvalidBaudRate(0))
        ));
        assert!(matches!(
            parse_serial_uri("serial://COM3?baud=99999999"),
            Err(SerialConfigError::InvalidBaudRate(99_999_999))
        ));
        assert!(matches!(
            parse_serial_uri("serial://COM3?data=9"),
            Err(SerialConfigError::InvalidQueryParam { .. })
        ));
        assert!(matches!(
            parse_serial_uri("serial://COM3?framing=9Z3"),
            Err(SerialConfigError::InvalidQueryParam { .. })
        ));
        assert!(matches!(
            parse_serial_uri("http://example.com"),
            Err(SerialConfigError::InvalidUri(_))
        ));
    }

    #[test]
    fn session_target_and_toml_config_roundtrip() {
        let mut profile = SerialProfile::new("COM4", 230_400);
        profile.name = "ESP32 DevKit".to_string();
        profile.hex_view = true;
        profile.dtr_on_open = false;

        let target = profile.to_session_target();
        assert_eq!(target.transport_id, SERIAL_TRANSPORT_ID);
        assert_eq!(target.label, "ESP32 DevKit");
        assert_eq!(target.subtitle.as_deref(), Some("COM4 · 230400 8N1"));
        let decoded = SerialProfile::from_session_target(&target).unwrap();
        assert_eq!(decoded, profile);

        let cfg = SerialPluginConfig {
            default_baud_rate: 57_600,
            profiles: vec![profile],
            ..SerialPluginConfig::default()
        };
        let toml_val = cfg.to_toml_value();
        let restored = SerialPluginConfig::from_toml_value(Some(&toml_val));
        assert_eq!(restored, cfg);
    }

    #[test]
    fn line_ending_transforms_outgoing_bytes_accurately() {
        assert_eq!(LineEnding::CrLf.transform_outgoing(b"AT\r"), b"AT\r\n");
        assert_eq!(LineEnding::CrLf.transform_outgoing(b"AT\r\n"), b"AT\r\n");
        assert_eq!(LineEnding::Lf.transform_outgoing(b"AT\r"), b"AT\n");
        assert_eq!(LineEnding::Lf.transform_outgoing(b"AT\r\n"), b"AT\n");
        assert_eq!(LineEnding::Cr.transform_outgoing(b"AT\r"), b"AT\r");
        assert_eq!(LineEnding::Raw.transform_outgoing(b"AT\r"), b"AT\r");
    }
}
