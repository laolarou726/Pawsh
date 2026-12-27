//! Complete RDP connection profiles, global defaults, URI parser (`rdp://...`, `rdp host`, `mstsc host`),
//! `[LIVE]` vs `[RECONNECT]` settings mapping, and TOML persistence for `"pawsh.rdp"`.
//!
//! Security invariant: plaintext passwords are NEVER stored in [`RdpProfile`], [`RdpPluginConfig`],
//! `config.toml`, or [`SessionTarget::payload`].

use crate::{
    SCHEME_RDP, gateway::RdpGatewayConfig, i18n::RdpKey, multi_monitor::RdpMonitorLayoutMode,
    rdpdr::RdpDriveRedirectConfig,
};
use pawsh_core::{
    DesktopClipboardMode, DesktopCursorMode, DesktopLiveSettings, DesktopQualityPreset,
    DesktopScalingMode, DesktopSize, MAX_DESKTOP_HEIGHT, MAX_DESKTOP_WIDTH, SessionTarget,
    TransportError,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Standard RDP TCP port (`3389`).
pub const DEFAULT_RDP_PORT: u16 = 3389;

/// Minimum RDP desktop width/height per MS-RDPEDISP (`200px`).
pub const MIN_RDP_DIMENSION: u16 = 200;

/// Maximum RDP desktop width per MS-RDPEDISP (`8192px`, matches `MAX_DESKTOP_WIDTH`).
#[allow(
    clippy::cast_possible_truncation,
    reason = "MAX_DESKTOP_WIDTH (8192) fits comfortably inside u16"
)]
pub const MAX_RDP_WIDTH: u16 = MAX_DESKTOP_WIDTH as u16;

/// Maximum RDP desktop height (matches `MAX_DESKTOP_HEIGHT = 4320`).
#[allow(
    clippy::cast_possible_truncation,
    reason = "MAX_DESKTOP_HEIGHT (4320) fits comfortably inside u16"
)]
pub const MAX_RDP_HEIGHT: u16 = MAX_DESKTOP_HEIGHT as u16;

/// Default TCP/RDP connection timeout in seconds.
pub const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 15;

/// Default target frame-rate cap (60 FPS).
pub const DEFAULT_TARGET_FPS: u16 = 60;

/// Default remote DPI scale factor (`100%`).
pub const DEFAULT_DPI_SCALE_PERCENT: u16 = 100;

/// Allowed target FPS presets surfaced in UI controls.
pub const FPS_PRESETS: [u16; 4] = [15, 30, 60, 120];

/// Allowed DPI scale presets surfaced in UI controls (MS-RDPEDISP supports `100..=500`).
pub const DPI_SCALE_PRESETS: [u16; 5] = [100, 125, 150, 175, 200];

/// Keys stored inside [`DesktopLiveSettings::protocol_extra`] for RDP-specific `[LIVE]` settings.
pub const EXTRA_KEYBOARD_MODE: &str = "rdp.keyboard_mode";
pub const EXTRA_DPI_SCALE_PERCENT: &str = "rdp.dpi_scale_percent";
pub const EXTRA_PASSTHROUGH_SUPER: &str = "rdp.passthrough_super_key";
pub const EXTRA_SERVER_CURSOR: &str = "rdp.server_cursor";
pub const EXTRA_SUPPRESS_WHEN_HIDDEN: &str = "rdp.suppress_output_when_hidden";
pub const EXTRA_RECONNECT_POLICY: &str = "rdp.reconnect_policy";
pub const EXTRA_AUDIO_MUTED: &str = "rdp.audio_muted";

/// RDP security protocol negotiation mode (`[RECONNECT]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpSecurityProtocol {
    /// Negotiate NLA (CredSSP + TLS) with fallback to TLS if server does not require NLA.
    #[default]
    Auto,
    /// Require Network Level Authentication (CredSSP + TLS) before session creation.
    Nla,
    /// Legacy Enhanced RDP Security over TLS with graphical logon.
    Tls,
    /// Legacy Standard RDP Security (RC4 without TLS/NLA) — opt-in only with explicit warning.
    StandardRdp,
}

impl RdpSecurityProtocol {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Nla, Self::Tls, Self::StandardRdp];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Nla => 1,
            Self::Tls => 2,
            Self::StandardRdp => 3,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Nla,
            2 => Self::Tls,
            3 => Self::StandardRdp,
            _ => Self::Auto,
        }
    }

    #[inline]
    pub const fn message_key(self) -> RdpKey {
        match self {
            Self::Auto => RdpKey::SecAuto,
            Self::Nla => RdpKey::SecNla,
            Self::Tls => RdpKey::SecTls,
            Self::StandardRdp => RdpKey::SecStandard,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "nla" | "credssp" | "hybrid" => Some(Self::Nla),
            "tls" | "ssl" => Some(Self::Tls),
            "rdp" | "standard" | "standard_rdp" | "legacy" => Some(Self::StandardRdp),
            _ => None,
        }
    }
}

/// TLS server certificate verification policy (`[RECONNECT]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpTlsCertPolicy {
    /// Trust On First Use: verify OS roots first, then match persisted SHA-256 fingerprint or prompt.
    #[default]
    Tofu,
    /// Strictly verify certificate chain against OS trust store and server hostname.
    Strict,
    /// Accept any certificate without verification (high risk; labeled explicitly in UI).
    AcceptInvalid,
}

impl RdpTlsCertPolicy {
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
    pub const fn message_key(self) -> RdpKey {
        match self {
            Self::Tofu => RdpKey::CertTofu,
            Self::Strict => RdpKey::CertStrict,
            Self::AcceptInvalid => RdpKey::CertAcceptInvalid,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tofu" | "pin" => Some(Self::Tofu),
            "strict" | "verify" => Some(Self::Strict),
            "accept_invalid" | "insecure" | "ignore" => Some(Self::AcceptInvalid),
            _ => None,
        }
    }
}

/// Reconnect policy on unexpected disconnect (`[LIVE]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpReconnectPolicy {
    /// Automatically reconnect with exponential backoff (using `ServerAutoReconnect` cookie when available).
    #[default]
    Auto,
    /// Stay disconnected until the user clicks Reconnect.
    Manual,
    /// Do not attempt reconnection.
    Off,
}

impl RdpReconnectPolicy {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Manual, Self::Off];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Manual => 1,
            Self::Off => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Manual,
            2 => Self::Off,
            _ => Self::Auto,
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
            Self::Off => "off",
        }
    }

    #[inline]
    pub const fn message_key(self) -> RdpKey {
        match self {
            Self::Auto => RdpKey::ReconnectAuto,
            Self::Manual => RdpKey::ReconnectManual,
            Self::Off => RdpKey::ReconnectOff,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "manual" => Some(Self::Manual),
            "off" | "none" | "false" => Some(Self::Off),
            _ => None,
        }
    }
}

