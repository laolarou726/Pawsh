//! Pure-Rust D-Bus wire protocol v1 encoder/decoder and AT-SPI2 signal & accessible-tree
//! property framing for Linux accessibility (`org.a11y.Bus`, `org.a11y.atspi.Event.Object`,
//! `org.a11y.atspi.Event.Window`).
//!
//! Zero C dependencies (no `libdbus`, no `pkg-config`, no CMake). Compiled and unit-tested
//! cross-platform on macOS, Windows, and Linux; driven over non-blocking Unix domain sockets
//! off the UI thread by `platform_linux.rs` on Linux.

use crate::a11y::tree::{
    A11yBounds, A11yLivePoliteness, A11yNode, A11yNodeId, A11yRole, A11yState,
};
use std::fmt;

// --- D-Bus wire protocol v1 constants (Little-Endian) ---

const DBUS_ENDIAN_LITTLE: u8 = b'l';
const DBUS_PROTOCOL_VERSION: u8 = 1;

/// D-Bus message types per D-Bus Specification §Message Protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum DbusMessageType {
    MethodCall = 1,
    MethodReturn = 2,
    Error = 3,
    Signal = 4,
}

impl DbusMessageType {
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            1 => Some(Self::MethodCall),
            2 => Some(Self::MethodReturn),
            3 => Some(Self::Error),
            4 => Some(Self::Signal),
            _ => None,
        }
    }
}

/// D-Bus header field codes (`a(yv)`).
const HDR_PATH: u8 = 1;
const HDR_INTERFACE: u8 = 2;
const HDR_MEMBER: u8 = 3;
const HDR_ERROR_NAME: u8 = 4;
const HDR_REPLY_SERIAL: u8 = 5;
const HDR_DESTINATION: u8 = 6;
const HDR_SENDER: u8 = 7;
const HDR_SIGNATURE: u8 = 8;

/// Standard D-Bus daemon coordinates.
pub const DBUS_SERVICE_NAME: &str = "org.freedesktop.DBus";
pub const DBUS_OBJECT_PATH: &str = "/org/freedesktop/DBus";
pub const DBUS_INTERFACE: &str = "org.freedesktop.DBus";

/// AT-SPI2 D-Bus interfaces and object path prefixes.
pub const ATSPI_BUS_DEST: &str = "org.a11y.Bus";
pub const ATSPI_BUS_PATH: &str = "/org/a11y/bus";
pub const ATSPI_BUS_IFACE: &str = "org.a11y.Bus";
pub const ATSPI_OBJECT_EVENT_IFACE: &str = "org.a11y.atspi.Event.Object";
pub const ATSPI_WINDOW_EVENT_IFACE: &str = "org.a11y.atspi.Event.Window";
pub const ATSPI_ACCESSIBLE_ROOT_PATH: &str = "/org/a11y/atspi/accessible/pawsh";

/// AT-SPI2 `AtspiRole` numeric identifiers (from `atspi-constants.h`).
pub const ATSPI_ROLE_ALERT: u32 = 2;
pub const ATSPI_ROLE_CHECK_BOX: u32 = 7;
pub const ATSPI_ROLE_DIALOG: u32 = 16;
pub const ATSPI_ROLE_FRAME: u32 = 23;
pub const ATSPI_ROLE_LIST: u32 = 30;
pub const ATSPI_ROLE_LIST_ITEM: u32 = 31;
pub const ATSPI_ROLE_PAGE_TAB: u32 = 36;
pub const ATSPI_ROLE_PAGE_TAB_LIST: u32 = 37;
pub const ATSPI_ROLE_PANEL: u32 = 38;
pub const ATSPI_ROLE_PUSH_BUTTON: u32 = 43;
pub const ATSPI_ROLE_STATUS_BAR: u32 = 54;
pub const ATSPI_ROLE_TERMINAL: u32 = 60;
pub const ATSPI_ROLE_TOOL_BAR: u32 = 62;
pub const ATSPI_ROLE_ENTRY: u32 = 79;
pub const ATSPI_ROLE_DOCUMENT_FRAME: u32 = 80;
pub const ATSPI_ROLE_LANDMARK: u32 = 109;

/// AT-SPI2 `AtspiLive` numeric politeness levels for `object:announcement` `detail1`.
pub const ATSPI_LIVE_NONE: i32 = 0;
pub const ATSPI_LIVE_POLITE: i32 = 1;
pub const ATSPI_LIVE_ASSERTIVE: i32 = 2;

