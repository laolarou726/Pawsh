//! VNC connection profiles, URI parsing (`vnc://`, `vncs://`, `vnc host[:display|:port]`),
//! adjustable runtime/profile settings, known TLS certificate fingerprints (TOFU), and
//! persisted TOML configuration under `[plugins.settings."pawsh.vnc"]`.
//!
//! Security invariant: plaintext passwords are NEVER stored in `VncProfile`, `VncPluginConfig`,
//! `SessionTarget`, subtitles, or logs. Transient credentials live exclusively in zeroized
//! `pawsh_core::SecretString` wrappers inside in-memory prompt brokers.

use crate::rfb::pixel::RfbPixelFormat;
use pawsh_core::{
    DesktopClipboardMode, DesktopCursorMode, DesktopLiveSettings, DesktopQualityPreset,
    DesktopScalingMode, SessionTarget, TransportError,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;
use uuid::Uuid;

/// Transport scheme for standard RFB / VeNCrypt VNC sessions (`vnc://host[:5900]`).
pub const VNC_TRANSPORT_ID: &str = "vnc";

/// Transport scheme for TLS-wrapped VNC sessions (`vncs://host[:5900]`).
pub const VNCS_TRANSPORT_ID: &str = "vncs";

/// Standard RFB / VNC TCP port (display `:0`).
pub const DEFAULT_VNC_PORT: u16 = 5900;

/// Default connection timeout in seconds.
pub const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 15;

/// Default RFB Fence / TCP keepalive interval in seconds (`0` disables keepalive).
pub const DEFAULT_KEEPALIVE_SECS: u64 = 30;

/// Default target FPS cap (`60` FPS).
pub const DEFAULT_TARGET_FPS: u16 = 60;

/// Default Tight compression level (`0..=9`).
pub const DEFAULT_COMPRESSION_LEVEL: u8 = 6;

/// Default Tight JPEG quality (`0..=9`).
pub const DEFAULT_JPEG_QUALITY: u8 = 7;

/// Protocol-extra JSON key in [`DesktopLiveSettings::protocol_extra`] for VNC encoding preset.
pub const EXTRA_ENCODING_PRESET: &str = "vnc_encoding_preset";

/// Protocol-extra JSON key in [`DesktopLiveSettings::protocol_extra`] for VNC pixel format.
pub const EXTRA_PIXEL_FORMAT: &str = "vnc_pixel_format";

/// Protocol-extra JSON key in [`DesktopLiveSettings::protocol_extra`] for Tight JPEG toggle.
pub const EXTRA_JPEG_ENABLED: &str = "vnc_jpeg_enabled";

/// Protocol-extra JSON key in [`DesktopLiveSettings::protocol_extra`] for ContinuousUpdates toggle.
pub const EXTRA_CONTINUOUS_UPDATES: &str = "vnc_continuous_updates";

/// Protocol-extra JSON key in [`DesktopLiveSettings::protocol_extra`] for keyboard mode.
pub const EXTRA_KEYBOARD_MODE: &str = "vnc_keyboard_mode";

/// Protocol-extra JSON key in [`DesktopLiveSettings::protocol_extra`] for keepalive interval (secs).
pub const EXTRA_KEEPALIVE_SECS: &str = "vnc_keepalive_secs";

/// Security negotiation policy for VNC connections (`[RECONNECT]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VncSecurityMode {
    /// Automatically negotiate strongest mutually supported security (VeNCrypt X509 -> VNC Auth -> None).
    #[default]
    Auto,
    /// Prefer VeNCrypt TLS if advertised, falling back to VNC Auth/None if unavailable.
    PreferTls,
    /// Require VeNCrypt TLS encryption; fail if the server does not offer TLS.
    RequireTls,
    /// Only negotiate classic VNC DES Authentication (`SecurityType::VncAuth`) or `None`.
    VncAuthOnly,
    /// Establish a direct TLS tunnel (`vncs://`) before the RFB protocol banner.
    TlsWrapper,
}

impl VncSecurityMode {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::PreferTls,
        Self::RequireTls,
        Self::VncAuthOnly,
        Self::TlsWrapper,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::PreferTls => 1,
            Self::RequireTls => 2,
            Self::VncAuthOnly => 3,
            Self::TlsWrapper => 4,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::PreferTls,
            2 => Self::RequireTls,
            3 => Self::VncAuthOnly,
            4 => Self::TlsWrapper,
            _ => Self::Auto,
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::PreferTls => "Prefer TLS",
            Self::RequireTls => "Require TLS",
            Self::VncAuthOnly => "VNC Auth",
            Self::TlsWrapper => "TLS Wrapper",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "prefer_tls" | "prefer-tls" => Some(Self::PreferTls),
            "require_tls" | "require-tls" | "tls" | "vencrypt" => Some(Self::RequireTls),
            "vnc_auth" | "vnc-auth" | "vnc_auth_only" | "vncauth" => Some(Self::VncAuthOnly),
            "tls_wrapper" | "tls-wrapper" | "vncs" => Some(Self::TlsWrapper),
            _ => None,
        }
    }
}

/// TLS server certificate verification policy (`[RECONNECT]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VncTlsCertPolicy {
    /// Trust On First Use: verify SHA-256 leaf fingerprint against saved certs or prompt interactively.
    #[default]
    Tofu,
    /// Strict OS root CA + hostname SAN verification.
    Strict,
    /// Accept any TLS certificate (self-signed/mismatched lab use; visibly badged as insecure).
    AcceptInvalid,
}