/// Standard fixed desktop resolution presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpResolutionPreset {
    Hd720,
    Hd768,
    Hd900,
    Fhd1080,
    Qhd1440,
    Uhd2160,
}

impl RdpResolutionPreset {
    pub const ALL: [Self; 6] = [
        Self::Hd720,
        Self::Hd768,
        Self::Hd900,
        Self::Fhd1080,
        Self::Qhd1440,
        Self::Uhd2160,
    ];

    #[inline]
    pub const fn dimensions(self) -> (u16, u16) {
        match self {
            Self::Hd720 => (1280, 720),
            Self::Hd768 => (1366, 768),
            Self::Hd900 => (1600, 900),
            Self::Fhd1080 => (1920, 1080),
            Self::Qhd1440 => (2560, 1440),
            Self::Uhd2160 => (3840, 2160),
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hd720 => "1280×720",
            Self::Hd768 => "1366×768",
            Self::Hd900 => "1600×900",
            Self::Fhd1080 => "1920×1080",
            Self::Qhd1440 => "2560×1440",
            Self::Uhd2160 => "3840×2160",
        }
    }
}

/// Display resolution strategy (`[LIVE via DISP]` when server supports MS-RDPEDISP; `[RECONNECT]` otherwise).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RdpResolutionMode {
    /// Dynamically resize remote desktop to match the Pawsh pane via MS-RDPEDISP.
    #[default]
    DynamicResize,
    /// Fixed standard resolution preset.
    Preset { preset: RdpResolutionPreset },
    /// Fixed custom `width × height` (width clamped even `200..=8192`, height `200..=4320`).
    Custom { width: u16, height: u16 },
}

impl RdpResolutionMode {
    /// Resolves target `(width, height)` given the current Pawsh viewport dimensions.
    pub fn resolve_dimensions(self, viewport: DesktopSize) -> (u16, u16) {
        let (raw_w, raw_h) = match self {
            Self::DynamicResize => (
                u16::try_from(viewport.width).unwrap_or(1280),
                u16::try_from(viewport.height).unwrap_or(720),
            ),
            Self::Preset { preset } => preset.dimensions(),
            Self::Custom { width, height } => (width, height),
        };
        clamp_rdp_dimensions(raw_w, raw_h)
    }

    #[inline]
    pub const fn is_dynamic(self) -> bool {
        matches!(self, Self::DynamicResize)
    }
}

/// Clamps RDP desktop dimensions to MS-RDPEDISP and `pawsh-core` limits (even width `200..=8192`,
/// height `200..=4320`).
#[inline]
pub const fn clamp_rdp_dimensions(width: u16, height: u16) -> (u16, u16) {
    let clamped_w = if width < MIN_RDP_DIMENSION {
        MIN_RDP_DIMENSION
    } else if width > MAX_RDP_WIDTH {
        MAX_RDP_WIDTH
    } else {
        width
    };
    // MS-RDPEDISP [2.2.2.2.1]: width MUST NOT be odd.
    let even_w = clamped_w & !1u16;
    let clamped_h = if height < MIN_RDP_DIMENSION {
        MIN_RDP_DIMENSION
    } else if height > MAX_RDP_HEIGHT {
        MAX_RDP_HEIGHT
    } else {
        height
    };
    (even_w, clamped_h)
}

/// Negotiated RDP color depth (`[RECONNECT]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpColorDepth {
    #[default]
    Bits32,
    Bits24,
    Bits16,
}

impl RdpColorDepth {
    pub const ALL: [Self; 3] = [Self::Bits32, Self::Bits24, Self::Bits16];

    #[inline]
    pub const fn bits(self) -> u32 {
        match self {
            Self::Bits32 => 32,
            Self::Bits24 => 24,
            Self::Bits16 => 16,
        }
    }

    #[inline]
    pub const fn bits_u8(self) -> u8 {
        match self {
            Self::Bits32 => 32,
            Self::Bits24 => 24,
            Self::Bits16 => 16,
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bits32 => "32-bit",
            Self::Bits24 => "24-bit",
            Self::Bits16 => "16-bit",
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Bits32 => 0,
            Self::Bits24 => 1,
            Self::Bits16 => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Bits24,
            2 => Self::Bits16,
            _ => Self::Bits32,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "32" | "32bit" | "bits32" => Some(Self::Bits32),
            "24" | "24bit" | "bits24" => Some(Self::Bits24),
            "16" | "16bit" | "bits16" => Some(Self::Bits16),
            _ => None,
        }
    }
}

/// Network bandwidth preset controlling `ConnectionType`, compression, and default experience flags (`[RECONNECT]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpNetworkPreset {
    #[default]
    Auto,
    Lan,
    Broadband,
    LowBandwidth,
    Custom,
}

impl RdpNetworkPreset {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Lan,
        Self::Broadband,
        Self::LowBandwidth,
        Self::Custom,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Lan => 1,
            Self::Broadband => 2,
            Self::LowBandwidth => 3,
            Self::Custom => 4,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Lan,
            2 => Self::Broadband,
            3 => Self::LowBandwidth,
            4 => Self::Custom,
            _ => Self::Auto,
        }
    }

    #[inline]
    pub const fn message_key(self) -> RdpKey {
        match self {
            Self::Auto => RdpKey::PresetAuto,
            Self::Lan => RdpKey::PresetLan,
            Self::Broadband => RdpKey::PresetBroadband,
            Self::LowBandwidth => RdpKey::PresetLowBandwidth,
            Self::Custom => RdpKey::PresetCustom,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "lan" => Some(Self::Lan),
            "broadband" | "wan" => Some(Self::Broadband),
            "low" | "low_bandwidth" | "modem" => Some(Self::LowBandwidth),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

/// Graphics transport & codec preference (`[RECONNECT]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpGraphicsPipeline {
    /// Pure-Rust MS-RDPEGFX (ClearCodec + RemoteFX Progressive + Planar + ZGFX) with FastPath fallback.
    #[default]
    AutoEgfx,
    /// FastPath Surface Commands (RemoteFX + NSCodec) + FastPath RLE/Bitmap.
    FastPathRemoteFx,
    /// Legacy FastPath RLE / Planar / Uncompressed bitmaps only.
    FastPathLegacy,
}

impl RdpGraphicsPipeline {
    pub const ALL: [Self; 3] = [Self::AutoEgfx, Self::FastPathRemoteFx, Self::FastPathLegacy];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::AutoEgfx => 0,
            Self::FastPathRemoteFx => 1,
            Self::FastPathLegacy => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::FastPathRemoteFx,
            2 => Self::FastPathLegacy,
            _ => Self::AutoEgfx,
        }
    }

    #[inline]
    pub const fn message_key(self) -> RdpKey {
        match self {
            Self::AutoEgfx => RdpKey::GfxAutoEgfx,
            Self::FastPathRemoteFx => RdpKey::GfxFastPathRfx,
            Self::FastPathLegacy => RdpKey::GfxFastPathLegacy,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "egfx" | "auto_egfx" => Some(Self::AutoEgfx),
            "rfx" | "remotefx" | "fastpath_rfx" | "fast_path_remote_fx" => {
                Some(Self::FastPathRemoteFx)
            }
            "legacy" | "rle" | "bitmap" | "fast_path_legacy" => Some(Self::FastPathLegacy),
            _ => None,
        }
    }
}