/// Maps a Pawsh [`A11yRole`] to its canonical AT-SPI2 numeric role ID.
#[inline]
#[must_use]
pub const fn map_atspi_role(role: A11yRole) -> u32 {
    match role {
        A11yRole::Window => ATSPI_ROLE_FRAME,
        A11yRole::Terminal => ATSPI_ROLE_TERMINAL,
        A11yRole::Document => ATSPI_ROLE_DOCUMENT_FRAME,
        A11yRole::Dialog => ATSPI_ROLE_DIALOG,
        A11yRole::Navigation => ATSPI_ROLE_LANDMARK,
        A11yRole::Toolbar => ATSPI_ROLE_TOOL_BAR,
        A11yRole::TabList => ATSPI_ROLE_PAGE_TAB_LIST,
        A11yRole::Tab => ATSPI_ROLE_PAGE_TAB,
        A11yRole::Button => ATSPI_ROLE_PUSH_BUTTON,
        A11yRole::TextField => ATSPI_ROLE_ENTRY,
        A11yRole::Checkbox => ATSPI_ROLE_CHECK_BOX,
        A11yRole::List => ATSPI_ROLE_LIST,
        A11yRole::ListItem => ATSPI_ROLE_LIST_ITEM,
        A11yRole::Status => ATSPI_ROLE_STATUS_BAR,
        A11yRole::Alert => ATSPI_ROLE_ALERT,
        A11yRole::LiveRegion | A11yRole::Region => ATSPI_ROLE_PANEL,
    }
}

/// Maps [`A11yLivePoliteness`] to AT-SPI2 `AtspiLive` integer detail.
#[inline]
#[must_use]
pub const fn map_atspi_politeness(politeness: A11yLivePoliteness) -> i32 {
    match politeness {
        A11yLivePoliteness::Off => ATSPI_LIVE_NONE,
        A11yLivePoliteness::Polite => ATSPI_LIVE_POLITE,
        A11yLivePoliteness::Assertive => ATSPI_LIVE_ASSERTIVE,
    }
}

/// Builds the canonical AT-SPI2 D-Bus object path for a Pawsh [`A11yNodeId`].
#[must_use]
pub fn atspi_object_path_for_node(node_id: A11yNodeId) -> String {
    if node_id == A11yNodeId::ROOT {
        format!("{ATSPI_ACCESSIBLE_ROOT_PATH}/root")
    } else {
        format!("{ATSPI_ACCESSIBLE_ROOT_PATH}/node_{}", node_id.raw())
    }
}

/// Accessible node properties mirrored for Linux AT-SPI2 (`Accessible`, `Component`, `Text`).
#[derive(Clone, Debug, PartialEq)]
pub struct AtSpiNodeProperties {
    pub node_id: A11yNodeId,
    pub parent_id: Option<A11yNodeId>,
    pub object_path: String,
    pub name: String,
    pub description: String,
    pub role_id: u32,
    pub state: A11yState,
    pub live: A11yLivePoliteness,
    pub bounds: A11yBounds,
    pub text_value: Option<String>,
    pub caret_offset: usize,
    pub selection_utf16: Option<(usize, usize)>,
    pub children: Vec<A11yNodeId>,
}

impl AtSpiNodeProperties {
    /// Captures an AT-SPI2 accessible property snapshot from a Pawsh [`A11yNode`].
    #[must_use]
    pub fn from_node(node: &A11yNode) -> Self {
        Self {
            node_id: node.id,
            parent_id: node.parent,
            object_path: atspi_object_path_for_node(node.id),
            name: node.label.clone(),
            description: node.description.clone().unwrap_or_default(),
            role_id: map_atspi_role(node.role),
            state: node.state,
            live: node.live,
            bounds: node.bounds,
            text_value: node.value.clone(),
            caret_offset: 0,
            selection_utf16: None,
            children: node.children.clone(),
        }
    }
}

/// Typed AT-SPI2 event payload ready for D-Bus wire encoding (`siiva{sv}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AtSpiEvent {
    /// `org.a11y.atspi.Event.Object.StateChanged` with detail `"focused"`.
    FocusChanged {
        node_id: A11yNodeId,
        focused: bool,
        label: String,
        role: A11yRole,
    },
    /// `org.a11y.atspi.Event.Object.TextCaretMoved`.
    TextCaretMoved {
        node_id: A11yNodeId,
        caret_offset: usize,
    },
    /// `org.a11y.atspi.Event.Object.TextSelectionChanged`.
    TextSelectionChanged {
        node_id: A11yNodeId,
        start_utf16: usize,
        end_utf16: usize,
    },
    /// `org.a11y.atspi.Event.Object.TextChanged` with detail `"insert"`.
    TextInserted {
        node_id: A11yNodeId,
        offset: usize,
        text: String,
    },
    /// `org.a11y.atspi.Event.Object.Announcement`.
    Announcement {
        message: String,
        politeness: A11yLivePoliteness,
    },
    /// `org.a11y.atspi.Event.Window.Activate`.
    WindowActivate { title: String },
    /// `org.a11y.atspi.Event.Object.ChildrenChanged` (`"add"` or `"remove"`).
    ChildrenChanged {
        parent_id: A11yNodeId,
        added: bool,
        child_index: usize,
        child_id: A11yNodeId,
    },
    /// `org.a11y.atspi.Event.Object.PropertyChange` (`"accessible-name"` or `"accessible-value"`).
    PropertyChange {
        node_id: A11yNodeId,
        property: &'static str,
        value: String,
    },
}

