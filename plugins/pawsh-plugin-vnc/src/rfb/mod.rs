//! Pure-Rust high-performance async RFB 3.8 (VNC) client protocol engine.
//!
//! Supports:
//! - Protocol versions: RFB 3.8 (primary), 3.7, 3.3 fallback
//! - Security: None (1), VNC Auth DES (2), VeNCrypt v0.2 (19: X509Vnc, X509None, X509Plain,
//!   TLSVnc, TLSNone, Plain), Apple ARD Diffie-Hellman (30), UltraVNC MS-Logon II (113),
//!   plus direct TLS wrapper (`vncs://`)
//! - Encodings: Tight (7: Fill, JPEG via `zune-jpeg` SIMD, Copy/Palette/Gradient + 4 zlib streams),
//!   ZRLE (16), TRLE (15), Zlib (6), Hextile (5), CopyRect (1), RRE (2), Raw (0)
//! - Pseudo-encodings: Tight Compression (0..=9), Tight JPEG Quality (0..=9), DesktopSize (-223),
//!   ExtendedDesktopSize (-308) + SetDesktopSize (251), RichCursor (-239), XCursor (-240),
//!   AlphaCursor (-314), ContinuousUpdates (-313 / 150), Fence (-312 / 248),
//!   QEMU Extended Key Event (-258 / 255), LastRect (-224), DesktopName (-307),
//!   ExtendedClipboard (-1063131698)
//! - Hot-path guarantees: zero-allocation steady-state decode directly into GPUI-native
//!   straight-alpha BGRA8, Fence-synchronized live `SetPixelFormat`, strict DoS payload bounds.

pub mod ard_auth;
pub mod auth;
pub mod cursor;
pub mod damage;
pub mod encodings;
pub mod mslogon2;
pub mod pixel;
pub mod session;
pub mod telemetry;
pub mod tight;
pub mod tls;
pub mod wire;
pub mod zrle;

use thiserror::Error;

/// Maximum permitted RFB desktop width in pixels (aligned with `pawsh_core::MAX_DESKTOP_WIDTH`).
pub const RFB_MAX_WIDTH: u32 = pawsh_core::MAX_DESKTOP_WIDTH;

/// Maximum permitted RFB desktop height in pixels (aligned with `pawsh_core::MAX_DESKTOP_HEIGHT`).
pub const RFB_MAX_HEIGHT: u32 = pawsh_core::MAX_DESKTOP_HEIGHT;

/// Hard cap on any single decompressed rectangle payload (`64 MiB` zip-bomb guard).
pub const MAX_RECT_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

/// Hard cap on any single wire compressed/raw rectangle chunk (`64 MiB`).
pub const MAX_WIRE_PAYLOAD_BYTES: usize = 64 * 1024 * 1024;

/// Hard cap on `ServerCutText` / `ClientCutText` clipboard payload (`4 MiB`).
pub const MAX_CLIPBOARD_BYTES: usize = 4 * 1024 * 1024;

/// Hard cap on `DesktopName` or server error reason strings (`4 KiB`).
pub const MAX_REASON_STRING_BYTES: usize = 4 * 1024;

/// Hard cap on `RichCursor` / `AlphaCursor` dimensions (`256×256` per `pawsh_core::MAX_DESKTOP_CURSOR_DIM`).
pub const MAX_CURSOR_DIM: u16 = 256;

/// Negotiated RFB protocol version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RfbVersion {
    V3_3,
    V3_7,
    V3_8,
}

impl RfbVersion {
    /// Parses a 12-byte RFB server version banner (`RFB xxx.yyy\n`).
    pub fn parse_server_banner(banner: &[u8; 12]) -> Result<Self, RfbError> {
        if &banner[0..4] != b"RFB " || banner[7] != b'.' || banner[11] != b'\n' {
            return Err(RfbError::Protocol(format!(
                "invalid RFB server banner: {:?}",
                String::from_utf8_lossy(banner)
            )));
        }
        let major_str = std::str::from_utf8(&banner[4..7])
            .map_err(|_| RfbError::Protocol("non-ASCII RFB major version".to_string()))?;
        let minor_str = std::str::from_utf8(&banner[8..11])
            .map_err(|_| RfbError::Protocol("non-ASCII RFB minor version".to_string()))?;
        let major: u32 = major_str
            .parse()
            .map_err(|_| RfbError::Protocol(format!("invalid RFB major version '{major_str}'")))?;
        let minor: u32 = minor_str
            .parse()
            .map_err(|_| RfbError::Protocol(format!("invalid RFB minor version '{minor_str}'")))?;

        if major < 3 {
            return Err(RfbError::UnsupportedVersion(format!("{major}.{minor}")));
        }
        if major > 3 || minor >= 8 {
            Ok(Self::V3_8)
        } else if minor == 7 {
            Ok(Self::V3_7)
        } else {
            Ok(Self::V3_3)
        }
    }