/// FastPath/ShareData bulk compression algorithm (`[RECONNECT]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpBulkCompression {
    /// Automatic: `XcrushRdp61` for Broadband/LowBandwidth; off for LAN when EGFX ZGFX is active.
    #[default]
    Auto,
    Off,
    Mppc8K,
    Mppc64K,
    NcrushRdp6,
    XcrushRdp61,
}

impl RdpBulkCompression {
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Off,
        Self::Mppc8K,
        Self::Mppc64K,
        Self::NcrushRdp6,
        Self::XcrushRdp61,
    ];

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Off => "Off",
            Self::Mppc8K => "MPPC 8K",
            Self::Mppc64K => "MPPC 64K",
            Self::NcrushRdp6 => "NCRUSH (RDP6)",
            Self::XcrushRdp61 => "XCRUSH (RDP6.1)",
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Off => 1,
            Self::Mppc8K => 2,
            Self::Mppc64K => 3,
            Self::NcrushRdp6 => 4,
            Self::XcrushRdp61 => 5,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Off,
            2 => Self::Mppc8K,
            3 => Self::Mppc64K,
            4 => Self::NcrushRdp6,
            5 => Self::XcrushRdp61,
            _ => Self::Auto,
        }
    }
}

/// Remote audio handling mode (`[RECONNECT]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpAudioMode {
    /// Do not play audio (`INFO_NOAUDIOPLAYBACK`).
    #[default]
    Disabled,
    /// Redirect remote audio to the local Pawsh client via MS-RDPEA (`rdpsnd`).
    PlayLocal,
    /// Leave audio playing on the remote host console (`INFO_REMOTECONSOLEAUDIO`).
    PlayOnServer,
}

impl RdpAudioMode {
    pub const ALL: [Self; 3] = [Self::Disabled, Self::PlayLocal, Self::PlayOnServer];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Disabled => 0,
            Self::PlayLocal => 1,
            Self::PlayOnServer => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::PlayLocal,
            2 => Self::PlayOnServer,
            _ => Self::Disabled,
        }
    }

    #[inline]
    pub const fn message_key(self) -> RdpKey {
        match self {
            Self::Disabled => RdpKey::AudioDisabled,
            Self::PlayLocal => RdpKey::AudioPlayLocal,
            Self::PlayOnServer => RdpKey::AudioPlayOnServer,
        }
    }
}

/// Keyboard input encoding mode (`[LIVE]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpKeyboardMode {
    /// Use hardware AT/XT scancodes for standard keys & shortcuts, and Unicode events for IME/non-ASCII text.
    #[default]
    Auto,
    /// Always prefer hardware AT/XT scancodes.
    Scancode,
    /// Prefer RDP Unicode key events for printable characters (layout-independent typing).
    Unicode,
}

impl RdpKeyboardMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Scancode, Self::Unicode];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Scancode => 1,
            Self::Unicode => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Scancode,
            2 => Self::Unicode,
            _ => Self::Auto,
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Scancode => "scancode",
            Self::Unicode => "unicode",
        }
    }

    #[inline]
    pub const fn message_key(self) -> RdpKey {
        match self {
            Self::Auto => RdpKey::KbAuto,
            Self::Scancode => RdpKey::KbScancode,
            Self::Unicode => RdpKey::KbUnicode,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "scancode" | "scan" => Some(Self::Scancode),
            "unicode" => Some(Self::Unicode),
            _ => None,
        }
    }
}

/// Granular RDP desktop experience flags mapped onto `PerformanceFlags` (`[RECONNECT]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct RdpExperienceFlags {
    pub show_wallpaper: bool,
    pub full_window_drag: bool,
    pub menu_animations: bool,
    pub visual_themes: bool,
    pub font_smoothing: bool,
    pub desktop_composition: bool,
    pub cursor_shadows: bool,
}

impl Default for RdpExperienceFlags {
    fn default() -> Self {
        Self::for_network_preset(RdpNetworkPreset::Auto)
    }
}

impl RdpExperienceFlags {
    /// Returns tuned defaults for a given [`RdpNetworkPreset`].
    pub const fn for_network_preset(preset: RdpNetworkPreset) -> Self {
        match preset {
            RdpNetworkPreset::Lan => Self {
                show_wallpaper: true,
                full_window_drag: true,
                menu_animations: true,
                visual_themes: true,
                font_smoothing: true,
                desktop_composition: true,
                cursor_shadows: true,
            },
            RdpNetworkPreset::Auto | RdpNetworkPreset::Broadband | RdpNetworkPreset::Custom => {
                Self {
                    show_wallpaper: false,
                    full_window_drag: false,
                    menu_animations: false,
                    visual_themes: true,
                    font_smoothing: true,
                    desktop_composition: false,
                    cursor_shadows: false,
                }
            }
            RdpNetworkPreset::LowBandwidth => Self {
                show_wallpaper: false,
                full_window_drag: false,
                menu_animations: false,
                visual_themes: false,
                font_smoothing: true,
                desktop_composition: false,
                cursor_shadows: false,
            },
        }
    }

    /// Converts these flags into IronRDP's `PerformanceFlags` bitmask.
    pub fn to_performance_flags(self) -> ironrdp_pdu::rdp::client_info::PerformanceFlags {
        use ironrdp_pdu::rdp::client_info::PerformanceFlags;

        let mut flags = PerformanceFlags::empty();
        if !self.show_wallpaper {
            flags |= PerformanceFlags::DISABLE_WALLPAPER;
        }
        if !self.full_window_drag {
            flags |= PerformanceFlags::DISABLE_FULLWINDOWDRAG;
        }
        if !self.menu_animations {
            flags |= PerformanceFlags::DISABLE_MENUANIMATIONS;
        }
        if !self.visual_themes {
            flags |= PerformanceFlags::DISABLE_THEMING;
        }
        if !self.cursor_shadows {
            flags |= PerformanceFlags::DISABLE_CURSOR_SHADOW;
        }
        if self.font_smoothing {
            flags |= PerformanceFlags::ENABLE_FONT_SMOOTHING;
        }
        if self.desktop_composition {
            flags |= PerformanceFlags::ENABLE_DESKTOP_COMPOSITION;
        }
        flags
    }
}