impl AtSpiEvent {
    /// Returns the D-Bus signal interface name.
    #[must_use]
    pub const fn interface(&self) -> &'static str {
        match self {
            Self::WindowActivate { .. } => ATSPI_WINDOW_EVENT_IFACE,
            _ => ATSPI_OBJECT_EVENT_IFACE,
        }
    }

    /// Returns the D-Bus signal member name.
    #[must_use]
    pub const fn member(&self) -> &'static str {
        match self {
            Self::FocusChanged { .. } => "StateChanged",
            Self::TextCaretMoved { .. } => "TextCaretMoved",
            Self::TextSelectionChanged { .. } => "TextSelectionChanged",
            Self::TextInserted { .. } => "TextChanged",
            Self::Announcement { .. } => "Announcement",
            Self::WindowActivate { .. } => "Activate",
            Self::ChildrenChanged { .. } => "ChildrenChanged",
            Self::PropertyChange { .. } => "PropertyChange",
        }
    }

    /// Returns the AT-SPI2 object path emitting this signal.
    #[must_use]
    pub fn object_path(&self) -> String {
        match self {
            Self::FocusChanged { node_id, .. }
            | Self::TextCaretMoved { node_id, .. }
            | Self::TextSelectionChanged { node_id, .. }
            | Self::TextInserted { node_id, .. }
            | Self::PropertyChange { node_id, .. } => atspi_object_path_for_node(*node_id),
            Self::ChildrenChanged { parent_id, .. } => atspi_object_path_for_node(*parent_id),
            Self::Announcement { .. } | Self::WindowActivate { .. } => {
                atspi_object_path_for_node(A11yNodeId::ROOT)
            }
        }
    }

    /// Encodes this AT-SPI2 event as a spec-compliant Little-Endian D-Bus v1 `SIGNAL` frame
    /// with body signature `siiva{sv}`.
    #[must_use]
    pub fn encode_dbus_signal(&self, serial: u32) -> Vec<u8> {
        let mut body = DbusWriter::new();
        match self {
            Self::FocusChanged {
                focused,
                label,
                role,
                ..
            } => {
                body.write_string("focused");
                body.write_i32(i32::from(*focused));
                body.write_i32(0);
                body.write_variant_string(label);
                let role_id = i32::try_from(map_atspi_role(*role)).unwrap_or(0);
                body.write_props_dict(&[("accessible-role", PropValue::Int32(role_id))]);
            }
            Self::TextCaretMoved { caret_offset, .. } => {
                let pos = i32::try_from(*caret_offset).unwrap_or(i32::MAX);
                body.write_string("");
                body.write_i32(pos);
                body.write_i32(0);
                body.write_variant_i32(pos);
                body.write_props_dict(&[]);
            }
            Self::TextSelectionChanged {
                start_utf16,
                end_utf16,
                ..
            } => {
                let start = i32::try_from(*start_utf16).unwrap_or(i32::MAX);
                let end = i32::try_from(*end_utf16).unwrap_or(i32::MAX);
                body.write_string("");
                body.write_i32(start);
                body.write_i32(end);
                body.write_variant_string(&format!("{start}..{end}"));
                body.write_props_dict(&[
                    ("selection-start", PropValue::Int32(start)),
                    ("selection-end", PropValue::Int32(end)),
                ]);
            }
            Self::TextInserted { offset, text, .. } => {
                let off = i32::try_from(*offset).unwrap_or(i32::MAX);
                let len = i32::try_from(text.chars().count()).unwrap_or(i32::MAX);
                body.write_string("insert");
                body.write_i32(off);
                body.write_i32(len);
                body.write_variant_string(text);
                body.write_props_dict(&[]);
            }
            Self::Announcement {
                message,
                politeness,
            } => {
                let pri = map_atspi_politeness(*politeness);
                body.write_string("");
                body.write_i32(pri);
                body.write_i32(0);
                body.write_variant_string(message);
                body.write_props_dict(&[]);
            }
            Self::WindowActivate { title } => {
                body.write_string("");
                body.write_i32(0);
                body.write_i32(0);
                body.write_variant_string(title);
                body.write_props_dict(&[]);
            }
            Self::ChildrenChanged {
                added,
                child_index,
                child_id,
                ..
            } => {
                let detail = if *added { "add" } else { "remove" };
                let idx = i32::try_from(*child_index).unwrap_or(0);
                let child_path = atspi_object_path_for_node(*child_id);
                body.write_string(detail);
                body.write_i32(idx);
                body.write_i32(0);
                body.write_variant_string(&child_path);
                body.write_props_dict(&[]);
            }
            Self::PropertyChange {
                property, value, ..
            } => {
                body.write_string(property);
                body.write_i32(0);
                body.write_i32(0);
                body.write_variant_string(value);
                body.write_props_dict(&[]);
            }
        }

        let path = self.object_path();
        encode_dbus_frame(
            DbusMessageType::Signal,
            serial,
            &[
                HeaderField::Path(&path),
                HeaderField::Interface(self.interface()),
                HeaderField::Member(self.member()),
                HeaderField::Signature("siiva{sv}"),
            ],
            &body.into_bytes(),
        )
    }
}