    /// Returns the exact 12-byte client response banner.
    #[inline]
    pub const fn wire_bytes(self) -> &'static [u8; 12] {
        match self {
            Self::V3_3 => b"RFB 003.003\n",
            Self::V3_7 => b"RFB 003.007\n",
            Self::V3_8 => b"RFB 003.008\n",
        }
    }

    /// Human-readable label for telemetry.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::V3_3 => "RFB 3.3",
            Self::V3_7 => "RFB 3.7",
            Self::V3_8 => "RFB 3.8",
        }
    }
}

/// RFB wire encoding and pseudo-encoding identifiers (RFC 6143 + TigerVNC/TightVNC/QEMU extensions).
pub mod encoding_id {
    pub const RAW: i32 = 0;
    pub const COPY_RECT: i32 = 1;
    pub const RRE: i32 = 2;
    pub const HEXTILE: i32 = 5;
    pub const ZLIB: i32 = 6;
    pub const TIGHT: i32 = 7;
    pub const TRLE: i32 = 15;
    pub const ZRLE: i32 = 16;

    // Pseudo-encodings
    pub const TIGHT_JPEG_QUALITY_BASE: i32 = -32; // -32..=-23 (0..=9)
    pub const TIGHT_COMPRESS_LEVEL_BASE: i32 = -256; // -256..=-247 (0..=9)
    pub const DESKTOP_SIZE: i32 = -223;
    pub const LAST_RECT: i32 = -224;
    pub const CURSOR: i32 = -239;
    pub const X_CURSOR: i32 = -240;
    pub const QEMU_EXTENDED_KEY_EVENT: i32 = -258;
    pub const DESKTOP_NAME: i32 = -307;
    pub const EXTENDED_DESKTOP_SIZE: i32 = -308;
    pub const FENCE: i32 = -312;
    pub const CONTINUOUS_UPDATES: i32 = -313;
    pub const ALPHA_CURSOR: i32 = -314;
    pub const EXTENDED_CLIPBOARD: i32 = -1_063_131_698; // 0xC0A1E5CE as i32
}

/// Server-to-client RFB message type bytes.
pub mod server_msg {
    pub const FRAMEBUFFER_UPDATE: u8 = 0;
    pub const SET_COLOUR_MAP_ENTRIES: u8 = 1;
    pub const BELL: u8 = 2;
    pub const SERVER_CUT_TEXT: u8 = 3;
    pub const END_OF_CONTINUOUS_UPDATES: u8 = 150;
    pub const FENCE: u8 = 248;
}

/// Client-to-server RFB message type bytes.
pub mod client_msg {
    pub const SET_PIXEL_FORMAT: u8 = 0;
    pub const SET_ENCODINGS: u8 = 2;
    pub const FRAMEBUFFER_UPDATE_REQUEST: u8 = 3;
    pub const KEY_EVENT: u8 = 4;
    pub const POINTER_EVENT: u8 = 5;
    pub const CLIENT_CUT_TEXT: u8 = 6;
    pub const ENABLE_CONTINUOUS_UPDATES: u8 = 150;
    pub const FENCE: u8 = 248;
    pub const SET_DESKTOP_SIZE: u8 = 251;
    pub const QEMU_CLIENT_MESSAGE: u8 = 255;
}

/// RFB Fence message flags (TigerVNC / RFC extension).
pub mod fence_flags {
    pub const BLOCK_BEFORE: u32 = 1 << 0;
    pub const BLOCK_AFTER: u32 = 1 << 1;
    pub const SYNC_NEXT: u32 = 1 << 2;
    pub const REQUEST: u32 = 1 << 31;
}

/// ExtendedClipboard flags (TigerVNC / RFB extension `-1063131698`).
pub mod ext_clipboard {
    pub const FORMAT_TEXT: u32 = 1 << 0;
    pub const ACTION_CAPS: u32 = 1 << 24;
    pub const ACTION_REQUEST: u32 = 1 << 25;
    pub const ACTION_PEEK: u32 = 1 << 26;
    pub const ACTION_NOTIFY: u32 = 1 << 27;
    pub const ACTION_PROVIDE: u32 = 1 << 28;
}

/// Standard RFB security types (RFC 6143 + VeNCrypt + Apple ARD + UltraVNC MS-Logon II).
pub mod security_type {
    pub const INVALID: u8 = 0;
    pub const NONE: u8 = 1;
    pub const VNC_AUTH: u8 = 2;
    pub const VENCRYPT: u8 = 19;
    /// Apple Remote Desktop / macOS Screen Sharing Diffie-Hellman + AES-128-ECB (`30`).
    pub const APPLE_DH: u8 = 30;
    /// UltraVNC MS-Logon II 64-bit Diffie-Hellman + DES-CBC (`113`).
    pub const MS_LOGON_II: u8 = 113;
}

/// VeNCrypt 0.2 sub-type identifiers (big-endian `u32`).
pub mod vencrypt_subtype {
    pub const PLAIN: u32 = 256;
    pub const TLS_NONE: u32 = 257;
    pub const TLS_VNC: u32 = 258;
    pub const TLS_PLAIN: u32 = 259;
    pub const X509_NONE: u32 = 260;
    pub const X509_VNC: u32 = 261;
    pub const X509_PLAIN: u32 = 262;
}