/// Complete saved or ad-hoc RDP connection profile (strictly non-secret; passwords are NEVER persisted).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RdpProfile {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Optional saved SSH host profile ID to tunnel this RDP connection through (`-L 127.0.0.1:<ephemeral>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_ssh_host_id: Option<String>,
    pub security_protocol: RdpSecurityProtocol,
    pub tls_cert_policy: RdpTlsCertPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_name: Option<String>,
    pub connect_timeout_secs: u64,
    pub reconnect_policy: RdpReconnectPolicy,
    pub suppress_output_when_hidden: bool,
    // --- Display ---
    pub resolution_mode: RdpResolutionMode,
    #[serde(default)]
    pub monitor_layout: RdpMonitorLayoutMode,
    pub dpi_scale_percent: u16,
    pub scaling_mode: DesktopScalingMode,
    pub color_depth: RdpColorDepth,
    // --- Performance & Experience ---
    pub network_preset: RdpNetworkPreset,
    pub graphics_pipeline: RdpGraphicsPipeline,
    pub bulk_compression: RdpBulkCompression,
    pub target_fps: u16,
    pub bitmap_caching: bool,
    pub lossy_compression: bool,
    pub experience: RdpExperienceFlags,
    // --- Input & Redirection ---
    pub clipboard_mode: DesktopClipboardMode,
    pub disable_clipboard_channel: bool,
    pub audio_mode: RdpAudioMode,
    #[serde(default)]
    pub audio_muted: bool,
    #[serde(default)]
    pub drive_redirect: RdpDriveRedirectConfig,
    #[serde(default)]
    pub gateway: RdpGatewayConfig,
    pub keyboard_mode: RdpKeyboardMode,
    pub passthrough_super_key: bool,
    pub view_only: bool,
    pub server_cursor: bool,
    pub show_telemetry_hud: bool,
    // --- Metadata ---
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_tag: Option<String>,
}

impl Default for RdpProfile {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            host: String::new(),
            port: DEFAULT_RDP_PORT,
            username: None,
            domain: None,
            via_ssh_host_id: None,
            security_protocol: RdpSecurityProtocol::Auto,
            tls_cert_policy: RdpTlsCertPolicy::Tofu,
            client_name: None,
            connect_timeout_secs: DEFAULT_CONNECT_TIMEOUT_SECS,
            reconnect_policy: RdpReconnectPolicy::Auto,
            suppress_output_when_hidden: true,
            resolution_mode: RdpResolutionMode::DynamicResize,
            monitor_layout: RdpMonitorLayoutMode::Single,
            dpi_scale_percent: DEFAULT_DPI_SCALE_PERCENT,
            scaling_mode: DesktopScalingMode::Fit,
            color_depth: RdpColorDepth::Bits32,
            network_preset: RdpNetworkPreset::Auto,
            graphics_pipeline: RdpGraphicsPipeline::AutoEgfx,
            bulk_compression: RdpBulkCompression::Auto,
            target_fps: DEFAULT_TARGET_FPS,
            bitmap_caching: true,
            lossy_compression: true,
            experience: RdpExperienceFlags::default(),
            clipboard_mode: DesktopClipboardMode::Bidirectional,
            disable_clipboard_channel: false,
            audio_mode: RdpAudioMode::Disabled,
            audio_muted: false,
            drive_redirect: RdpDriveRedirectConfig::default(),
            gateway: RdpGatewayConfig::default(),
            keyboard_mode: RdpKeyboardMode::Auto,
            passthrough_super_key: true,
            view_only: false,
            server_cursor: true,
            show_telemetry_hud: false,
            favorite: false,
            color_tag: None,
            env_tag: None,
        }
    }
}