/// Encodes the D-Bus Unix-socket SASL `EXTERNAL` authentication prelude for `uid`.
///
/// Format per D-Bus Authentication Protocol:
/// `\0AUTH EXTERNAL <hex(ascii_decimal_uid)>\r\n`
#[must_use]
pub fn encode_sasl_external_auth(uid: u32) -> Vec<u8> {
    let uid_str = uid.to_string();
    let mut hex_uid = String::with_capacity(uid_str.len() * 2);
    for b in uid_str.as_bytes() {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        hex_uid.push(char::from(HEX[usize::from(b >> 4)]));
        hex_uid.push(char::from(HEX[usize::from(b & 0x0F)]));
    }
    let mut out = Vec::with_capacity(1 + 14 + hex_uid.len() + 2);
    out.push(0);
    out.extend_from_slice(b"AUTH EXTERNAL ");
    out.extend_from_slice(hex_uid.as_bytes());
    out.extend_from_slice(b"\r\n");
    out
}

/// Parses a single SASL line from the D-Bus daemon (`OK <guid>\r\n`), returning the server GUID.
#[must_use]
pub fn parse_sasl_ok_reply(line: &str) -> Option<String> {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    let guid = trimmed.strip_prefix("OK ")?.trim();
    if guid.is_empty() {
        None
    } else {
        Some(guid.to_string())
    }
}

/// Encodes a `org.freedesktop.DBus.Hello` method call required on every newly authenticated
/// D-Bus connection before emitting signals or invoking methods.
#[must_use]
pub fn encode_dbus_hello_call(serial: u32) -> Vec<u8> {
    encode_dbus_frame(
        DbusMessageType::MethodCall,
        serial,
        &[
            HeaderField::Path(DBUS_OBJECT_PATH),
            HeaderField::Interface(DBUS_INTERFACE),
            HeaderField::Member("Hello"),
            HeaderField::Destination(DBUS_SERVICE_NAME),
        ],
        &[],
    )
}

/// Encodes an `org.a11y.Bus.GetAddress` method call sent over the D-Bus session bus to discover
/// the live AT-SPI2 accessibility bus socket address.
#[must_use]
pub fn encode_get_atspi_address_call(serial: u32) -> Vec<u8> {
    encode_dbus_frame(
        DbusMessageType::MethodCall,
        serial,
        &[
            HeaderField::Path(ATSPI_BUS_PATH),
            HeaderField::Interface(ATSPI_BUS_IFACE),
            HeaderField::Member("GetAddress"),
            HeaderField::Destination(ATSPI_BUS_DEST),
        ],
        &[],
    )
}

/// Decoded D-Bus wire frame header + raw body bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedDbusMessage {
    pub msg_type: DbusMessageType,
    pub serial: u32,
    pub reply_serial: Option<u32>,
    pub path: Option<String>,
    pub interface: Option<String>,
    pub member: Option<String>,
    pub destination: Option<String>,
    pub sender: Option<String>,
    pub error_name: Option<String>,
    pub signature: Option<String>,
    pub body: Vec<u8>,
}

impl DecodedDbusMessage {
    /// Extracts the leading UTF-8 string (`s`) argument from a `METHOD_RETURN` body (e.g. the
    /// unique bus name returned by `Hello` or the AT-SPI2 bus address returned by `GetAddress`).
    #[must_use]
    pub fn body_first_string(&self) -> Option<String> {
        let mut reader = DbusReader::new(&self.body);
        reader.read_string().ok()
    }

    /// Parses an AT-SPI2 `siiva{sv}` signal body into `(detail, detail1, detail2, variant_text)`.
    #[must_use]
    pub fn parse_atspi_signal_body(&self) -> Option<(String, i32, i32, String)> {
        let mut reader = DbusReader::new(&self.body);
        let detail = reader.read_string().ok()?;
        let detail1 = reader.read_i32().ok()?;
        let detail2 = reader.read_i32().ok()?;
        let sig = reader.read_signature().ok()?;
        let variant_text = match sig.as_str() {
            "s" => reader.read_string().ok()?,
            "i" => reader.read_i32().ok()?.to_string(),
            _ => String::new(),
        };
        Some((detail, detail1, detail2, variant_text))
    }
}

/// Hard upper bound on a single decoded D-Bus v1 frame (1 MiB) so malformed or untrusted peers
/// cannot trigger unbounded buffering or allocation.
pub const MAX_DBUS_MESSAGE_BYTES: usize = 1024 * 1024;

/// Wire framing errors returned by [`decode_dbus_message`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DbusWireError {
    Incomplete,
    FrameTooLarge(usize),
    UnsupportedEndian(u8),
    UnsupportedVersion(u8),
    InvalidMessageType(u8),
    MalformedHeader(&'static str),
}

impl fmt::Display for DbusWireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Incomplete => write!(f, "incomplete D-Bus frame"),
            Self::FrameTooLarge(bytes) => write!(
                f,
                "D-Bus frame size {bytes} exceeds maximum {MAX_DBUS_MESSAGE_BYTES} bytes"
            ),
            Self::UnsupportedEndian(e) => write!(f, "unsupported D-Bus endian byte: 0x{e:02x}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported D-Bus protocol version: {v}"),
            Self::InvalidMessageType(t) => write!(f, "invalid D-Bus message type: {t}"),
            Self::MalformedHeader(msg) => write!(f, "malformed D-Bus header: {msg}"),
        }
    }
}

impl std::error::Error for DbusWireError {}