impl VncTlsCertPolicy {
    pub const ALL: [Self; 3] = [Self::Tofu, Self::Strict, Self::AcceptInvalid];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Tofu => 0,
            Self::Strict => 1,
            Self::AcceptInvalid => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Strict,
            2 => Self::AcceptInvalid,
            _ => Self::Tofu,
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tofu => "Trust on First Use",
            Self::Strict => "Strict CA",
            Self::AcceptInvalid => "Accept Invalid",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tofu" => Some(Self::Tofu),
            "strict" | "ca" => Some(Self::Strict),
            "accept_invalid" | "accept-invalid" | "insecure" => Some(Self::AcceptInvalid),
            _ => None,
        }
    }
}

/// Preferred RFB encoding ordering (`[LIVE]` via `SetEncodings`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VncEncodingPreset {
    /// Balanced order: Tight -> ZRLE -> Zlib -> Hextile -> CopyRect -> RRE -> Raw.
    #[default]
    Auto,
    /// Prioritize Tight (best over WAN/broadband with JPEG + 4 zlib streams).
    Tight,
    /// Prioritize ZRLE (crisp lossless tiled zlib RLE; ideal for UI/code/low-CPU).
    Zrle,
    /// Prioritize classic Zlib streaming compression.
    Zlib,
    /// Prioritize Hextile (fast LAN low-latency 16×16 tiles).
    Hextile,
    /// Uncompressed Raw pixels (loopback / gigabit LAN zero-compression latency).
    Raw,
}

impl VncEncodingPreset {
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Tight,
        Self::Zrle,
        Self::Zlib,
        Self::Hextile,
        Self::Raw,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Tight => 1,
            Self::Zrle => 2,
            Self::Zlib => 3,
            Self::Hextile => 4,
            Self::Raw => 5,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Tight,
            2 => Self::Zrle,
            3 => Self::Zlib,
            4 => Self::Hextile,
            5 => Self::Raw,
            _ => Self::Auto,
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Tight => "tight",
            Self::Zrle => "zrle",
            Self::Zlib => "zlib",
            Self::Hextile => "hextile",
            Self::Raw => "raw",
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Tight => "Tight",
            Self::Zrle => "ZRLE",
            Self::Zlib => "Zlib",
            Self::Hextile => "Hextile",
            Self::Raw => "Raw",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "tight" => Some(Self::Tight),
            "zrle" => Some(Self::Zrle),
            "zlib" => Some(Self::Zlib),
            "hextile" => Some(Self::Hextile),
            "raw" => Some(Self::Raw),
            _ => None,
        }
    }
}

/// Selectable wire color depth / `SetPixelFormat` preset (`[LIVE]` via Fence/FBU barrier).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VncPixelFormatPreset {
    /// 32-bit TrueColor BGRA8 LE (full 24-bit color, zero-swizzle GPUI native).
    #[default]
    TrueColor32,
    /// 16-bit HighColor RGB565 LE (50% wire bandwidth, L2 LUT decoded).
    HighColor16,
    /// 8-bit LowColor RGB332 (75% wire bandwidth, L1 LUT decoded).
    LowColor8,
}

impl VncPixelFormatPreset {
    pub const ALL: [Self; 3] = [Self::TrueColor32, Self::HighColor16, Self::LowColor8];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::TrueColor32 => 0,
            Self::HighColor16 => 1,
            Self::LowColor8 => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::HighColor16,
            2 => Self::LowColor8,
            _ => Self::TrueColor32,
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TrueColor32 => "true_color_32",
            Self::HighColor16 => "high_color_16",
            Self::LowColor8 => "low_color_8",
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::TrueColor32 => "32-bit",
            Self::HighColor16 => "16-bit",
            Self::LowColor8 => "8-bit",
        }
    }

    #[inline]
    pub const fn bits_per_pixel(self) -> u8 {
        match self {
            Self::TrueColor32 => 32,
            Self::HighColor16 => 16,
            Self::LowColor8 => 8,
        }
    }

    #[inline]
    pub const fn to_rfb_pixel_format(self) -> RfbPixelFormat {
        match self {
            Self::TrueColor32 => RfbPixelFormat::bgra32_le(),
            Self::HighColor16 => RfbPixelFormat::rgb565_le(),
            Self::LowColor8 => RfbPixelFormat::rgb332(),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "32" | "32bit" | "true_color_32" | "truecolor32" | "bgra32" => Some(Self::TrueColor32),
            "16" | "16bit" | "high_color_16" | "highcolor16" | "rgb565" => Some(Self::HighColor16),
            "8" | "8bit" | "low_color_8" | "lowcolor8" | "rgb332" => Some(Self::LowColor8),
            _ => None,
        }
    }
}

/// Outgoing RFB keyboard encoding strategy (`[LIVE]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VncKeyboardMode {
    /// Use QEMU Extended Key Event (`-258`, scancode + keysym) when server advertises it;
    /// fall back automatically to RFC 6143 `KeyEvent` (X11 keysym).
    #[default]
    Auto,
    /// Always send RFC 6143 `KeyEvent` (X11 keysym only).
    KeysymOnly,
}

impl VncKeyboardMode {
    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::KeysymOnly => 1,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        if idx == 1 {
            Self::KeysymOnly
        } else {
            Self::Auto
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::KeysymOnly => "keysym_only",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "qemu" => Some(Self::Auto),
            "keysym" | "keysym_only" => Some(Self::KeysymOnly),
            _ => None,
        }
    }
}