impl RdpProfile {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into().trim().to_string(),
            port,
            ..Self::default()
        }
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

    pub fn display_name(&self) -> String {
        let trimmed = self.name.trim();
        if trimmed.is_empty() {
            self.endpoint_string()
        } else {
            trimmed.to_string()
        }
    }

    pub fn display_subtitle(&self) -> String {
        let ep = self.endpoint_string();
        match (
            self.domain
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            self.username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        ) {
            (Some(dom), Some(user)) => format!("rdp://{dom}\\{user}@{ep}"),
            (None, Some(user)) => format!("rdp://{user}@{ep}"),
            _ => format!("rdp://{ep}"),
        }
    }

    /// Clamps numeric settings into safe protocol bounds.
    pub fn normalize(&mut self) {
        self.host = self.host.trim().to_string();
        self.via_ssh_host_id = self
            .via_ssh_host_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        self.connect_timeout_secs = self.connect_timeout_secs.clamp(1, 120);
        self.dpi_scale_percent = self.dpi_scale_percent.clamp(100, 500);
        if self.target_fps != 0 {
            self.target_fps = self.target_fps.clamp(5, 120);
        }
        if let RdpResolutionMode::Custom { width, height } = self.resolution_mode {
            let (w, h) = clamp_rdp_dimensions(width, height);
            self.resolution_mode = RdpResolutionMode::Custom {
                width: w,
                height: h,
            };
        }
        if let Some(ref mut name) = self.client_name {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                self.client_name = None;
            } else {
                // MS-RDPBCGR TS_UD_CS_CORE clientName max 15 UTF-16 chars.
                *name = trimmed.chars().take(15).collect();
            }
        }
        self.drive_redirect.normalize();
        self.gateway.normalize();
    }

    /// Validates required host, port, custom dimension bounds, drive redirect, gateway, and monitor layout.
    pub fn validate(&self) -> Result<(), RdpConfigError> {
        let host = self.host.trim();
        if host.is_empty() {
            return Err(RdpConfigError::EmptyHost);
        }
        if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(RdpConfigError::InvalidHost(host.to_string()));
        }
        if self.port == 0 {
            return Err(RdpConfigError::InvalidPort);
        }
        if let RdpResolutionMode::Custom { width, height } = self.resolution_mode
            && (!(MIN_RDP_DIMENSION..=MAX_RDP_WIDTH).contains(&width)
                || !(MIN_RDP_DIMENSION..=MAX_RDP_HEIGHT).contains(&height))
        {
            return Err(RdpConfigError::InvalidDimensions { width, height });
        }
        if let Err(err) = self.drive_redirect.validate() {
            return Err(RdpConfigError::InvalidDriveRedirect(err.to_string()));
        }
        if let Err(err) = self.gateway.validate() {
            return Err(RdpConfigError::InvalidGateway(err.to_string()));
        }
        if let RdpMonitorLayoutMode::Custom { ref monitors } = self.monitor_layout
            && let Err(err) = crate::multi_monitor::validate_monitor_specs(monitors)
        {
            return Err(RdpConfigError::InvalidMonitorLayout(err.to_string()));
        }
        Ok(())
    }

    /// Applies network preset defaults to experience flags and lossy compression.
    pub fn apply_network_preset(&mut self, preset: RdpNetworkPreset) {
        self.network_preset = preset;
        if preset != RdpNetworkPreset::Custom {
            self.experience = RdpExperienceFlags::for_network_preset(preset);
            self.lossy_compression = !matches!(preset, RdpNetworkPreset::Lan);
        }
    }

    /// Constructs the initial [`DesktopLiveSettings`] snapshot for a session opened with this profile.
    pub fn to_live_settings(&self) -> DesktopLiveSettings {
        let mut extra = serde_json::Map::new();
        extra.insert(
            EXTRA_KEYBOARD_MODE.to_string(),
            serde_json::Value::String(self.keyboard_mode.as_str().to_string()),
        );
        extra.insert(
            EXTRA_DPI_SCALE_PERCENT.to_string(),
            serde_json::Value::Number(serde_json::Number::from(self.dpi_scale_percent)),
        );
        extra.insert(
            EXTRA_PASSTHROUGH_SUPER.to_string(),
            serde_json::Value::Bool(self.passthrough_super_key),
        );
        extra.insert(
            EXTRA_SERVER_CURSOR.to_string(),
            serde_json::Value::Bool(self.server_cursor),
        );
        extra.insert(
            EXTRA_SUPPRESS_WHEN_HIDDEN.to_string(),
            serde_json::Value::Bool(self.suppress_output_when_hidden),
        );
        extra.insert(
            EXTRA_RECONNECT_POLICY.to_string(),
            serde_json::Value::String(self.reconnect_policy.as_str().to_string()),
        );
        extra.insert(
            EXTRA_AUDIO_MUTED.to_string(),
            serde_json::Value::Bool(self.audio_muted),
        );

        let quality_preset = match self.network_preset {
            RdpNetworkPreset::Lan => DesktopQualityPreset::Lossless,
            RdpNetworkPreset::Broadband => DesktopQualityPreset::Balanced,
            RdpNetworkPreset::LowBandwidth => DesktopQualityPreset::LowBandwidth,
            RdpNetworkPreset::Auto | RdpNetworkPreset::Custom => DesktopQualityPreset::Auto,
        };

        DesktopLiveSettings {
            scaling_mode: self.scaling_mode,
            view_only: self.view_only,
            capture_all_keys: self.passthrough_super_key,
            dynamic_resize: self.resolution_mode.is_dynamic(),
            clipboard_mode: if self.disable_clipboard_channel {
                DesktopClipboardMode::Disabled
            } else {
                self.clipboard_mode
            },
            cursor_mode: if self.server_cursor {
                DesktopCursorMode::Local
            } else {
                DesktopCursorMode::Remote
            },
            target_fps: self.target_fps,
            quality_preset,
            compression_level: 6,
            jpeg_quality: 7,
            scroll_speed_percent: 100,
            show_telemetry_hud: self.show_telemetry_hud,
            protocol_extra: extra,
        }
    }

    /// Encodes this non-secret profile into a [`SessionTarget`] (`transport_id = "rdp"`).
    pub fn to_session_target(&self) -> SessionTarget {
        let mut target = SessionTarget::custom(SCHEME_RDP, self.display_name(), self)
            .unwrap_or_else(|_| SessionTarget {
                transport_id: SCHEME_RDP.to_string(),
                label: self.display_name(),
                subtitle: None,
                icon_path: None,
                color_tag: None,
                env_tag: None,
                payload: serde_json::Value::Null,
            });
        target.subtitle = Some(self.display_subtitle());
        target.icon_path = Some("icons/monitor.svg".to_string());
        target.color_tag.clone_from(&self.color_tag);
        target.env_tag.clone_from(&self.env_tag);
        target
    }

    /// Decodes an [`RdpProfile`] from a [`SessionTarget`] (`transport_id == "rdp"`).
    pub fn from_session_target(target: &SessionTarget) -> Result<Self, TransportError> {
        if target.transport_id != SCHEME_RDP {
            return Err(TransportError::Other(format!(
                "expected transport_id '{SCHEME_RDP}', got '{}'",
                target.transport_id
            )));
        }

        if let Some(uri) = target.payload.as_str() {
            return parse_rdp_uri(uri)
                .map_err(|err| TransportError::Other(format!("invalid RDP URI: {err}")));
        }

        if let Some(uri) = target
            .payload
            .as_object()
            .and_then(|obj| obj.get("uri"))
            .and_then(serde_json::Value::as_str)
        {
            return parse_rdp_uri(uri)
                .map_err(|err| TransportError::Other(format!("invalid RDP URI: {err}")));
        }

        let mut profile: Self = target
            .decode_payload()
            .map_err(|err| TransportError::Other(format!("invalid RDP target payload: {err}")))?;
        profile.normalize();
        profile
            .validate()
            .map_err(|err| TransportError::Other(err.to_string()))?;
        Ok(profile)
    }
}

/// Extracted RDP-specific `[LIVE]` overrides parsed out of [`DesktopLiveSettings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RdpLiveRuntimeSettings {
    pub view_only: bool,
    pub dynamic_resize: bool,
    pub clipboard_mode: DesktopClipboardMode,
    pub target_fps: u16,
    pub keyboard_mode: RdpKeyboardMode,
    pub dpi_scale_percent: u16,
    pub passthrough_super_key: bool,
    pub server_cursor: bool,
    pub suppress_output_when_hidden: bool,
    pub reconnect_policy: RdpReconnectPolicy,
    pub scroll_speed_percent: u16,
    pub audio_muted: bool,
}

impl RdpLiveRuntimeSettings {
    pub fn from_live_settings(live: &DesktopLiveSettings, fallback: &RdpProfile) -> Self {
        let keyboard_mode = live
            .protocol_extra
            .get(EXTRA_KEYBOARD_MODE)
            .and_then(serde_json::Value::as_str)
            .and_then(RdpKeyboardMode::parse)
            .unwrap_or(fallback.keyboard_mode);

        let dpi_scale_percent = live
            .protocol_extra
            .get(EXTRA_DPI_SCALE_PERCENT)
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| u16::try_from(n).ok())
            .map_or(fallback.dpi_scale_percent, |v| v.clamp(100, 500));

        let passthrough_super_key = live
            .protocol_extra
            .get(EXTRA_PASSTHROUGH_SUPER)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(live.capture_all_keys);

        let server_cursor = live
            .protocol_extra
            .get(EXTRA_SERVER_CURSOR)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(live.cursor_mode != DesktopCursorMode::Remote);

        let suppress_output_when_hidden = live
            .protocol_extra
            .get(EXTRA_SUPPRESS_WHEN_HIDDEN)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(fallback.suppress_output_when_hidden);

        let reconnect_policy = live
            .protocol_extra
            .get(EXTRA_RECONNECT_POLICY)
            .and_then(serde_json::Value::as_str)
            .and_then(RdpReconnectPolicy::parse)
            .unwrap_or(fallback.reconnect_policy);

        let audio_muted = live
            .protocol_extra
            .get(EXTRA_AUDIO_MUTED)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(fallback.audio_muted);

        let target_fps = if live.target_fps == 0 {
            0
        } else {
            live.target_fps.clamp(5, 120)
        };