/// Decodes a single Little-Endian D-Bus v1 frame from `buf`, returning `(message, bytes_consumed)`.
pub fn decode_dbus_message(buf: &[u8]) -> Result<(DecodedDbusMessage, usize), DbusWireError> {
    if buf.len() < 16 {
        return Err(DbusWireError::Incomplete);
    }
    if buf[0] != DBUS_ENDIAN_LITTLE {
        return Err(DbusWireError::UnsupportedEndian(buf[0]));
    }
    let msg_type =
        DbusMessageType::from_u8(buf[1]).ok_or(DbusWireError::InvalidMessageType(buf[1]))?;
    if buf[3] != DBUS_PROTOCOL_VERSION {
        return Err(DbusWireError::UnsupportedVersion(buf[3]));
    }

    let body_len_u32 = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
    let serial = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
    let fields_len_u32 = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);

    let body_len = usize::try_from(body_len_u32)
        .map_err(|_| DbusWireError::FrameTooLarge(MAX_DBUS_MESSAGE_BYTES + 1))?;
    let fields_len = usize::try_from(fields_len_u32)
        .map_err(|_| DbusWireError::FrameTooLarge(MAX_DBUS_MESSAGE_BYTES + 1))?;

    let fields_end = 16usize
        .checked_add(fields_len)
        .ok_or(DbusWireError::MalformedHeader("fields_len overflow"))?;
    let body_start = checked_align_up(fields_end, 8)
        .ok_or(DbusWireError::MalformedHeader("fields alignment overflow"))?;
    let total_len = body_start
        .checked_add(body_len)
        .ok_or(DbusWireError::MalformedHeader("body_len overflow"))?;
    if total_len > MAX_DBUS_MESSAGE_BYTES {
        return Err(DbusWireError::FrameTooLarge(total_len));
    }
    if buf.len() < total_len {
        return Err(DbusWireError::Incomplete);
    }

    let mut msg = DecodedDbusMessage {
        msg_type,
        serial,
        reply_serial: None,
        path: None,
        interface: None,
        member: None,
        destination: None,
        sender: None,
        error_name: None,
        signature: None,
        body: buf[body_start..total_len].to_vec(),
    };

    let mut reader = DbusReader::with_offset(&buf[..fields_end], 16);
    while reader.pos < fields_end {
        reader.align(8)?;
        if reader.pos >= fields_end {
            break;
        }
        let code = reader.read_u8()?;
        let sig = reader.read_signature()?;
        match (code, sig.as_str()) {
            (HDR_PATH, "o") => msg.path = Some(reader.read_string()?),
            (HDR_INTERFACE, "s") => msg.interface = Some(reader.read_string()?),
            (HDR_MEMBER, "s") => msg.member = Some(reader.read_string()?),
            (HDR_ERROR_NAME, "s") => msg.error_name = Some(reader.read_string()?),
            (HDR_DESTINATION, "s") => msg.destination = Some(reader.read_string()?),
            (HDR_SENDER, "s") => msg.sender = Some(reader.read_string()?),
            (HDR_REPLY_SERIAL, "u") => msg.reply_serial = Some(reader.read_u32()?),
            (HDR_SIGNATURE, "g") => msg.signature = Some(reader.read_signature()?),
            (_, "s" | "o") => {
                let _ = reader.read_string()?;
            }
            (_, "u") => {
                let _ = reader.read_u32()?;
            }
            (_, "g") => {
                let _ = reader.read_signature()?;
            }
            _ => return Err(DbusWireError::MalformedHeader("unsupported header variant")),
        }
    }

    Ok((msg, total_len))
}

// --- Internal Little-Endian D-Bus binary writer/reader ---