/// Screen descriptor carried inside `ExtendedDesktopSize` (`-308`) and `SetDesktopSize` (`251`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RfbScreen {
    pub id: u32,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub flags: u32,
}

/// Unified error type for the pure-Rust RFB 3.8 client engine.
#[derive(Debug, Error)]
pub enum RfbError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("connection timed out after {0}s")]
    Timeout(u64),
    #[error("unsupported RFB protocol version: {0}")]
    UnsupportedVersion(String),
    #[error("RFB protocol violation: {0}")]
    Protocol(String),
    #[error("server rejected connection: {0}")]
    ServerRejected(String),
    #[error("no mutually supported security type (server offered: {0:?})")]
    NoSupportedSecurity(Vec<u8>),
    #[error("authentication failed: {0}")]
    AuthFailed(String),
    #[error("authentication cancelled by user")]
    AuthCancelled,
    #[error("unencrypted VNC authentication ({scheme}) blocked by user")]
    InsecureAuthRejected { scheme: &'static str },
    #[error(
        "timed out after {timeout_secs}s waiting for unencrypted VNC authentication ({scheme}) confirmation"
    )]
    InsecureAuthTimeout {
        scheme: &'static str,
        timeout_secs: u64,
    },
    #[error("TLS error: {0}")]
    Tls(String),
    #[error("TLS certificate rejected by user or policy: {0}")]
    CertRejected(String),
    #[error("invalid pixel format: {0}")]
    InvalidPixelFormat(String),
    #[error(
        "framebuffer dimensions {width}x{height} exceed safety limit ({RFB_MAX_WIDTH}x{RFB_MAX_HEIGHT})"
    )]
    InvalidDimensions { width: u32, height: u32 },
    #[error("rectangle ({x},{y} {w}x{h}) exceeds framebuffer bounds ({fb_w}x{fb_h})")]
    RectOutOfBounds {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        fb_w: u16,
        fb_h: u16,
    },
    #[error("payload size {size} exceeds safety cap {limit}")]
    PayloadLimitExceeded { size: usize, limit: usize },
    #[error("zlib decompression error: {0}")]
    Zlib(String),
    #[error("JPEG decode error: {0}")]
    Jpeg(String),
    #[error("SSH tunnel unavailable: {0}")]
    TunnelUnavailable(String),
    #[error("SSH tunnel failed: {0}")]
    TunnelFailed(String),
    #[error("session closed")]
    Closed,
}

/// Validates desktop framebuffer dimensions against `RFB_MAX_WIDTH` × `RFB_MAX_HEIGHT` and overflow.
#[inline]
pub fn validate_desktop_dimensions(width: u32, height: u32) -> Result<usize, RfbError> {
    if width == 0 || height == 0 || width > RFB_MAX_WIDTH || height > RFB_MAX_HEIGHT {
        return Err(RfbError::InvalidDimensions { width, height });
    }
    let bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or(RfbError::InvalidDimensions { width, height })?;
    Ok(bytes)
}

/// Validates that a rectangle `(x, y, w, h)` fits strictly inside `(fb_w, fb_h)`.
#[inline]
pub fn validate_rect_bounds(
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    fb_w: u16,
    fb_h: u16,
) -> Result<(), RfbError> {
    let x_end = u32::from(x) + u32::from(w);
    let y_end = u32::from(y) + u32::from(h);
    if x_end > u32::from(fb_w) || y_end > u32::from(fb_h) {
        return Err(RfbError::RectOutOfBounds {
            x,
            y,
            w,
            h,
            fb_w,
            fb_h,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfb_versions_accurately() {
        assert_eq!(
            RfbVersion::parse_server_banner(b"RFB 003.008\n").unwrap(),
            RfbVersion::V3_8
        );
        assert_eq!(
            RfbVersion::parse_server_banner(b"RFB 003.007\n").unwrap(),
            RfbVersion::V3_7
        );
        assert_eq!(
            RfbVersion::parse_server_banner(b"RFB 003.003\n").unwrap(),
            RfbVersion::V3_3
        );
        // Apple Screen Sharing advertises 003.889 -> negotiates 3.8 cleanly.
        assert_eq!(
            RfbVersion::parse_server_banner(b"RFB 003.889\n").unwrap(),
            RfbVersion::V3_8
        );
        RfbVersion::parse_server_banner(b"HTTP/1.1 200").unwrap_err();
    }

    #[test]
    fn validates_bounds_and_rejects_oversized_rects() {
        validate_desktop_dimensions(1920, 1080).unwrap();
        validate_desktop_dimensions(0, 1080).unwrap_err();
        validate_desktop_dimensions(RFB_MAX_WIDTH + 1, 100).unwrap_err();
        validate_rect_bounds(0, 0, 100, 100, 100, 100).unwrap();
        validate_rect_bounds(50, 50, 51, 50, 100, 100).unwrap_err();
    }
}