        Self {
            view_only: live.view_only,
            dynamic_resize: live.dynamic_resize,
            clipboard_mode: live.clipboard_mode,
            target_fps,
            keyboard_mode,
            dpi_scale_percent,
            passthrough_super_key,
            server_cursor,
            suppress_output_when_hidden,
            reconnect_policy,
            scroll_speed_percent: live.scroll_speed_percent.clamp(25, 400),
            audio_muted,
        }
    }
}

/// Pinned TOFU TLS server certificate fingerprint stored under `[plugins.settings."pawsh.rdp"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RdpKnownHost {
    pub endpoint: String,
    /// Lowercase 64-character SHA-256 hex digest of the leaf X.509 DER certificate.
    pub sha256_fingerprint: String,
    #[serde(default)]
    pub first_seen_epoch_secs: u64,
}

/// Persisted global plugin configuration stored under `[plugins.settings."pawsh.rdp"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RdpPluginConfig {
    pub default_security_protocol: RdpSecurityProtocol,
    pub default_tls_cert_policy: RdpTlsCertPolicy,
    pub default_connect_timeout_secs: u64,
    pub default_reconnect_policy: RdpReconnectPolicy,
    pub default_resolution_mode: RdpResolutionMode,
    pub default_dpi_scale_percent: u16,
    pub default_scaling_mode: DesktopScalingMode,
    pub default_color_depth: RdpColorDepth,
    pub default_network_preset: RdpNetworkPreset,
    pub default_graphics_pipeline: RdpGraphicsPipeline,
    pub default_bulk_compression: RdpBulkCompression,
    pub default_target_fps: u16,
    pub default_bitmap_caching: bool,
    pub default_experience: RdpExperienceFlags,
    pub default_clipboard_mode: DesktopClipboardMode,
    pub default_audio_mode: RdpAudioMode,
    pub default_keyboard_mode: RdpKeyboardMode,
    pub default_passthrough_super_key: bool,
    pub default_suppress_output_when_hidden: bool,
    pub known_hosts: Vec<RdpKnownHost>,
    pub profiles: Vec<RdpProfile>,
}

impl Default for RdpPluginConfig {
    fn default() -> Self {
        Self {
            default_security_protocol: RdpSecurityProtocol::Auto,
            default_tls_cert_policy: RdpTlsCertPolicy::Tofu,
            default_connect_timeout_secs: DEFAULT_CONNECT_TIMEOUT_SECS,
            default_reconnect_policy: RdpReconnectPolicy::Auto,
            default_resolution_mode: RdpResolutionMode::DynamicResize,
            default_dpi_scale_percent: DEFAULT_DPI_SCALE_PERCENT,
            default_scaling_mode: DesktopScalingMode::Fit,
            default_color_depth: RdpColorDepth::Bits32,
            default_network_preset: RdpNetworkPreset::Auto,
            default_graphics_pipeline: RdpGraphicsPipeline::AutoEgfx,
            default_bulk_compression: RdpBulkCompression::Auto,
            default_target_fps: DEFAULT_TARGET_FPS,
            default_bitmap_caching: true,
            default_experience: RdpExperienceFlags::default(),
            default_clipboard_mode: DesktopClipboardMode::Bidirectional,
            default_audio_mode: RdpAudioMode::Disabled,
            default_keyboard_mode: RdpKeyboardMode::Auto,
            default_passthrough_super_key: true,
            default_suppress_output_when_hidden: true,
            known_hosts: Vec::new(),
            profiles: Vec::new(),
        }
    }
}

impl RdpPluginConfig {
    /// Parses `[plugins.settings."pawsh.rdp"]` with automatic defaults & clamping migration.
    pub fn from_toml_value(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .cloned()
            .and_then(|v| v.try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.normalize();
        cfg
    }

    pub fn to_toml_value(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }

    pub fn normalize(&mut self) {
        self.default_connect_timeout_secs = self.default_connect_timeout_secs.clamp(1, 120);
        self.default_dpi_scale_percent = self.default_dpi_scale_percent.clamp(100, 500);
        if self.default_target_fps != 0 {
            self.default_target_fps = self.default_target_fps.clamp(5, 120);
        }
        if let RdpResolutionMode::Custom { width, height } = self.default_resolution_mode {
            let (w, h) = clamp_rdp_dimensions(width, height);
            self.default_resolution_mode = RdpResolutionMode::Custom {
                width: w,
                height: h,
            };
        }
        for profile in &mut self.profiles {
            profile.normalize();
        }
    }

    /// Creates a new [`RdpProfile`] pre-populated with global defaults.
    pub fn new_profile_from_defaults(&self, host: impl Into<String>, port: u16) -> RdpProfile {
        RdpProfile {
            host: host.into().trim().to_string(),
            port,
            security_protocol: self.default_security_protocol,
            tls_cert_policy: self.default_tls_cert_policy,
            connect_timeout_secs: self.default_connect_timeout_secs,
            reconnect_policy: self.default_reconnect_policy,
            suppress_output_when_hidden: self.default_suppress_output_when_hidden,
            resolution_mode: self.default_resolution_mode,
            dpi_scale_percent: self.default_dpi_scale_percent,
            scaling_mode: self.default_scaling_mode,
            color_depth: self.default_color_depth,
            network_preset: self.default_network_preset,
            graphics_pipeline: self.default_graphics_pipeline,
            bulk_compression: self.default_bulk_compression,
            target_fps: self.default_target_fps,
            bitmap_caching: self.default_bitmap_caching,
            lossy_compression: !matches!(self.default_network_preset, RdpNetworkPreset::Lan),
            experience: self.default_experience,
            clipboard_mode: self.default_clipboard_mode,
            audio_mode: self.default_audio_mode,
            keyboard_mode: self.default_keyboard_mode,
            passthrough_super_key: self.default_passthrough_super_key,
            ..RdpProfile::default()
        }
    }

    pub fn lookup_known_host(&self, endpoint: &str) -> Option<&str> {
        self.known_hosts
            .iter()
            .find(|kh| kh.endpoint.eq_ignore_ascii_case(endpoint))
            .map(|kh| kh.sha256_fingerprint.as_str())
    }

    pub fn upsert_known_host(&mut self, endpoint: String, sha256_fingerprint: String) {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if let Some(existing) = self
            .known_hosts
            .iter_mut()
            .find(|kh| kh.endpoint.eq_ignore_ascii_case(&endpoint))
        {
            existing.sha256_fingerprint = sha256_fingerprint;
            existing.first_seen_epoch_secs = now_secs;
        } else {
            self.known_hosts.push(RdpKnownHost {
                endpoint,
                sha256_fingerprint,
                first_seen_epoch_secs: now_secs,
            });
        }
    }

    pub fn revoke_known_host(&mut self, endpoint: &str) -> bool {
        let before = self.known_hosts.len();
        self.known_hosts
            .retain(|kh| !kh.endpoint.eq_ignore_ascii_case(endpoint));
        self.known_hosts.len() != before
    }
}

/// Errors produced when parsing or validating RDP URIs and profiles.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RdpConfigError {
    #[error("hostname or IP address is required")]
    EmptyHost,
    #[error("invalid hostname '{0}'")]
    InvalidHost(String),
    #[error("port must be between 1 and 65535")]
    InvalidPort,
    #[error("invalid resolution {width}x{height} (allowed 200..=8192 by 200..=4320)")]
    InvalidDimensions { width: u16, height: u16 },
    #[error("invalid query parameter '{key}={value}'")]
    InvalidQueryParam { key: String, value: String },
    #[error("unrecognized RDP target '{0}'")]
    InvalidUri(String),
    #[error("invalid drive redirection setting: {0}")]
    InvalidDriveRedirect(String),
    #[error("invalid RD Gateway setting: {0}")]
    InvalidGateway(String),
    #[error("invalid multi-monitor layout: {0}")]
    InvalidMonitorLayout(String),
}