/// Complete saved or ad-hoc VNC connection profile (NEVER contains plaintext passwords).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VncProfile {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    /// Optional username used for VeNCrypt `X509Plain` / `TLSPlain` authentication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Optional saved SSH host profile ID to tunnel this VNC connection through (`-L 127.0.0.1:<ephemeral>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_ssh_host_id: Option<String>,
    pub security_mode: VncSecurityMode,
    pub tls_cert_policy: VncTlsCertPolicy,
    /// Explicitly permits unencrypted authentication (`VncAuth` / `VeNCrypt Plain` over
    /// plaintext TCP) without prompting. Defaults to `false` (fail-safe cleartext guard).
    #[serde(default)]
    pub allow_insecure_auth: bool,
    pub shared_session: bool,
    pub view_only: bool,
    pub connect_timeout_secs: u64,
    pub keepalive_secs: u64,
    pub auto_reconnect: bool,

    // Encoding & Quality (all live-adjustable mid-session!)
    pub encoding_preset: VncEncodingPreset,
    pub pixel_format: VncPixelFormatPreset,
    pub compression_level: u8,
    pub jpeg_enabled: bool,
    pub jpeg_quality: u8,
    pub target_fps: u16,
    pub continuous_updates: bool,
    pub cursor_mode: DesktopCursorMode,

    // Display & Input (all live-adjustable mid-session!)
    pub scaling_mode: DesktopScalingMode,
    pub dynamic_resize: bool,
    pub clipboard_mode: DesktopClipboardMode,
    pub keyboard_mode: VncKeyboardMode,
    pub scroll_speed_percent: u16,
    pub show_telemetry_hud: bool,

    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_tag: Option<String>,
}

impl Default for VncProfile {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            host: String::new(),
            port: DEFAULT_VNC_PORT,
            username: None,
            via_ssh_host_id: None,
            security_mode: VncSecurityMode::Auto,
            tls_cert_policy: VncTlsCertPolicy::Tofu,
            allow_insecure_auth: false,
            shared_session: true,
            view_only: false,
            connect_timeout_secs: DEFAULT_CONNECT_TIMEOUT_SECS,
            keepalive_secs: DEFAULT_KEEPALIVE_SECS,
            auto_reconnect: true,
            encoding_preset: VncEncodingPreset::Auto,
            pixel_format: VncPixelFormatPreset::TrueColor32,
            compression_level: DEFAULT_COMPRESSION_LEVEL,
            jpeg_enabled: true,
            jpeg_quality: DEFAULT_JPEG_QUALITY,
            target_fps: DEFAULT_TARGET_FPS,
            continuous_updates: true,
            cursor_mode: DesktopCursorMode::Local,
            scaling_mode: DesktopScalingMode::Fit,
            dynamic_resize: true,
            clipboard_mode: DesktopClipboardMode::Bidirectional,
            keyboard_mode: VncKeyboardMode::Auto,
            scroll_speed_percent: 100,
            show_telemetry_hud: false,
            favorite: false,
            color_tag: None,
        }
    }
}