enum HeaderField<'a> {
    Path(&'a str),
    Interface(&'a str),
    Member(&'a str),
    Destination(&'a str),
    Signature(&'a str),
}

enum PropValue {
    Int32(i32),
}

fn checked_align_up(offset: usize, align: usize) -> Option<usize> {
    if align == 0 {
        return None;
    }
    let rem = offset % align;
    if rem == 0 {
        Some(offset)
    } else {
        offset.checked_add(align - rem)
    }
}

struct DbusWriter {
    buf: Vec<u8>,
}

impl DbusWriter {
    fn new() -> Self {
        Self {
            buf: Vec::with_capacity(128),
        }
    }

    fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    fn pad(&mut self, align: usize) {
        if let Some(target) = checked_align_up(self.buf.len(), align) {
            self.buf.resize(target, 0);
        }
    }

    fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn write_u32(&mut self, v: u32) {
        self.pad(4);
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_i32(&mut self, v: i32) {
        self.pad(4);
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_string(&mut self, s: &str) {
        // Strip any interior NUL bytes to guarantee valid D-Bus UTF-8 strings.
        if s.as_bytes().contains(&0) {
            let clean = s.replace('\0', " ");
            let len = u32::try_from(clean.len()).unwrap_or(u32::MAX);
            self.write_u32(len);
            self.buf.extend_from_slice(clean.as_bytes());
        } else {
            let len = u32::try_from(s.len()).unwrap_or(u32::MAX);
            self.write_u32(len);
            self.buf.extend_from_slice(s.as_bytes());
        }
        self.buf.push(0);
    }

    fn write_signature(&mut self, sig: &str) {
        let len = u8::try_from(sig.len()).unwrap_or(u8::MAX);
        self.write_u8(len);
        self.buf
            .extend_from_slice(&sig.as_bytes()[..usize::from(len)]);
        self.write_u8(0);
    }

    fn write_variant_string(&mut self, val: &str) {
        self.write_signature("s");
        self.write_string(val);
    }

    fn write_variant_i32(&mut self, val: i32) {
        self.write_signature("i");
        self.write_i32(val);
    }

    fn write_props_dict(&mut self, entries: &[(&str, PropValue)]) {
        // Array of dict entries `a{sv}`: 4-byte byte-length + 8-byte alignment for first entry.
        self.pad(4);
        let len_pos = self.buf.len();
        self.buf.extend_from_slice(&0u32.to_le_bytes());
        self.pad(8);
        let data_start = self.buf.len();

        for (key, val) in entries {
            self.pad(8);
            self.write_string(key);
            match val {
                PropValue::Int32(n) => self.write_variant_i32(*n),
            }
        }

        let byte_len = u32::try_from(self.buf.len().saturating_sub(data_start)).unwrap_or(0);
        self.buf[len_pos..len_pos + 4].copy_from_slice(&byte_len.to_le_bytes());
    }
}

fn encode_dbus_frame(
    msg_type: DbusMessageType,
    serial: u32,
    fields: &[HeaderField<'_>],
    body: &[u8],
) -> Vec<u8> {
    let mut w = DbusWriter::new();
    w.write_u8(DBUS_ENDIAN_LITTLE);
    w.write_u8(msg_type as u8);
    w.write_u8(0); // flags
    w.write_u8(DBUS_PROTOCOL_VERSION);
    w.write_u32(u32::try_from(body.len()).unwrap_or(u32::MAX));
    w.write_u32(serial.max(1));

    // Header fields array `a(yv)` starts at byte 12 (length u32) and elements at byte 16 (8-aligned).
    let fields_len_pos = w.buf.len();
    w.write_u32(0);
    let fields_start = w.buf.len();

    for field in fields {
        w.pad(8);
        match *field {
            HeaderField::Path(p) => {
                w.write_u8(HDR_PATH);
                w.write_signature("o");
                w.write_string(p);
            }
            HeaderField::Interface(i) => {
                w.write_u8(HDR_INTERFACE);
                w.write_signature("s");
                w.write_string(i);
            }
            HeaderField::Member(m) => {
                w.write_u8(HDR_MEMBER);
                w.write_signature("s");
                w.write_string(m);
            }
            HeaderField::Destination(d) => {
                w.write_u8(HDR_DESTINATION);
                w.write_signature("s");
                w.write_string(d);
            }
            HeaderField::Signature(g) => {
                w.write_u8(HDR_SIGNATURE);
                w.write_signature("g");
                w.write_signature(g);
            }
        }
    }

    let fields_byte_len = u32::try_from(w.buf.len().saturating_sub(fields_start)).unwrap_or(0);
    w.buf[fields_len_pos..fields_len_pos + 4].copy_from_slice(&fields_byte_len.to_le_bytes());
    w.pad(8);
    w.buf.extend_from_slice(body);
    w.into_bytes()
}

struct DbusReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> DbusReader<'a> {
    const fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    const fn with_offset(buf: &'a [u8], pos: usize) -> Self {
        Self { buf, pos }
    }

    fn align(&mut self, align: usize) -> Result<(), DbusWireError> {
        let next = checked_align_up(self.pos, align)
            .ok_or(DbusWireError::MalformedHeader("alignment overflow"))?;
        if next > self.buf.len() {
            return Err(DbusWireError::MalformedHeader("alignment past end"));
        }
        self.pos = next;
        Ok(())
    }

    fn read_u8(&mut self) -> Result<u8, DbusWireError> {
        let b = *self
            .buf
            .get(self.pos)
            .ok_or(DbusWireError::MalformedHeader("unexpected EOF reading u8"))?;
        self.pos += 1;
        Ok(b)
    }

    fn read_u32(&mut self) -> Result<u32, DbusWireError> {
        self.align(4)?;
        let slice = self
            .buf
            .get(self.pos..self.pos + 4)
            .ok_or(DbusWireError::MalformedHeader("unexpected EOF reading u32"))?;
        self.pos += 4;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn read_i32(&mut self) -> Result<i32, DbusWireError> {
        let raw = self.read_u32()?;
        Ok(i32::from_le_bytes(raw.to_le_bytes()))
    }

    fn read_string(&mut self) -> Result<String, DbusWireError> {
        let len = usize::try_from(self.read_u32()?).unwrap_or(usize::MAX);
        let end = self
            .pos
            .checked_add(len)
            .ok_or(DbusWireError::MalformedHeader("string length overflow"))?;
        let bytes = self
            .buf
            .get(self.pos..end)
            .ok_or(DbusWireError::MalformedHeader("string past end"))?;
        if self.buf.get(end) != Some(&0) {
            return Err(DbusWireError::MalformedHeader("missing string NUL"));
        }
        self.pos = end + 1;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| DbusWireError::MalformedHeader("invalid UTF-8 string"))
    }

    fn read_signature(&mut self) -> Result<String, DbusWireError> {
        let len = usize::from(self.read_u8()?);
        let end = self
            .pos
            .checked_add(len)
            .ok_or(DbusWireError::MalformedHeader("signature length overflow"))?;
        let bytes = self
            .buf
            .get(self.pos..end)
            .ok_or(DbusWireError::MalformedHeader("signature past end"))?;
        if self.buf.get(end) != Some(&0) {
            return Err(DbusWireError::MalformedHeader("missing signature NUL"));
        }
        self.pos = end + 1;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| DbusWireError::MalformedHeader("invalid UTF-8 signature"))
    }
}

/// Builds a synthetic `METHOD_RETURN` D-Bus frame carrying a single string reply (used in
/// cross-platform unit tests simulating `org.freedesktop.DBus.Hello` and `org.a11y.Bus.GetAddress`).
#[cfg(test)]
#[must_use]
pub fn encode_test_method_return_string(serial: u32, reply_serial: u32, value: &str) -> Vec<u8> {
    let mut body = DbusWriter::new();
    body.write_string(value);
    let body_bytes = body.into_bytes();

    let mut w = DbusWriter::new();
    w.write_u8(DBUS_ENDIAN_LITTLE);
    w.write_u8(DbusMessageType::MethodReturn as u8);
    w.write_u8(0);
    w.write_u8(DBUS_PROTOCOL_VERSION);
    w.write_u32(u32::try_from(body_bytes.len()).unwrap_or(0));
    w.write_u32(serial.max(1));

    let fields_len_pos = w.buf.len();
    w.write_u32(0);
    let fields_start = w.buf.len();

    w.pad(8);
    w.write_u8(HDR_REPLY_SERIAL);
    w.write_signature("u");
    w.write_u32(reply_serial);

    w.pad(8);
    w.write_u8(HDR_SIGNATURE);
    w.write_signature("g");
    w.write_signature("s");

    let fields_byte_len = u32::try_from(w.buf.len().saturating_sub(fields_start)).unwrap_or(0);
    w.buf[fields_len_pos..fields_len_pos + 4].copy_from_slice(&fields_byte_len.to_le_bytes());
    w.pad(8);
    w.buf.extend_from_slice(&body_bytes);
    w.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sasl_external_auth_and_reply_parsing_follow_dbus_spec() {
        // UID 1000 -> ASCII "1000" -> hex "31303030"
        let auth = encode_sasl_external_auth(1000);
        assert_eq!(auth, b"\0AUTH EXTERNAL 31303030\r\n");
        assert_eq!(
            parse_sasl_ok_reply("OK deadbeef0123456789\r\n").as_deref(),
            Some("deadbeef0123456789")
        );
        assert_eq!(parse_sasl_ok_reply("REJECTED EXTERNAL\r\n"), None);
    }

    #[test]
    fn hello_and_get_address_method_calls_and_replies_roundtrip() {
        let hello = encode_dbus_hello_call(1);
        let (decoded_hello, consumed) = decode_dbus_message(&hello).expect("decode Hello");
        assert_eq!(consumed, hello.len());
        assert_eq!(decoded_hello.msg_type, DbusMessageType::MethodCall);
        assert_eq!(decoded_hello.serial, 1);
        assert_eq!(decoded_hello.member.as_deref(), Some("Hello"));
        assert_eq!(
            decoded_hello.destination.as_deref(),
            Some(DBUS_SERVICE_NAME)
        );

        let get_addr = encode_get_atspi_address_call(2);
        let (decoded_get, consumed_get) =
            decode_dbus_message(&get_addr).expect("decode GetAddress");
        assert_eq!(consumed_get, get_addr.len());
        assert_eq!(decoded_get.path.as_deref(), Some(ATSPI_BUS_PATH));
        assert_eq!(decoded_get.interface.as_deref(), Some(ATSPI_BUS_IFACE));
        assert_eq!(decoded_get.member.as_deref(), Some("GetAddress"));
        assert_eq!(decoded_get.destination.as_deref(), Some(ATSPI_BUS_DEST));

        let reply = encode_test_method_return_string(
            9,
            2,
            "unix:path=/run/user/1000/at-spi/bus_0,guid=abc123",
        );
        let (decoded_reply, _) = decode_dbus_message(&reply).expect("decode reply");
        assert_eq!(decoded_reply.msg_type, DbusMessageType::MethodReturn);
        assert_eq!(decoded_reply.reply_serial, Some(2));
        assert_eq!(
            decoded_reply.body_first_string().as_deref(),
            Some("unix:path=/run/user/1000/at-spi/bus_0,guid=abc123")
        );
    }

    #[test]
    fn encodes_and_decodes_all_atspi2_signals_with_siiva_sv_signature() {
        let term_id = A11yNodeId(42);
        let events = vec![
            (
                AtSpiEvent::FocusChanged {
                    node_id: term_id,
                    focused: true,
                    label: "prod — bash".to_string(),
                    role: A11yRole::Terminal,
                },
                ATSPI_OBJECT_EVENT_IFACE,
                "StateChanged",
                "focused",
                1,
            ),
            (
                AtSpiEvent::TextCaretMoved {
                    node_id: term_id,
                    caret_offset: 17,
                },
                ATSPI_OBJECT_EVENT_IFACE,
                "TextCaretMoved",
                "",
                17,
            ),
            (
                AtSpiEvent::TextSelectionChanged {
                    node_id: term_id,
                    start_utf16: 4,
                    end_utf16: 12,
                },
                ATSPI_OBJECT_EVENT_IFACE,
                "TextSelectionChanged",
                "",
                4,
            ),
            (
                AtSpiEvent::TextInserted {
                    node_id: term_id,
                    offset: 10,
                    text: "cargo test ok".to_string(),
                },
                ATSPI_OBJECT_EVENT_IFACE,
                "TextChanged",
                "insert",
                10,
            ),
            (
                AtSpiEvent::Announcement {
                    message: "Build succeeded".to_string(),
                    politeness: A11yLivePoliteness::Assertive,
                },
                ATSPI_OBJECT_EVENT_IFACE,
                "Announcement",
                "",
                ATSPI_LIVE_ASSERTIVE,
            ),
            (
                AtSpiEvent::WindowActivate {
                    title: "Pawsh".to_string(),
                },
                ATSPI_WINDOW_EVENT_IFACE,
                "Activate",
                "",
                0,
            ),
            (
                AtSpiEvent::ChildrenChanged {
                    parent_id: A11yNodeId::ROOT,
                    added: true,
                    child_index: 2,
                    child_id: term_id,
                },
                ATSPI_OBJECT_EVENT_IFACE,
                "ChildrenChanged",
                "add",
                2,
            ),
        ];

        for (idx, (event, exp_iface, exp_member, exp_detail, exp_d1)) in
            events.into_iter().enumerate()
        {
            let serial = u32::try_from(idx + 1).unwrap_or(1);
            let frame = event.encode_dbus_signal(serial);
            let (decoded, consumed) = decode_dbus_message(&frame).expect("decode AT-SPI signal");
            assert_eq!(consumed, frame.len());
            assert_eq!(decoded.msg_type, DbusMessageType::Signal);
            assert_eq!(decoded.interface.as_deref(), Some(exp_iface));
            assert_eq!(decoded.member.as_deref(), Some(exp_member));
            assert_eq!(decoded.signature.as_deref(), Some("siiva{sv}"));
            let (detail, d1, _d2, _val) = decoded
                .parse_atspi_signal_body()
                .expect("parse siiva{sv} signal body");
            assert_eq!(detail, exp_detail);
            assert_eq!(d1, exp_d1);
        }
    }

    #[test]
    fn incomplete_and_corrupt_frames_return_structured_errors() {
        assert_eq!(
            decode_dbus_message(&[b'l', 4, 0]),
            Err(DbusWireError::Incomplete)
        );
        let mut frame = encode_dbus_hello_call(1);
        frame[0] = b'B';
        assert_eq!(
            decode_dbus_message(&frame),
            Err(DbusWireError::UnsupportedEndian(b'B'))
        );

        // Oversized body_len or fields_len must be rejected immediately on the 16-byte header
        // without returning `Incomplete` or overflowing alignment math.
        let mut oversized_body = [0u8; 16];
        oversized_body[0] = DBUS_ENDIAN_LITTLE;
        oversized_body[1] = DbusMessageType::MethodReturn as u8;
        oversized_body[3] = DBUS_PROTOCOL_VERSION;
        oversized_body[4..8].copy_from_slice(
            &(u32::try_from(MAX_DBUS_MESSAGE_BYTES).unwrap_or(u32::MAX)).to_le_bytes(),
        );
        oversized_body[8..12].copy_from_slice(&1u32.to_le_bytes());
        assert!(matches!(
            decode_dbus_message(&oversized_body),
            Err(DbusWireError::FrameTooLarge(n)) if n > MAX_DBUS_MESSAGE_BYTES
        ));

        let mut max_fields = [0u8; 16];
        max_fields[0] = DBUS_ENDIAN_LITTLE;
        max_fields[1] = DbusMessageType::Signal as u8;
        max_fields[3] = DBUS_PROTOCOL_VERSION;
        max_fields[8..12].copy_from_slice(&1u32.to_le_bytes());
        max_fields[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            decode_dbus_message(&max_fields),
            Err(DbusWireError::FrameTooLarge(_) | DbusWireError::MalformedHeader(_))
        ));

        assert_eq!(checked_align_up(usize::MAX, 8), None);
        assert_eq!(checked_align_up(16, 0), None);
        assert_eq!(checked_align_up(17, 8), Some(24));
    }

    #[test]
    fn atspi_node_properties_preserves_parent_id() {
        let mut node = A11yNode::new(A11yNodeId(401), A11yRole::Button, "Close");
        node.parent = Some(A11yNodeId(400));
        let props = AtSpiNodeProperties::from_node(&node);
        assert_eq!(props.node_id, A11yNodeId(401));
        assert_eq!(props.parent_id, Some(A11yNodeId(400)));
    }
}