/// Parses `rdp://[domain\]user@host[:3389][?...]`, `rdp host[:port]`, `rdp user@host[:port]`,
/// or `mstsc host[:port]` into a validated [`RdpProfile`].
pub fn parse_rdp_uri(raw: &str) -> Result<RdpProfile, RdpConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(RdpConfigError::EmptyHost);
    }

    if let Some(prefix) = trimmed.get(..6)
        && prefix.eq_ignore_ascii_case("rdp://")
    {
        let rest = &trimmed[6..];
        let (authority, query) = match rest.split_once('?') {
            Some((a, q)) => (a.trim_end_matches('/'), Some(q)),
            None => (rest.trim_end_matches('/'), None),
        };
        let mut profile = parse_authority(authority)?;
        if let Some(q) = query {
            apply_query_params(&mut profile, q)?;
        }
        profile.normalize();
        profile.validate()?;
        return Ok(profile);
    }

    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.len() >= 2 {
        let cmd = tokens[0].to_ascii_lowercase();
        if cmd == "rdp" || cmd == "mstsc" {
            let mut profile = parse_authority(tokens[1])?;
            if tokens.len() >= 3 {
                let port = tokens[2]
                    .parse::<u16>()
                    .ok()
                    .filter(|&p| p > 0)
                    .ok_or(RdpConfigError::InvalidPort)?;
                profile.port = port;
            }
            profile.normalize();
            profile.validate()?;
            return Ok(profile);
        }
    }

    Err(RdpConfigError::InvalidUri(trimmed.to_string()))
}

fn parse_authority(authority: &str) -> Result<RdpProfile, RdpConfigError> {
    let trimmed = authority.trim();
    if trimmed.is_empty() {
        return Err(RdpConfigError::EmptyHost);
    }

    let (userinfo, hostport) = match trimmed.rsplit_once('@') {
        Some((u, hp)) => (Some(u), hp),
        None => (None, trimmed),
    };

    let (host, port_opt) = split_host_port(hostport)?;
    let mut profile = RdpProfile::new(host, port_opt.unwrap_or(DEFAULT_RDP_PORT));

    if let Some(user_part) = userinfo
        && !user_part.is_empty()
    {
        // Note: deliberately ignore any `:password` segment in URI userinfo so passwords never enter SessionTarget!
        let clean_user = user_part
            .split_once(':')
            .map_or(user_part, |(u, _)| u)
            .trim();
        if let Some((dom, usr)) = clean_user.split_once('\\') {
            if !dom.is_empty() {
                profile.domain = Some(dom.to_string());
            }
            if !usr.is_empty() {
                profile.username = Some(usr.to_string());
            }
        } else if !clean_user.is_empty() {
            profile.username = Some(clean_user.to_string());
        }
    }

    Ok(profile)
}

fn split_host_port(authority: &str) -> Result<(String, Option<u16>), RdpConfigError> {
    let trimmed = authority.trim();
    if trimmed.is_empty() {
        return Err(RdpConfigError::EmptyHost);
    }

    if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((ipv6, after)) = rest.split_once(']') else {
            return Err(RdpConfigError::InvalidHost(trimmed.to_string()));
        };
        if ipv6.is_empty() {
            return Err(RdpConfigError::EmptyHost);
        }
        if after.is_empty() {
            return Ok((ipv6.to_string(), None));
        }
        let port_str = after
            .strip_prefix(':')
            .ok_or_else(|| RdpConfigError::InvalidHost(trimmed.to_string()))?;
        let port = port_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or(RdpConfigError::InvalidPort)?;
        return Ok((ipv6.to_string(), Some(port)));
    }

    if let Some((h, p_str)) = trimmed.rsplit_once(':')
        && !h.contains(':')
    {
        if h.is_empty() {
            return Err(RdpConfigError::EmptyHost);
        }
        let port = p_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or(RdpConfigError::InvalidPort)?;
        return Ok((h.to_string(), Some(port)));
    }

    Ok((trimmed.to_string(), None))
}

fn apply_query_params(profile: &mut RdpProfile, query: &str) -> Result<(), RdpConfigError> {
    let mut custom_w: Option<u16> = None;
    let mut custom_h: Option<u16> = None;

    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, "1"));
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "user" | "username" if !val.is_empty() => profile.username = Some(val.to_string()),
            "domain" if !val.is_empty() => profile.domain = Some(val.to_string()),
            "name" if !val.is_empty() => profile.name = val.to_string(),
            "via_ssh" | "via_ssh_host" | "via_ssh_host_id" if !val.is_empty() => {
                profile.via_ssh_host_id = Some(val.to_string());
            }
            "security" | "sec" => {
                profile.security_protocol = RdpSecurityProtocol::parse(val).ok_or_else(|| {
                    RdpConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    }
                })?;
            }
            "cert" | "tls_cert" => {
                profile.tls_cert_policy = RdpTlsCertPolicy::parse(val).ok_or_else(|| {
                    RdpConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    }
                })?;
            }
            "preset" | "network" => {
                let preset = RdpNetworkPreset::parse(val).ok_or_else(|| {
                    RdpConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    }
                })?;
                profile.apply_network_preset(preset);
            }
            "gfx" | "graphics" | "codec" => {
                profile.graphics_pipeline = RdpGraphicsPipeline::parse(val).ok_or_else(|| {
                    RdpConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    }
                })?;
            }
            "bpp" | "depth" | "color_depth" => {
                profile.color_depth =
                    RdpColorDepth::parse(val).ok_or_else(|| RdpConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    })?;
            }
            "fps" | "target_fps" => {
                let fps = val
                    .parse::<u16>()
                    .map_err(|_| RdpConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    })?;
                profile.target_fps = if fps == 0 { 0 } else { fps.clamp(5, 120) };
            }
            "dpi" | "scale" => {
                let dpi = val
                    .parse::<u16>()
                    .map_err(|_| RdpConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    })?;
                profile.dpi_scale_percent = dpi.clamp(100, 500);
            }
            "w" | "width" => {
                let w = val
                    .parse::<u16>()
                    .map_err(|_| RdpConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    })?;
                custom_w = Some(w);
            }
            "h" | "height" => {
                let h = val
                    .parse::<u16>()
                    .map_err(|_| RdpConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    })?;
                custom_h = Some(h);
            }
            "view_only" | "readonly" => {
                profile.view_only = parse_bool_flag(val);
            }
            "kb" | "keyboard" => {
                profile.keyboard_mode = RdpKeyboardMode::parse(val).ok_or_else(|| {
                    RdpConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    }
                })?;
            }
            _ => {}
        }
    }

    if let (Some(w), Some(h)) = (custom_w, custom_h) {
        if !(MIN_RDP_DIMENSION..=MAX_RDP_WIDTH).contains(&w)
            || !(MIN_RDP_DIMENSION..=MAX_RDP_HEIGHT).contains(&h)
        {
            return Err(RdpConfigError::InvalidDimensions {
                width: w,
                height: h,
            });
        }
        let (cw, ch) = clamp_rdp_dimensions(w, h);
        profile.resolution_mode = RdpResolutionMode::Custom {
            width: cw,
            height: ch,
        };
    }

    Ok(())
}