impl VncProfile {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into().trim().to_string(),
            port,
            ..Self::default()
        }
    }

    pub fn sanitized(mut self) -> Self {
        self.host = self.host.trim().to_string();
        self.name = self.name.trim().to_string();
        self.username = self
            .username
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        self.via_ssh_host_id = self
            .via_ssh_host_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        self.connect_timeout_secs = self.connect_timeout_secs.clamp(1, 120);
        self.keepalive_secs = self.keepalive_secs.min(600);
        self.compression_level = self.compression_level.min(9);
        self.jpeg_quality = self.jpeg_quality.min(9);
        self.target_fps = if self.target_fps == 0 {
            0
        } else {
            self.target_fps.clamp(1, 120)
        };
        self.scroll_speed_percent = self.scroll_speed_percent.clamp(25, 400);
        self
    }

    /// Formats `host:port` (bracketing bare IPv6 literals).
    pub fn endpoint_string(&self) -> String {
        let host = self.host.trim();
        if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{}", self.port)
        } else {
            format!("{host}:{}", self.port)
        }
    }

    /// Canonical transport scheme (`"vncs"` for TLS wrapper, `"vnc"` otherwise).
    #[inline]
    pub const fn scheme(&self) -> &'static str {
        if matches!(self.security_mode, VncSecurityMode::TlsWrapper) {
            VNCS_TRANSPORT_ID
        } else {
            VNC_TRANSPORT_ID
        }
    }

    pub fn display_name(&self) -> String {
        let trimmed = self.name.trim();
        if trimmed.is_empty() {
            self.endpoint_string()
        } else {
            trimmed.to_string()
        }
    }

    pub fn display_subtitle(&self) -> String {
        format!("{}://{}", self.scheme(), self.endpoint_string())
    }

    pub fn validate(&self) -> Result<(), VncConfigError> {
        let host = self.host.trim();
        if host.is_empty() {
            return Err(VncConfigError::EmptyHost);
        }
        if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(VncConfigError::InvalidHost(host.to_string()));
        }
        if self.port == 0 {
            return Err(VncConfigError::InvalidPort);
        }
        Ok(())
    }

    /// Produces the initial [`DesktopLiveSettings`] (including VNC protocol extras) for this profile.
    pub fn to_live_settings(&self) -> DesktopLiveSettings {
        let mut extra = serde_json::Map::new();
        extra.insert(
            EXTRA_ENCODING_PRESET.to_string(),
            serde_json::Value::String(self.encoding_preset.as_str().to_string()),
        );
        extra.insert(
            EXTRA_PIXEL_FORMAT.to_string(),
            serde_json::Value::String(self.pixel_format.as_str().to_string()),
        );
        extra.insert(
            EXTRA_JPEG_ENABLED.to_string(),
            serde_json::Value::Bool(self.jpeg_enabled),
        );
        extra.insert(
            EXTRA_CONTINUOUS_UPDATES.to_string(),
            serde_json::Value::Bool(self.continuous_updates),
        );
        extra.insert(
            EXTRA_KEYBOARD_MODE.to_string(),
            serde_json::Value::String(self.keyboard_mode.as_str().to_string()),
        );
        extra.insert(
            EXTRA_KEEPALIVE_SECS.to_string(),
            serde_json::Value::Number(serde_json::Number::from(self.keepalive_secs)),
        );

        let quality_preset = if !self.jpeg_enabled {
            DesktopQualityPreset::Lossless
        } else if self.jpeg_quality >= 8 && self.pixel_format == VncPixelFormatPreset::TrueColor32 {
            DesktopQualityPreset::High
        } else if self.pixel_format != VncPixelFormatPreset::TrueColor32 || self.jpeg_quality <= 4 {
            DesktopQualityPreset::LowBandwidth
        } else {
            DesktopQualityPreset::Auto
        };

        DesktopLiveSettings {
            scaling_mode: self.scaling_mode,
            view_only: self.view_only,
            capture_all_keys: false,
            dynamic_resize: self.dynamic_resize,
            clipboard_mode: self.clipboard_mode,
            cursor_mode: self.cursor_mode,
            target_fps: self.target_fps,
            quality_preset,
            compression_level: self.compression_level,
            jpeg_quality: self.jpeg_quality,
            scroll_speed_percent: self.scroll_speed_percent,
            show_telemetry_hud: self.show_telemetry_hud,
            protocol_extra: extra,
        }
    }

    /// Encodes this non-secret profile into a Pawsh [`SessionTarget`] (`"vnc"` or `"vncs"`).
    pub fn to_session_target(&self) -> SessionTarget {
        let scheme = self.scheme();
        let clean = self.clone().sanitized();
        let mut target = SessionTarget::custom(scheme, clean.display_name(), &clean)
            .unwrap_or_else(|_| SessionTarget {
                transport_id: scheme.to_string(),
                label: clean.display_name(),
                subtitle: None,
                icon_path: None,
                color_tag: None,
                env_tag: None,
                payload: serde_json::Value::Null,
            });
        target.subtitle = Some(clean.display_subtitle());
        target.icon_path = Some(pawsh_ui::IconName::ScreenShare.asset_path().to_string());
        target.color_tag.clone_from(&clean.color_tag);
        target
    }

    /// Decodes a validated [`VncProfile`] from a [`SessionTarget`] for `"vnc"` or `"vncs"`.
    pub fn from_session_target(target: &SessionTarget) -> Result<Self, TransportError> {
        let is_vncs = match target.transport_id.as_str() {
            VNC_TRANSPORT_ID => false,
            VNCS_TRANSPORT_ID => true,
            other => {
                return Err(TransportError::Other(format!(
                    "expected transport_id 'vnc' or 'vncs', got '{other}'"
                )));
            }
        };

        if let Some(uri) = target.payload.as_str() {
            let mut parsed = parse_vnc_uri(uri)
                .map_err(|err| TransportError::Other(format!("invalid VNC URI: {err}")))?;
            if is_vncs {
                parsed.security_mode = VncSecurityMode::TlsWrapper;
            }
            return Ok(parsed.sanitized());
        }

        if let Some(uri) = target
            .payload
            .as_object()
            .and_then(|obj| obj.get("uri"))
            .and_then(serde_json::Value::as_str)
        {
            let mut parsed = parse_vnc_uri(uri)
                .map_err(|err| TransportError::Other(format!("invalid VNC URI: {err}")))?;
            if is_vncs {
                parsed.security_mode = VncSecurityMode::TlsWrapper;
            }
            return Ok(parsed.sanitized());
        }

        let mut profile: Self = target
            .decode_payload()
            .map_err(|err| TransportError::Other(format!("invalid VNC profile payload: {err}")))?;
        if is_vncs && profile.security_mode == VncSecurityMode::Auto {
            profile.security_mode = VncSecurityMode::TlsWrapper;
        }
        profile = profile.sanitized();
        profile
            .validate()
            .map_err(|err| TransportError::Other(err.to_string()))?;
        Ok(profile)
    }
}

/// Live-adjustable VNC runtime settings parsed cleanly from [`DesktopLiveSettings`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VncLiveConfig {
    pub encoding_preset: VncEncodingPreset,
    pub pixel_format: VncPixelFormatPreset,
    pub compression_level: u8,
    pub jpeg_enabled: bool,
    pub jpeg_quality: u8,
    pub target_fps: u16,
    pub continuous_updates: bool,
    pub cursor_mode: DesktopCursorMode,
    pub scaling_mode: DesktopScalingMode,
    pub dynamic_resize: bool,
    pub view_only: bool,
    pub clipboard_mode: DesktopClipboardMode,
    pub keyboard_mode: VncKeyboardMode,
    pub scroll_speed_percent: u16,
    pub keepalive_secs: u64,
    pub show_telemetry_hud: bool,
}

impl VncLiveConfig {
    pub fn from_profile(profile: &VncProfile) -> Self {
        Self {
            encoding_preset: profile.encoding_preset,
            pixel_format: profile.pixel_format,
            compression_level: profile.compression_level.min(9),
            jpeg_enabled: profile.jpeg_enabled,
            jpeg_quality: profile.jpeg_quality.min(9),
            target_fps: if profile.target_fps == 0 {
                0
            } else {
                profile.target_fps.clamp(1, 120)
            },
            continuous_updates: profile.continuous_updates,
            cursor_mode: profile.cursor_mode,
            scaling_mode: profile.scaling_mode,
            dynamic_resize: profile.dynamic_resize,
            view_only: profile.view_only,
            clipboard_mode: profile.clipboard_mode,
            keyboard_mode: profile.keyboard_mode,
            scroll_speed_percent: profile.scroll_speed_percent.clamp(25, 400),
            keepalive_secs: profile.keepalive_secs.min(600),
            show_telemetry_hud: profile.show_telemetry_hud,
        }
    }