fn parse_bool_flag(val: &str) -> bool {
    matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rdp_uris_ipv6_domain_and_cli_shorthands() {
        let p1 = parse_rdp_uri("rdp://CORP\\alice@10.0.1.50:3390?security=nla&cert=strict&fps=30&dpi=150&w=1920&h=1080&view_only=1").unwrap();
        assert_eq!(p1.domain.as_deref(), Some("CORP"));
        assert_eq!(p1.username.as_deref(), Some("alice"));
        assert_eq!(p1.host, "10.0.1.50");
        assert_eq!(p1.port, 3390);
        assert_eq!(p1.security_protocol, RdpSecurityProtocol::Nla);
        assert_eq!(p1.tls_cert_policy, RdpTlsCertPolicy::Strict);
        assert_eq!(p1.target_fps, 30);
        assert_eq!(p1.dpi_scale_percent, 150);
        assert_eq!(
            p1.resolution_mode,
            RdpResolutionMode::Custom {
                width: 1920,
                height: 1080
            }
        );
        assert!(p1.view_only);

        let p2 = parse_rdp_uri("rdp://[::1]:3389").unwrap();
        assert_eq!(p2.host, "::1");
        assert_eq!(p2.port, 3389);
        assert_eq!(p2.endpoint_string(), "[::1]:3389");

        let p3 = parse_rdp_uri("mstsc win-box.lan 3391").unwrap();
        assert_eq!(p3.host, "win-box.lan");
        assert_eq!(p3.port, 3391);

        // Passwords embedded in URI userinfo are deliberately stripped and never persisted.
        let p4 = parse_rdp_uri("rdp://admin:SuperSecret123@10.0.0.9").unwrap();
        assert_eq!(p4.username.as_deref(), Some("admin"));
        let target = p4.to_session_target();
        let dumped = serde_json::to_string(&target).unwrap();
        assert!(!dumped.contains("SuperSecret123"));
    }

    #[test]
    fn rejects_invalid_hosts_ports_and_dimensions() {
        assert!(matches!(parse_rdp_uri(""), Err(RdpConfigError::EmptyHost)));
        assert!(matches!(
            parse_rdp_uri("rdp://host:0"),
            Err(RdpConfigError::InvalidPort)
        ));
        assert!(matches!(
            parse_rdp_uri("rdp://host?w=100&h=100"),
            Err(RdpConfigError::InvalidDimensions { .. })
        ));
        assert!(matches!(
            parse_rdp_uri("vnc://10.0.0.1"),
            Err(RdpConfigError::InvalidUri(_))
        ));
    }

    #[test]
    fn toml_and_session_target_roundtrip_and_clamping_migration() {
        let mut prof = RdpProfile::new("win.example.com", 3389);
        prof.name = "Workstation".to_string();
        prof.username = Some("dev".to_string());
        prof.domain = Some("DEV".to_string());
        prof.apply_network_preset(RdpNetworkPreset::Lan);
        prof.target_fps = 120;

        let target = prof.to_session_target();
        assert_eq!(target.transport_id, "rdp");
        let decoded = RdpProfile::from_session_target(&target).unwrap();
        assert_eq!(decoded, prof);

        let mut cfg = RdpPluginConfig::default();
        cfg.profiles.push(prof);
        cfg.upsert_known_host("win.example.com:3389".to_string(), "aa".repeat(32));
        let val = cfg.to_toml_value();
        let restored = RdpPluginConfig::from_toml_value(Some(&val));
        assert_eq!(restored, cfg);

        // Legacy/out-of-range TOML values are clamped safely.
        let raw_toml: toml::Value = toml::from_str(
            r"
            default_connect_timeout_secs = 9999
            default_dpi_scale_percent = 900
            default_target_fps = 999
            ",
        )
        .unwrap();
        let migrated = RdpPluginConfig::from_toml_value(Some(&raw_toml));
        assert_eq!(migrated.default_connect_timeout_secs, 120);
        assert_eq!(migrated.default_dpi_scale_percent, 500);
        assert_eq!(migrated.default_target_fps, 120);
    }

    #[test]
    fn clamps_odd_width_to_even_per_ms_rdpedisp() {
        assert_eq!(clamp_rdp_dimensions(1365, 768), (1364, 768));
        assert_eq!(clamp_rdp_dimensions(100, 100), (200, 200));
        assert_eq!(clamp_rdp_dimensions(9999, 9999), (8192, 4320));
    }

    #[test]
    fn legacy_pre_p46_toml_profiles_deserialize_with_safe_defaults() {
        let legacy_toml: toml::Value = toml::from_str(
            r#"
            default_audio_mode = "play_on_server"

            [[profiles]]
            id = "legacy-1"
            name = "Legacy Win Box"
            host = "10.0.0.42"
            port = 3389
            audio_mode = "disabled"
            "#,
        )
        .expect("parse legacy toml");

        let cfg = RdpPluginConfig::from_toml_value(Some(&legacy_toml));
        assert_eq!(cfg.default_audio_mode, RdpAudioMode::PlayOnServer);
        assert_eq!(cfg.profiles.len(), 1);
        let p = &cfg.profiles[0];
        assert_eq!(p.audio_mode, RdpAudioMode::Disabled);
        assert!(!p.audio_muted);
        assert!(!p.drive_redirect.enabled);
        assert!(p.drive_redirect.read_only);
        assert!(!p.gateway.enabled);
        assert_eq!(p.gateway.port, crate::gateway::DEFAULT_RDG_PORT);
        assert!(p.gateway.use_same_credentials);
        assert!(p.gateway.bypass_for_local);
        assert_eq!(p.monitor_layout, RdpMonitorLayoutMode::Single);
    }
}