    /// Merges a [`DesktopLiveSettings`] update onto `self`, translating both universal fields
    /// (such as `quality_preset`, `compression_level`, `jpeg_quality`) and VNC `protocol_extra`.
    pub fn apply_live_settings(&mut self, live: &DesktopLiveSettings) {
        self.scaling_mode = live.scaling_mode;
        self.view_only = live.view_only;
        self.dynamic_resize = live.dynamic_resize;
        self.clipboard_mode = live.clipboard_mode;
        self.cursor_mode = live.cursor_mode;
        self.target_fps = if live.target_fps == 0 {
            0
        } else {
            live.target_fps.clamp(1, 120)
        };
        self.compression_level = live.compression_level.min(9);
        self.jpeg_quality = live.jpeg_quality.min(9);
        self.scroll_speed_percent = live.scroll_speed_percent.clamp(25, 400);
        self.show_telemetry_hud = live.show_telemetry_hud;

        // Apply quality preset hint unless explicitly overridden in protocol_extra.
        match live.quality_preset {
            DesktopQualityPreset::Lossless => {
                self.jpeg_enabled = false;
            }
            DesktopQualityPreset::High
            | DesktopQualityPreset::Balanced
            | DesktopQualityPreset::Auto
            | DesktopQualityPreset::LowBandwidth => {
                self.jpeg_enabled = true;
            }
        }

        if let Some(s) = live
            .protocol_extra
            .get(EXTRA_ENCODING_PRESET)
            .and_then(serde_json::Value::as_str)
            && let Some(preset) = VncEncodingPreset::parse(s)
        {
            self.encoding_preset = preset;
        }
        if let Some(s) = live
            .protocol_extra
            .get(EXTRA_PIXEL_FORMAT)
            .and_then(serde_json::Value::as_str)
            && let Some(pf) = VncPixelFormatPreset::parse(s)
        {
            self.pixel_format = pf;
        }
        if let Some(b) = live
            .protocol_extra
            .get(EXTRA_JPEG_ENABLED)
            .and_then(serde_json::Value::as_bool)
        {
            self.jpeg_enabled = b;
        }
        if let Some(b) = live
            .protocol_extra
            .get(EXTRA_CONTINUOUS_UPDATES)
            .and_then(serde_json::Value::as_bool)
        {
            self.continuous_updates = b;
        }
        if let Some(s) = live
            .protocol_extra
            .get(EXTRA_KEYBOARD_MODE)
            .and_then(serde_json::Value::as_str)
            && let Some(km) = VncKeyboardMode::parse(s)
        {
            self.keyboard_mode = km;
        }
        if let Some(secs) = live
            .protocol_extra
            .get(EXTRA_KEEPALIVE_SECS)
            .and_then(serde_json::Value::as_u64)
        {
            self.keepalive_secs = secs.min(600);
        }
    }
}

/// Errors produced when parsing or validating VNC URIs and profiles.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum VncConfigError {
    #[error("hostname or IP address is required")]
    EmptyHost,
    #[error("invalid hostname '{0}'")]
    InvalidHost(String),
    #[error("port must be between 1 and 65535")]
    InvalidPort,
    #[error("invalid query parameter '{key}={value}'")]
    InvalidQueryParam { key: String, value: String },
    #[error("unrecognized VNC target '{0}'")]
    InvalidUri(String),
}

/// Parses a `vnc://`, `vncs://`, or CLI shorthand (`vnc host[:display|:port]`, `vnc host port`)
/// into a validated [`VncProfile`].
///
/// Classic VNC display numbers `0..=99` after `:` (e.g. `vnc://host:1` or `vnc 10.0.0.5:2`)
/// automatically map to TCP ports `5900 + display` (`5901`, `5902`). Explicit ports `>= 100`
/// (e.g. `:5900`, `:5901`, `:15900`) are used verbatim.
pub fn parse_vnc_uri(raw: &str) -> Result<VncProfile, VncConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(VncConfigError::EmptyHost);
    }

    // 1. URI schemes: `vnc://...` or `vncs://...`
    if let Some((is_tls_wrapper, rest)) = strip_vnc_scheme(trimmed) {
        let (authority, query) = match rest.split_once('?') {
            Some((a, q)) => (a.trim_end_matches('/'), Some(q)),
            None => (rest.trim_end_matches('/'), None),
        };
        let (user_opt, host_port) = split_optional_userinfo(authority);
        let (host, port_opt) = split_vnc_host_port(host_port)?;
        let mut profile = VncProfile::new(host, port_opt.unwrap_or(DEFAULT_VNC_PORT));
        profile.username = user_opt;
        if is_tls_wrapper {
            profile.security_mode = VncSecurityMode::TlsWrapper;
        }
        if let Some(q) = query {
            apply_query_params(&mut profile, q)?;
        }
        profile = profile.sanitized();
        profile.validate()?;
        return Ok(profile);
    }

    // 2. CLI shorthands: `vnc host[:display|:port]` or `vnc host port`
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.len() >= 2 {
        let cmd = tokens[0].to_ascii_lowercase();
        if cmd == "vnc" || cmd == "vncs" {
            let (host, port_opt) = if tokens.len() >= 3 {
                let raw_port = tokens[2]
                    .trim_start_matches(':')
                    .parse::<u16>()
                    .map_err(|_| VncConfigError::InvalidPort)?;
                (
                    tokens[1].to_string(),
                    Some(normalize_vnc_port_or_display(raw_port)),
                )
            } else {
                split_vnc_host_port(tokens[1])?
            };
            let mut profile = VncProfile::new(host, port_opt.unwrap_or(DEFAULT_VNC_PORT));
            if cmd == "vncs" {
                profile.security_mode = VncSecurityMode::TlsWrapper;
            }
            profile = profile.sanitized();
            profile.validate()?;
            return Ok(profile);
        }
    }

    Err(VncConfigError::InvalidUri(trimmed.to_string()))
}

fn strip_vnc_scheme(raw: &str) -> Option<(bool, &str)> {
    if let Some(prefix) = raw.get(..7)
        && prefix.eq_ignore_ascii_case("vncs://")
    {
        return Some((true, &raw[7..]));
    }
    if let Some(prefix) = raw.get(..6)
        && prefix.eq_ignore_ascii_case("vnc://")
    {
        return Some((false, &raw[6..]));
    }
    None
}

fn split_optional_userinfo(authority: &str) -> (Option<String>, &str) {
    if let Some((user_part, host_part)) = authority.rsplit_once('@') {
        // Deliberately ignore any `:password` segment in URIs so passwords never enter SessionTarget!
        let user = user_part.split(':').next().unwrap_or("").trim();
        let username = (!user.is_empty()).then(|| user.to_string());
        (username, host_part)
    } else {
        (None, authority)
    }
}

/// Maps VNC display numbers `0..=99` to `5900 + display` while preserving explicit ports `>= 100`.
pub const fn normalize_vnc_port_or_display(raw: u16) -> u16 {
    if raw < 100 {
        DEFAULT_VNC_PORT + raw
    } else {
        raw
    }
}

fn split_vnc_host_port(authority: &str) -> Result<(String, Option<u16>), VncConfigError> {
    let trimmed = authority.trim();
    if trimmed.is_empty() {
        return Err(VncConfigError::EmptyHost);
    }

    // Double-colon `host::5901` explicitly forces raw TCP port (standard TigerVNC/RealVNC syntax).
    if let Some((host_part, port_str)) = trimmed.rsplit_once("::")
        && !host_part.is_empty()
        && !port_str.is_empty()
        && !port_str.contains(':')
    {
        let clean_host = host_part.trim_start_matches('[').trim_end_matches(']');
        let port = port_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or(VncConfigError::InvalidPort)?;
        return Ok((clean_host.to_string(), Some(port)));
    }

    if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((ipv6, after)) = rest.split_once(']') else {
            return Err(VncConfigError::InvalidHost(trimmed.to_string()));
        };
        if ipv6.is_empty() {
            return Err(VncConfigError::EmptyHost);
        }
        if after.is_empty() {
            return Ok((ipv6.to_string(), None));
        }
        let port_str = after
            .strip_prefix(':')
            .ok_or_else(|| VncConfigError::InvalidHost(trimmed.to_string()))?;
        let raw_num = port_str
            .parse::<u16>()
            .map_err(|_| VncConfigError::InvalidPort)?;
        return Ok((
            ipv6.to_string(),
            Some(normalize_vnc_port_or_display(raw_num)),
        ));
    }

    if let Some((h, p_str)) = trimmed.rsplit_once(':')
        && !h.contains(':')
    {
        if h.is_empty() {
            return Err(VncConfigError::EmptyHost);
        }
        let raw_num = p_str
            .parse::<u16>()
            .map_err(|_| VncConfigError::InvalidPort)?;
        return Ok((h.to_string(), Some(normalize_vnc_port_or_display(raw_num))));
    }

    Ok((trimmed.to_string(), None))
}

fn apply_query_params(profile: &mut VncProfile, query: &str) -> Result<(), VncConfigError> {
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, "1"));
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "security" | "sec" => {
                profile.security_mode = VncSecurityMode::parse(val).ok_or_else(|| {
                    VncConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    }
                })?;
            }
            "tls" | "cert" | "cert_policy" => {
                profile.tls_cert_policy = VncTlsCertPolicy::parse(val).ok_or_else(|| {
                    VncConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    }
                })?;
            }
            "encoding" | "enc" => {
                profile.encoding_preset = VncEncodingPreset::parse(val).ok_or_else(|| {
                    VncConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    }
                })?;
            }
            "depth" | "bpp" | "pixel_format" => {
                profile.pixel_format = VncPixelFormatPreset::parse(val).ok_or_else(|| {
                    VncConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    }
                })?;
            }
            "quality" | "jpeg" => {
                let q = val
                    .parse::<u8>()
                    .map_err(|_| VncConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    })?;
                profile.jpeg_quality = q.min(9);
            }
            "compress" | "compression" => {
                let c = val
                    .parse::<u8>()
                    .map_err(|_| VncConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    })?;
                profile.compression_level = c.min(9);
            }
            "fps" | "target_fps" => {
                let fps = val
                    .parse::<u16>()
                    .map_err(|_| VncConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    })?;
                profile.target_fps = fps;
            }
            "shared" => profile.shared_session = parse_bool_flag(val),
            "via_ssh" | "via_ssh_host" | "via_ssh_host_id" if !val.is_empty() => {
                profile.via_ssh_host_id = Some(val.to_string());
            }
            "view_only" | "viewonly" => profile.view_only = parse_bool_flag(val),
            "resize" | "dynamic_resize" => profile.dynamic_resize = parse_bool_flag(val),
            "continuous" => profile.continuous_updates = parse_bool_flag(val),
            "name" if !val.is_empty() => profile.name = val.to_string(),
            _ => {}
        }
    }
    Ok(())
}

fn parse_bool_flag(val: &str) -> bool {
    matches!(
        val.to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Persisted TOML settings stored under `[plugins.settings."pawsh.vnc"]`.
///
/// Passwords are NEVER serialized here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VncPluginConfig {
    pub default_security_mode: VncSecurityMode,
    pub default_tls_cert_policy: VncTlsCertPolicy,
    pub default_encoding_preset: VncEncodingPreset,
    pub default_pixel_format: VncPixelFormatPreset,
    pub default_compression_level: u8,
    pub default_jpeg_enabled: bool,
    pub default_jpeg_quality: u8,
    pub default_target_fps: u16,
    pub default_continuous_updates: bool,
    pub default_cursor_mode: DesktopCursorMode,
    pub default_scaling_mode: DesktopScalingMode,
    pub default_dynamic_resize: bool,
    pub default_clipboard_mode: DesktopClipboardMode,
    pub default_keyboard_mode: VncKeyboardMode,
    pub default_shared_session: bool,
    pub default_view_only: bool,
    pub default_connect_timeout_secs: u64,
    pub default_keepalive_secs: u64,
    pub default_auto_reconnect: bool,
    pub default_show_telemetry_hud: bool,
    /// Saved TOFU TLS certificate fingerprints keyed by `"host:port"` -> `"SHA256:<hex>"`.
    pub known_certs: BTreeMap<String, String>,
    /// Saved VNC connection profiles.
    pub hosts: Vec<VncProfile>,
}

impl Default for VncPluginConfig {
    fn default() -> Self {
        Self {
            default_security_mode: VncSecurityMode::Auto,
            default_tls_cert_policy: VncTlsCertPolicy::Tofu,
            default_encoding_preset: VncEncodingPreset::Auto,
            default_pixel_format: VncPixelFormatPreset::TrueColor32,
            default_compression_level: DEFAULT_COMPRESSION_LEVEL,
            default_jpeg_enabled: true,
            default_jpeg_quality: DEFAULT_JPEG_QUALITY,
            default_target_fps: DEFAULT_TARGET_FPS,
            default_continuous_updates: true,
            default_cursor_mode: DesktopCursorMode::Local,
            default_scaling_mode: DesktopScalingMode::Fit,
            default_dynamic_resize: true,
            default_clipboard_mode: DesktopClipboardMode::Bidirectional,
            default_keyboard_mode: VncKeyboardMode::Auto,
            default_shared_session: true,
            default_view_only: false,
            default_connect_timeout_secs: DEFAULT_CONNECT_TIMEOUT_SECS,
            default_keepalive_secs: DEFAULT_KEEPALIVE_SECS,
            default_auto_reconnect: true,
            default_show_telemetry_hud: false,
            known_certs: BTreeMap::new(),
            hosts: Vec::new(),
        }
    }
}

impl VncPluginConfig {
    /// Parses persisted TOML config safely with defaults and clamping for legacy/partial files.
    pub fn from_toml_value(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .cloned()
            .and_then(|v| v.try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.default_compression_level = cfg.default_compression_level.min(9);
        cfg.default_jpeg_quality = cfg.default_jpeg_quality.min(9);
        cfg.default_target_fps = if cfg.default_target_fps == 0 {
            0
        } else {
            cfg.default_target_fps.clamp(1, 120)
        };
        cfg.default_connect_timeout_secs = cfg.default_connect_timeout_secs.clamp(1, 120);
        cfg.default_keepalive_secs = cfg.default_keepalive_secs.min(600);
        cfg.hosts = cfg.hosts.into_iter().map(VncProfile::sanitized).collect();
        cfg
    }

    pub fn to_toml_value(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }

    /// Creates a new [`VncProfile`] pre-populated with global plugin defaults.
    pub fn new_profile_from_defaults(&self) -> VncProfile {
        VncProfile {
            security_mode: self.default_security_mode,
            tls_cert_policy: self.default_tls_cert_policy,
            shared_session: self.default_shared_session,
            view_only: self.default_view_only,
            connect_timeout_secs: self.default_connect_timeout_secs,
            keepalive_secs: self.default_keepalive_secs,
            auto_reconnect: self.default_auto_reconnect,
            encoding_preset: self.default_encoding_preset,
            pixel_format: self.default_pixel_format,
            compression_level: self.default_compression_level,
            jpeg_enabled: self.default_jpeg_enabled,
            jpeg_quality: self.default_jpeg_quality,
            target_fps: self.default_target_fps,
            continuous_updates: self.default_continuous_updates,
            cursor_mode: self.default_cursor_mode,
            scaling_mode: self.default_scaling_mode,
            dynamic_resize: self.default_dynamic_resize,
            clipboard_mode: self.default_clipboard_mode,
            keyboard_mode: self.default_keyboard_mode,
            show_telemetry_hud: self.default_show_telemetry_hud,
            ..VncProfile::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vnc_uris_displays_ipv6_and_shorthands() {
        let p1 = parse_vnc_uri("vnc://192.168.1.10").unwrap();
        assert_eq!(p1.host, "192.168.1.10");
        assert_eq!(p1.port, 5900);
        assert_eq!(p1.security_mode, VncSecurityMode::Auto);

        // Display `:2` maps to 5902
        let p2 = parse_vnc_uri("vnc://workstation.lan:2?encoding=zrle&depth=16&fps=30&view_only=1")
            .unwrap();
        assert_eq!(p2.host, "workstation.lan");
        assert_eq!(p2.port, 5902);
        assert_eq!(p2.encoding_preset, VncEncodingPreset::Zrle);
        assert_eq!(p2.pixel_format, VncPixelFormatPreset::HighColor16);
        assert_eq!(p2.target_fps, 30);
        assert!(p2.view_only);

        // Double-colon forces raw port
        let p3 = parse_vnc_uri("vnc://[::1]::5910").unwrap();
        assert_eq!(p3.host, "::1");
        assert_eq!(p3.port, 5910);

        // vncs:// forces TlsWrapper and strips any inline password from userinfo!
        let p4 = parse_vnc_uri("vncs://alice:supersecret@10.0.0.5:5901").unwrap();
        assert_eq!(p4.security_mode, VncSecurityMode::TlsWrapper);
        assert_eq!(p4.username.as_deref(), Some("alice"));
        assert_eq!(p4.port, 5901);
        let serialized = serde_json::to_string(&p4.to_session_target()).unwrap();
        assert!(!serialized.contains("supersecret"));

        // CLI shorthand
        let p5 = parse_vnc_uri("vnc devbox:1").unwrap();
        assert_eq!(p5.host, "devbox");
        assert_eq!(p5.port, 5901);
    }

    #[test]
    fn rejects_invalid_hosts_and_ports() {
        assert!(matches!(parse_vnc_uri(""), Err(VncConfigError::EmptyHost)));
        assert!(matches!(
            parse_vnc_uri("vnc://"),
            Err(VncConfigError::EmptyHost)
        ));
        assert!(matches!(
            parse_vnc_uri("vnc://host::0"),
            Err(VncConfigError::InvalidPort)
        ));
        assert!(matches!(
            parse_vnc_uri("rdp://10.0.0.1"),
            Err(VncConfigError::InvalidUri(_))
        ));
    }

    #[test]
    fn toml_config_and_session_target_roundtrip_and_clamp_legacy_values() {
        let mut prof = VncProfile::new("10.0.0.20", 5901);
        prof.name = "Lab Desktop".to_string();
        prof.encoding_preset = VncEncodingPreset::Tight;
        prof.pixel_format = VncPixelFormatPreset::HighColor16;
        prof.compression_level = 8;
        prof.jpeg_quality = 6;
        let target = prof.to_session_target();
        assert_eq!(target.transport_id, "vnc");
        let restored = VncProfile::from_session_target(&target).unwrap();
        assert_eq!(restored, prof);

        let mut cfg = VncPluginConfig {
            default_compression_level: 99,
            default_jpeg_quality: 99,
            default_target_fps: 999,
            default_connect_timeout_secs: 0,
            default_keepalive_secs: 9999,
            hosts: vec![prof],
            ..VncPluginConfig::default()
        };
        cfg.known_certs
            .insert("10.0.0.20:5901".to_string(), "SHA256:abcd".to_string());
        let val = cfg.to_toml_value();
        let loaded = VncPluginConfig::from_toml_value(Some(&val));
        assert_eq!(loaded.default_compression_level, 9);
        assert_eq!(loaded.default_jpeg_quality, 9);
        assert_eq!(loaded.default_target_fps, 120);
        assert_eq!(loaded.default_connect_timeout_secs, 1);
        assert_eq!(loaded.default_keepalive_secs, 600);
        assert_eq!(
            loaded.known_certs.get("10.0.0.20:5901").map(String::as_str),
            Some("SHA256:abcd")
        );
        assert_eq!(loaded.hosts.len(), 1);
    }

    #[test]
    fn allow_insecure_auth_defaults_to_false_for_legacy_profiles_and_roundtrips() {
        // Default constructor & URI parser always fail safe (`allow_insecure_auth == false`).
        assert!(!VncProfile::default().allow_insecure_auth);
        assert!(!VncProfile::new("10.0.0.5", 5900).allow_insecure_auth);
        assert!(
            !VncPluginConfig::default()
                .new_profile_from_defaults()
                .allow_insecure_auth
        );
        assert!(
            !parse_vnc_uri("vnc://10.0.0.5:5900?allow_insecure_auth=1")
                .unwrap()
                .allow_insecure_auth
        );

        // Legacy TOML config missing `allow_insecure_auth` deserializes cleanly with `false`.
        let legacy_toml: toml::Value = toml::from_str(
            r#"
            default_security_mode = "auto"

            [[hosts]]
            id = "legacy-host-1"
            name = "Legacy Server"
            host = "192.168.10.20"
            port = 5900
            security_mode = "auto"
            tls_cert_policy = "tofu"
            "#,
        )
        .unwrap();
        let cfg = VncPluginConfig::from_toml_value(Some(&legacy_toml));
        assert_eq!(cfg.hosts.len(), 1);
        assert_eq!(cfg.hosts[0].id, "legacy-host-1");
        assert!(!cfg.hosts[0].allow_insecure_auth);

        // Legacy JSON SessionTarget missing `allow_insecure_auth` decodes with `false`.
        let legacy_target = SessionTarget {
            transport_id: VNC_TRANSPORT_ID.to_string(),
            label: "Legacy".to_string(),
            subtitle: None,
            icon_path: None,
            color_tag: None,
            env_tag: None,
            payload: serde_json::json!({
                "id": "legacy-json-1",
                "host": "10.0.0.9",
                "port": 5901
            }),
        };
        let decoded = VncProfile::from_session_target(&legacy_target).unwrap();
        assert!(!decoded.allow_insecure_auth);

        // Explicit opt-in `allow_insecure_auth = true` round-trips via TOML and SessionTarget.
        let mut opted_in = VncProfile::new("10.0.0.30", 5900);
        opted_in.allow_insecure_auth = true;
        let target = opted_in.to_session_target();
        let restored = VncProfile::from_session_target(&target).unwrap();
        assert!(restored.allow_insecure_auth);

        let mut cfg_opt = VncPluginConfig::default();
        cfg_opt.hosts.push(opted_in);
        let loaded = VncPluginConfig::from_toml_value(Some(&cfg_opt.to_toml_value()));
        assert!(loaded.hosts[0].allow_insecure_auth);
    }
}
