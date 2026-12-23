//! Pure-data Graphical Remote Desktop domain types, double-buffered tiled-dirty
//! BGRA8 framebuffer, input/scancode/keysym tables, zeroized secret wrapper, and
//! asynchronous [`DesktopSession`] trait (Layer 0 — zero UI / GPUI / protocol deps).
//!
//! Shared between Core (`pawsh-app` `DesktopPaneView`), `pawsh-plugin-api`
//! (`DesktopSessionProvider`), and graphical transport plugins (`pawsh-plugin-vnc`,
//! `pawsh-plugin-rdp`, and future remote-display protocols).

use crate::id::SessionId;
use crate::session::{SessionControlEvent, SessionTarget, TransportControl};
use crate::transport::TransportError;
use bitflags::bitflags;
use parking_lot::{Mutex, RwLock, RwLockReadGuard};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::sync::{Notify, mpsc};
use zeroize::Zeroizing;

/// Hard safety cap for remote desktop framebuffer width (`8K UHD`).
pub const MAX_DESKTOP_WIDTH: u32 = 8_192;

/// Hard safety cap for remote desktop framebuffer height (`8K UHD`).
pub const MAX_DESKTOP_HEIGHT: u32 = 4_320;

/// Maximum permitted BGRA8 framebuffer allocation (`8192 × 4320 × 4` ≈ `135 MiB`).
pub const MAX_DESKTOP_FRAMEBUFFER_BYTES: usize =
    (MAX_DESKTOP_WIDTH as usize) * (MAX_DESKTOP_HEIGHT as usize) * 4;

/// Interior width/height of one GPU atlas tile in framebuffer pixels.
///
/// Paired with [`DESKTOP_TILE_BORDER`] (`1px` on each side), every uploaded tile is at most
/// `256 × 256` (`<= 512px` GPUI dedicated-texture threshold), packing cleanly (`4 × 4 = 16` tiles)
/// into persistent `1024 × 1024` `B8G8R8A8_UNORM` GPU atlas textures with zero seams under
/// bilinear filtering at any zoom or HiDPI scale.
pub const DESKTOP_TILE_INNER: u32 = 254;

/// Neighboring pixel gutter replicated around each tile for seamless bilinear GPU sampling.
pub const DESKTOP_TILE_BORDER: u32 = 1;

/// Maximum uploaded GPU atlas tile dimension (`DESKTOP_TILE_INNER + 2 * DESKTOP_TILE_BORDER`).
pub const DESKTOP_TILE_ATLAS_MAX: u32 = DESKTOP_TILE_INNER + DESKTOP_TILE_BORDER * 2;

/// Maximum permitted custom cursor bitmap width or height in pixels (`256 × 256`).
pub const MAX_DESKTOP_CURSOR_DIM: u32 = 256;

/// Maximum dirty rectangles retained individually before collapsing into their union bounding box.
const MAX_COALESCED_DIRTY_RECTS: usize = 64;

/// Maximum queued remote clipboard updates retained per session (prevents unbounded growth).
const MAX_REMOTE_CLIPBOARD_QUEUE: usize = 8;

/// Zeroizing wrapper for sensitive credential strings (VNC/RDP passwords).
///
/// Automatically wipes backing memory on drop and always redacts its value in `Debug`
/// and `Display` output. Never implements `Serialize` so secrets cannot accidentally leak
/// into `config.toml`, `workspace.json`, or `SessionTarget::payload`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(Zeroizing<String>);

impl SecretString {
    /// Creates a new zeroizing secret wrapper.
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// Exposes the underlying secret slice strictly for immediate auth/cryptographic use.
    #[inline]
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString([REDACTED])")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Validates desktop framebuffer dimensions against [`MAX_DESKTOP_WIDTH`] / [`MAX_DESKTOP_HEIGHT`]
/// and returns the exact BGRA8 byte length (`width * height * 4`) when valid.
#[inline]
pub const fn validate_desktop_dimensions(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_DESKTOP_WIDTH || height > MAX_DESKTOP_HEIGHT {
        return None;
    }
    let Some(pixels) = (width as usize).checked_mul(height as usize) else {
        return None;
    };
    let Some(bytes) = pixels.checked_mul(4) else {
        return None;
    };
    if bytes > MAX_DESKTOP_FRAMEBUFFER_BYTES {
        return None;
    }
    Some(bytes)
}

/// Pixel rectangle in framebuffer coordinates (`x`, `y`, `width`, `height`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DesktopRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl DesktopRect {
    #[inline]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[inline]
    pub const fn full(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    #[inline]
    pub const fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }

    #[inline]
    pub const fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }

    #[inline]
    pub const fn area(self) -> u64 {
        (self.width as u64) * (self.height as u64)
    }

    /// Clamps this rectangle to `[0..fb_width, 0..fb_height]`, returning `None` if empty/outside.
    #[inline]
    pub const fn clamp_to(self, fb_width: u32, fb_height: u32) -> Option<Self> {
        if self.is_empty() || self.x >= fb_width || self.y >= fb_height {
            return None;
        }
        let max_w = fb_width - self.x;
        let max_h = fb_height - self.y;
        let w = if self.width > max_w {
            max_w
        } else {
            self.width
        };
        let h = if self.height > max_h {
            max_h
        } else {
            self.height
        };
        if w == 0 || h == 0 {
            return None;
        }
        Some(Self {
            x: self.x,
            y: self.y,
            width: w,
            height: h,
        })
    }

    /// Expands this rectangle on all four sides by `margin` pixels, clamped to `[0..max_w, 0..max_h]`.
    #[inline]
    pub const fn expand(self, margin: u32, max_w: u32, max_h: u32) -> Option<Self> {
        if self.is_empty() || max_w == 0 || max_h == 0 {
            return None;
        }
        let x0 = self.x.saturating_sub(margin);
        let y0 = self.y.saturating_sub(margin);
        let x1_raw = self.right().saturating_add(margin);
        let y1_raw = self.bottom().saturating_add(margin);
        let x1 = if x1_raw > max_w { max_w } else { x1_raw };
        let y1 = if y1_raw > max_h { max_h } else { y1_raw };
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(Self {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        })
    }

    /// Returns `true` if `self` and `other` overlap or share an edge (within `0px`).
    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.x <= other.right()
            && other.x <= self.right()
            && self.y <= other.bottom()
            && other.y <= self.bottom()
    }

    /// Returns the tight bounding box enclosing both `self` and `other`.
    #[inline]
    pub const fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x0 = if self.x < other.x { self.x } else { other.x };
        let y0 = if self.y < other.y { self.y } else { other.y };
        let r0 = self.right();
        let r1 = other.right();
        let x1 = if r0 > r1 { r0 } else { r1 };
        let b0 = self.bottom();
        let b1 = other.bottom();
        let y1 = if b0 > b1 { b0 } else { b1 };
        Self {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
    }
}

/// Requested or reported remote desktop viewport dimensions and DPI scale factor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DesktopSize {
    pub width: u32,
    pub height: u32,
    /// Desktop DPI scaling factor in percent (`100..=500`, default `100`).
    pub scale_factor_percent: u16,
}

impl Default for DesktopSize {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            scale_factor_percent: 100,
        }
    }
}

impl DesktopSize {
    #[inline]
    pub const fn new(width: u32, height: u32, scale_factor_percent: u16) -> Self {
        Self {
            width,
            height,
            scale_factor_percent,
        }
    }

    /// Clamps dimensions and scale factor to valid protocol/framebuffer bounds.
    #[inline]
    pub const fn clamped(self) -> Self {
        let w = if self.width < 200 {
            200
        } else if self.width > MAX_DESKTOP_WIDTH {
            MAX_DESKTOP_WIDTH
        } else {
            self.width
        };
        let h = if self.height < 200 {
            200
        } else if self.height > MAX_DESKTOP_HEIGHT {
            MAX_DESKTOP_HEIGHT
        } else {
            self.height
        };
        let scale = if self.scale_factor_percent < 100 {
            100
        } else if self.scale_factor_percent > 500 {
            500
        } else {
            self.scale_factor_percent
        };
        Self {
            width: w,
            height: h,
            scale_factor_percent: scale,
        }
    }
}

/// Byte order of packed 32-bit desktop pixel buffers (`Bgra8` is native to GPUI 0.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopPixelFormat {
    #[default]
    Bgra8,
    Rgba8,
}

/// Converts packed RGBA8 pixels from `src` into packed straight-alpha BGRA8 pixels in `dst`
/// with zero heap allocations (processes `min(src.len(), dst.len()) / 4` pixels).
#[inline]
pub fn rgba_to_bgra_slice(src: &[u8], dst: &mut [u8]) {
    let pixel_count = (src.len() / 4).min(dst.len() / 4);
    let (src_chunks, _) = src[..pixel_count * 4].as_chunks::<4>();
    let (dst_chunks, _) = dst[..pixel_count * 4].as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = s[3];
    }
}

/// Swizzles packed RGBA8 <-> BGRA8 pixels in place with zero heap allocations.
#[inline]
pub fn rgba_to_bgra_in_place(buf: &mut [u8]) {
    for px in buf.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

/// Converts packed RGB24 pixels (`[R, G, B]`) into opaque BGRA8 (`[B, G, R, 0xFF]`) in `dst`.
#[inline]
pub fn rgb24_to_bgra_slice(src: &[u8], dst: &mut [u8]) {
    let pixel_count = (src.len() / 3).min(dst.len() / 4);
    let (src_chunks, _) = src[..pixel_count * 3].as_chunks::<3>();
    let (dst_chunks, _) = dst[..pixel_count * 4].as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = 0xFF;
    }
}

/// Converts packed little-endian RGB565 pixels (`RRRRRGGG GGGBBBBB`) into opaque BGRA8 in `dst`.
#[inline]
pub fn rgb565_to_bgra_slice(src: &[u8], dst: &mut [u8]) {
    let pixel_count = (src.len() / 2).min(dst.len() / 4);
    let (src_chunks, _) = src[..pixel_count * 2].as_chunks::<2>();
    let (dst_chunks, _) = dst[..pixel_count * 4].as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        let v = u16::from_le_bytes([s[0], s[1]]);
        let r5 = ((v >> 11) & 0x1F) as u8;
        let g6 = ((v >> 5) & 0x3F) as u8;
        let b5 = (v & 0x1F) as u8;
        d[0] = (b5 << 3) | (b5 >> 2);
        d[1] = (g6 << 2) | (g6 >> 4);
        d[2] = (r5 << 3) | (r5 >> 2);
        d[3] = 0xFF;
    }
}

/// Decoded straight-alpha BGRA8 custom remote cursor bitmap (VNC `RichCursor` / RDP `PointerUpdate`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopCursorShape {
    pub width: u32,
    pub height: u32,
    pub hotspot_x: u32,
    pub hotspot_y: u32,
    /// Straight-alpha BGRA8 pixels (`len == width * height * 4`).
    pub bgra: Arc<[u8]>,
}

impl DesktopCursorShape {
    /// Constructs a validated [`DesktopCursorShape`], returning `None` if dimensions exceed
    /// [`MAX_DESKTOP_CURSOR_DIM`] or byte length does not match `width * height * 4`.
    pub fn new(
        width: u32,
        height: u32,
        hotspot_x: u32,
        hotspot_y: u32,
        bgra: impl Into<Arc<[u8]>>,
    ) -> Option<Self> {
        if width == 0
            || height == 0
            || width > MAX_DESKTOP_CURSOR_DIM
            || height > MAX_DESKTOP_CURSOR_DIM
        {
            return None;
        }
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        let bgra: Arc<[u8]> = bgra.into();
        if bgra.len() != expected {
            return None;
        }
        Some(Self {
            width,
            height,
            hotspot_x: hotspot_x.min(width.saturating_sub(1)),
            hotspot_y: hotspot_y.min(height.saturating_sub(1)),
            bgra,
        })
    }
}

/// Active remote pointer visual state published by a [`DesktopSession`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DesktopCursorState {
    #[default]
    SystemDefault,
    Hidden,
    Custom(Arc<DesktopCursorShape>),
}

bitflags! {
    /// Protocol capabilities advertised by a live [`DesktopSession`] so Core's live settings drawer
    /// enables only controls meaningful for the active protocol/server.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(transparent)]
    pub struct DesktopCapabilities: u32 {
        const DYNAMIC_RESIZE     = 1 << 0;
        const CLIPBOARD_SYNC     = 1 << 1;
        const CUSTOM_CURSOR      = 1 << 2;
        const LIVE_QUALITY       = 1 << 3;
        const LIVE_PIXEL_FORMAT  = 1 << 4;
        const AUDIO_PLAYBACK     = 1 << 5;
        const FORCE_FULL_REFRESH = 1 << 6;
        const UNICODE_KEY_INPUT  = 1 << 7;
        const SCANCODE_KEY_INPUT = 1 << 8;
        const TLS_ENCRYPTED      = 1 << 9;
    }
}

/// Real-time performance & transport telemetry snapshot published by a [`DesktopSession`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesktopTelemetry {
    pub fps: f32,
    pub rtt_ms: Option<u32>,
    pub decode_ms: f32,
    pub rx_kbps: f32,
    pub tx_kbps: f32,
    pub frames_received: u64,
    pub rects_last_frame: u32,
    pub framebuffer_width: u32,
    pub framebuffer_height: u32,
    pub active_encoding: String,
    pub security_label: String,
    pub encrypted: bool,
    pub color_depth_bits: u8,
    pub capabilities: DesktopCapabilities,
}

/// How the remote framebuffer maps onto the local GPUI pane viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopScalingMode {
    /// Preserve aspect ratio inside pane bounds (letterboxed/pillarboxed if aspect differs).
    #[default]
    Fit,
    /// Native 1:1 device/logical pixel mapping (scrollable/panned when larger than pane).
    ActualSize,
    /// Fill the entire pane bounds (stretches if aspect ratio differs).
    Stretch,
}

/// Clipboard synchronization direction between local OS and remote desktop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopClipboardMode {
    #[default]
    Bidirectional,
    LocalToRemote,
    RemoteToLocal,
    Disabled,
}

impl DesktopClipboardMode {
    #[inline]
    pub const fn allows_send(self) -> bool {
        matches!(self, Self::Bidirectional | Self::LocalToRemote)
    }

    #[inline]
    pub const fn allows_receive(self) -> bool {
        matches!(self, Self::Bidirectional | Self::RemoteToLocal)
    }
}

/// Cursor presentation mode inside a remote desktop pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopCursorMode {
    /// Render rich remote cursor bitmap locally at zero-latency pointer position.
    #[default]
    Local,
    /// Rely on server-drawn cursor in the framebuffer (hides local OS cursor when inside).
    Remote,
    /// Render a minimal high-contrast local dot cursor.
    Dot,
}

/// High-level quality/bandwidth preset adjustable live mid-session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopQualityPreset {
    #[default]
    Auto,
    Lossless,
    High,
    Balanced,
    LowBandwidth,
}

/// Live-adjustable runtime settings for an active graphical remote desktop session.
///
/// Shared uniformly across Core's per-session toolbar / live settings drawer and protocol plugins.
/// Protocol-specific live knobs travel cleanly in [`Self::protocol_extra`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopLiveSettings {
    pub scaling_mode: DesktopScalingMode,
    pub view_only: bool,
    pub capture_all_keys: bool,
    pub dynamic_resize: bool,
    pub clipboard_mode: DesktopClipboardMode,
    pub cursor_mode: DesktopCursorMode,
    /// Target FPS cap (`0` = uncapped/server-driven; otherwise `1..=120`, default `60`).
    pub target_fps: u16,
    pub quality_preset: DesktopQualityPreset,
    /// Compression level (`0..=9`, default `6`).
    pub compression_level: u8,
    /// Lossy JPEG/codec quality (`0..=9`, default `7`).
    pub jpeg_quality: u8,
    /// Scroll wheel sensitivity multiplier in percent (`25..=400`, default `100`).
    pub scroll_speed_percent: u16,
    /// Show live HUD telemetry pill (FPS, RTT, Mbps, active codec) in session toolbar.
    pub show_telemetry_hud: bool,
    /// Protocol-specific live settings map (never contains credentials).
    pub protocol_extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for DesktopLiveSettings {
    fn default() -> Self {
        Self {
            scaling_mode: DesktopScalingMode::Fit,
            view_only: false,
            capture_all_keys: false,
            dynamic_resize: true,
            clipboard_mode: DesktopClipboardMode::Bidirectional,
            cursor_mode: DesktopCursorMode::Local,
            target_fps: 60,
            quality_preset: DesktopQualityPreset::Auto,
            compression_level: 6,
            jpeg_quality: 7,
            scroll_speed_percent: 100,
            show_telemetry_hud: true,
            protocol_extra: serde_json::Map::new(),
        }
    }
}

impl DesktopLiveSettings {
    /// Returns a validated copy with all numeric knobs clamped to safe ranges.
    #[must_use]
    pub fn clamped(mut self) -> Self {
        self.target_fps = if self.target_fps == 0 {
            0
        } else {
            self.target_fps.clamp(5, 120)
        };
        self.compression_level = self.compression_level.min(9);
        self.jpeg_quality = self.jpeg_quality.min(9);
        self.scroll_speed_percent = self.scroll_speed_percent.clamp(25, 400);
        self
    }
}

bitflags! {
    /// Keyboard modifier & lock-key bitmask for graphical remote desktop input.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct DesktopModifiers: u16 {
        const SHIFT       = 1 << 0;
        const CTRL        = 1 << 1;
        const ALT         = 1 << 2;
        const SUPER       = 1 << 3;
        const CAPS_LOCK   = 1 << 4;
        const NUM_LOCK    = 1 << 5;
        const SCROLL_LOCK = 1 << 6;
        const ALT_GR      = 1 << 7;
    }

    /// Currently depressed mouse buttons bitmask.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct DesktopMouseButtons: u8 {
        const LEFT    = 1 << 0;
        const MIDDLE  = 1 << 1;
        const RIGHT   = 1 << 2;
        const BACK    = 1 << 3;
        const FORWARD = 1 << 4;
    }
}

/// Mouse button identifier for [`DesktopInputEvent::PointerButton`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DesktopMouseButton {
    Left,
    Middle,
    Right,
    Back,
    Forward,
}

impl DesktopMouseButton {
    #[inline]
    pub const fn bit(self) -> DesktopMouseButtons {
        match self {
            Self::Left => DesktopMouseButtons::LEFT,
            Self::Middle => DesktopMouseButtons::MIDDLE,
            Self::Right => DesktopMouseButtons::RIGHT,
            Self::Back => DesktopMouseButtons::BACK,
            Self::Forward => DesktopMouseButtons::FORWARD,
        }
    }
}

/// XT Set-1 / PS/2 scancode (`code` + `extended` 0xE0 prefix flag) used by both
/// RDP FastPath Scancode input and VNC QEMU Extended Key Event (`-258`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DesktopScancode {
    pub code: u8,
    pub extended: bool,
}

impl DesktopScancode {
    #[inline]
    pub const fn normal(code: u8) -> Self {
        Self {
            code,
            extended: false,
        }
    }

    #[inline]
    pub const fn extended(code: u8) -> Self {
        Self {
            code,
            extended: true,
        }
    }

    /// Encodes into QEMU Extended Key Event RFB `keycode` (`(0x80 | code)` when extended,
    /// matching QEMU RFB spec section 2.5.1 / RFB keycode encoding).
    #[inline]
    pub const fn to_rfb_xt_keycode(self) -> u32 {
        if self.extended {
            0x0080 | (self.code as u32)
        } else {
            self.code as u32
        }
    }
}

/// Maps a canonical GPUI/DOM lowercase key name into its US-QWERTY XT Set-1 [`DesktopScancode`].
#[must_use]
pub fn key_name_to_xt_scancode(key: &str) -> Option<DesktopScancode> {
    let lower = key.to_ascii_lowercase();
    let sc = match lower.as_str() {
        "escape" | "esc" => DesktopScancode::normal(0x01),
        "1" | "!" => DesktopScancode::normal(0x02),
        "2" | "@" => DesktopScancode::normal(0x03),
        "3" | "#" => DesktopScancode::normal(0x04),
        "4" | "$" => DesktopScancode::normal(0x05),
        "5" | "%" => DesktopScancode::normal(0x06),
        "6" | "^" => DesktopScancode::normal(0x07),
        "7" | "&" => DesktopScancode::normal(0x08),
        "8" | "*" => DesktopScancode::normal(0x09),
        "9" | "(" => DesktopScancode::normal(0x0A),
        "0" | ")" => DesktopScancode::normal(0x0B),
        "-" | "_" => DesktopScancode::normal(0x0C),
        "=" | "+" => DesktopScancode::normal(0x0D),
        "backspace" => DesktopScancode::normal(0x0E),
        "tab" => DesktopScancode::normal(0x0F),
        "q" => DesktopScancode::normal(0x10),
        "w" => DesktopScancode::normal(0x11),
        "e" => DesktopScancode::normal(0x12),
        "r" => DesktopScancode::normal(0x13),
        "t" => DesktopScancode::normal(0x14),
        "y" => DesktopScancode::normal(0x15),
        "u" => DesktopScancode::normal(0x16),
        "i" => DesktopScancode::normal(0x17),
        "o" => DesktopScancode::normal(0x18),
        "p" => DesktopScancode::normal(0x19),
        "[" | "{" => DesktopScancode::normal(0x1A),
        "]" | "}" => DesktopScancode::normal(0x1B),
        "enter" | "return" => DesktopScancode::normal(0x1C),
        "control" | "ctrl" | "lcontrol" => DesktopScancode::normal(0x1D),
        "rcontrol" => DesktopScancode::extended(0x1D),
        "a" => DesktopScancode::normal(0x1E),
        "s" => DesktopScancode::normal(0x1F),
        "d" => DesktopScancode::normal(0x20),
        "f" => DesktopScancode::normal(0x21),
        "g" => DesktopScancode::normal(0x22),
        "h" => DesktopScancode::normal(0x23),
        "j" => DesktopScancode::normal(0x24),
        "k" => DesktopScancode::normal(0x25),
        "l" => DesktopScancode::normal(0x26),
        ";" | ":" => DesktopScancode::normal(0x27),
        "'" | "\"" => DesktopScancode::normal(0x28),
        "`" | "~" => DesktopScancode::normal(0x29),
        "shift" | "lshift" => DesktopScancode::normal(0x2A),
        "\\" | "|" => DesktopScancode::normal(0x2B),
        "z" => DesktopScancode::normal(0x2C),
        "x" => DesktopScancode::normal(0x2D),
        "c" => DesktopScancode::normal(0x2E),
        "v" => DesktopScancode::normal(0x2F),
        "b" => DesktopScancode::normal(0x30),
        "n" => DesktopScancode::normal(0x31),
        "m" => DesktopScancode::normal(0x32),
        "," | "<" => DesktopScancode::normal(0x33),
        "." | ">" => DesktopScancode::normal(0x34),
        "/" | "?" => DesktopScancode::normal(0x35),
        "rshift" => DesktopScancode::normal(0x36),
        "alt" | "lalt" => DesktopScancode::normal(0x38),
        "ralt" | "altgr" => DesktopScancode::extended(0x38),
        "space" | " " => DesktopScancode::normal(0x39),
        "capslock" => DesktopScancode::normal(0x3A),
        "f1" => DesktopScancode::normal(0x3B),
        "f2" => DesktopScancode::normal(0x3C),
        "f3" => DesktopScancode::normal(0x3D),
        "f4" => DesktopScancode::normal(0x3E),
        "f5" => DesktopScancode::normal(0x3F),
        "f6" => DesktopScancode::normal(0x40),
        "f7" => DesktopScancode::normal(0x41),
        "f8" => DesktopScancode::normal(0x42),
        "f9" => DesktopScancode::normal(0x43),
        "f10" => DesktopScancode::normal(0x44),
        "numlock" => DesktopScancode::normal(0x45),
        "scrolllock" => DesktopScancode::normal(0x46),
        "f11" => DesktopScancode::normal(0x57),
        "f12" => DesktopScancode::normal(0x58),
        "home" => DesktopScancode::extended(0x47),
        "up" => DesktopScancode::extended(0x48),
        "pageup" => DesktopScancode::extended(0x49),
        "left" => DesktopScancode::extended(0x4B),
        "right" => DesktopScancode::extended(0x4D),
        "end" => DesktopScancode::extended(0x4F),
        "down" => DesktopScancode::extended(0x50),
        "pagedown" => DesktopScancode::extended(0x51),
        "insert" => DesktopScancode::extended(0x52),
        "delete" => DesktopScancode::extended(0x53),
        "super" | "meta" | "cmd" | "win" | "lsuper" => DesktopScancode::extended(0x5B),
        "rsuper" => DesktopScancode::extended(0x5C),
        "contextmenu" | "menu" => DesktopScancode::extended(0x5D),
        "printscreen" => DesktopScancode::extended(0x37),
        _ => return None,
    };
    Some(sc)
}

/// Maps a canonical GPUI/DOM key name + optional character + shift state to an X11 KeySym
/// (RFC 6143 §7.5.4 / X11 keysymdef).
#[must_use]
pub fn key_to_x11_keysym(key: &str, key_char: Option<&str>, shift: bool) -> Option<u32> {
    let lower = key.to_ascii_lowercase();
    let special = match lower.as_str() {
        "backspace" => Some(0xFF08),
        "tab" => Some(0xFF09),
        "enter" | "return" => Some(0xFF0D),
        "pause" => Some(0xFF13),
        "scrolllock" => Some(0xFF14),
        "escape" | "esc" => Some(0xFF1B),
        "home" => Some(0xFF50),
        "left" => Some(0xFF51),
        "up" => Some(0xFF52),
        "right" => Some(0xFF53),
        "down" => Some(0xFF54),
        "pageup" => Some(0xFF55),
        "pagedown" => Some(0xFF56),
        "end" => Some(0xFF57),
        "printscreen" => Some(0xFF61),
        "insert" => Some(0xFF63),
        "contextmenu" | "menu" => Some(0xFF67),
        "numlock" => Some(0xFF7F),
        "f1" => Some(0xFFBE),
        "f2" => Some(0xFFBF),
        "f3" => Some(0xFFC0),
        "f4" => Some(0xFFC1),
        "f5" => Some(0xFFC2),
        "f6" => Some(0xFFC3),
        "f7" => Some(0xFFC4),
        "f8" => Some(0xFFC5),
        "f9" => Some(0xFFC6),
        "f10" => Some(0xFFC7),
        "f11" => Some(0xFFC8),
        "f12" => Some(0xFFC9),
        "shift" | "lshift" => Some(0xFFE1),
        "rshift" => Some(0xFFE2),
        "control" | "ctrl" | "lcontrol" => Some(0xFFE3),
        "rcontrol" => Some(0xFFE4),
        "capslock" => Some(0xFFE5),
        "alt" | "lalt" => Some(0xFFE9),
        "ralt" | "altgr" => Some(0xFFEA),
        "super" | "meta" | "cmd" | "win" | "lsuper" => Some(0xFFEB),
        "rsuper" => Some(0xFFEC),
        "delete" => Some(0xFFFF),
        "space" => Some(0x0020),
        _ => None,
    };
    if special.is_some() {
        return special;
    }

    if let Some(kc) = key_char {
        let mut chars = kc.chars();
        if let (Some(ch), None) = (chars.next(), chars.next())
            && !ch.is_control()
        {
            return Some(char_to_x11_keysym(ch));
        }
    }

    let mut chars = key.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        let resolved = if shift && ch.is_ascii_lowercase() {
            ch.to_ascii_uppercase()
        } else {
            ch
        };
        return Some(char_to_x11_keysym(resolved));
    }

    None
}

/// Converts a single Unicode scalar value to its canonical X11 KeySym.
#[inline]
#[must_use]
pub const fn char_to_x11_keysym(ch: char) -> u32 {
    let cp = ch as u32;
    if cp >= 0x0020 && cp <= 0x00FF {
        cp
    } else {
        0x0100_0000 | cp
    }
}

/// Keyboard event routed to a [`DesktopSession`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopKeyEvent {
    pub key: String,
    pub key_char: Option<String>,
    pub scancode: Option<DesktopScancode>,
    pub keysym: Option<u32>,
    pub modifiers: DesktopModifiers,
    pub pressed: bool,
    pub is_repeat: bool,
}

/// One-click remote desktop special key combinations surfaced in toolbar & command palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopSpecialKeyCombo {
    CtrlAltDel,
    CtrlAltEnd,
    WinL,
    AltTab,
    SuperKey,
    PrintScreen,
    CtrlAltBackspace,
    CtrlAltF1,
    CtrlAltF2,
    CtrlAltF3,
    CtrlAltF7,
}

/// Unified graphical input event routed from `DesktopPaneView` to a [`DesktopSession`].
#[derive(Clone, Debug, PartialEq)]
pub enum DesktopInputEvent {
    PointerMove {
        x: u16,
        y: u16,
        buttons: DesktopMouseButtons,
    },
    PointerButton {
        x: u16,
        y: u16,
        button: DesktopMouseButton,
        pressed: bool,
        buttons: DesktopMouseButtons,
    },
    /// Mouse wheel scroll event in remote framebuffer coordinates.
    ///
    /// `delta_x` and `delta_y` are **pre-scaled notches** (already scaled once by
    /// [`DesktopLiveSettings::scroll_speed_percent`] inside `DesktopPaneView::handle_scroll`).
    /// Protocol backends MUST forward these notches directly without multiplying by
    /// `scroll_speed_percent` a second time.
    PointerWheel {
        x: u16,
        y: u16,
        delta_x: f32,
        delta_y: f32,
        buttons: DesktopMouseButtons,
    },
    Key(DesktopKeyEvent),
    ModifiersSync {
        modifiers: DesktopModifiers,
    },
    UnicodeText(String),
    SpecialCombo(DesktopSpecialKeyCombo),
    ReleaseAllKeys,
}

/// Published front-buffer state read by `DesktopPaneView` to extract only dirty 256×256 atlas tiles.
pub struct FrontFramebufferState {
    pub width: u32,
    pub height: u32,
    /// Straight-alpha BGRA8 pixels (`len == width * height * 4`).
    pub bgra: Vec<u8>,
    pub tiles_x: u32,
    pub tiles_y: u32,
    /// Monotonic per-tile generation (`len == tiles_x * tiles_y`).
    pub tile_generations: Vec<u64>,
    /// Incremented whenever `(width, height)` changes so GPU tile caches drop stale allocations.
    pub resize_generation: u64,
}

impl FrontFramebufferState {
    fn new(width: u32, height: u32) -> Self {
        let valid = validate_desktop_dimensions(width, height);
        let (w, h, len) = match valid {
            Some(bytes) => (width, height, bytes),
            None => (0, 0, 0),
        };
        let tiles_x = w.div_ceil(DESKTOP_TILE_INNER);
        let tiles_y = h.div_ceil(DESKTOP_TILE_INNER);
        let tile_count = (tiles_x as usize).saturating_mul(tiles_y as usize);
        Self {
            width: w,
            height: h,
            bgra: vec![0u8; len],
            tiles_x,
            tiles_y,
            tile_generations: vec![0u64; tile_count],
            resize_generation: 0,
        }
    }

    fn resize_if_needed(&mut self, width: u32, height: u32) -> bool {
        if self.width == width && self.height == height {
            return false;
        }
        let Some(len) = validate_desktop_dimensions(width, height) else {
            return false;
        };
        self.width = width;
        self.height = height;
        self.bgra.clear();
        self.bgra.resize(len, 0);
        self.tiles_x = width.div_ceil(DESKTOP_TILE_INNER);
        self.tiles_y = height.div_ceil(DESKTOP_TILE_INNER);
        let tile_count = (self.tiles_x as usize).saturating_mul(self.tiles_y as usize);
        self.tile_generations.clear();
        self.tile_generations.resize(tile_count, 0);
        self.resize_generation = self.resize_generation.saturating_add(1);
        true
    }

    fn mark_tiles_dirty(&mut self, rect: DesktopRect, generation: u64) {
        if self.width == 0 || self.height == 0 {
            return;
        }
        // Expand by 1px gutter so neighboring tiles sharing border texels also refresh.
        let Some(expanded) = rect.expand(DESKTOP_TILE_BORDER, self.width, self.height) else {
            return;
        };
        let tx0 = expanded.x / DESKTOP_TILE_INNER;
        let ty0 = expanded.y / DESKTOP_TILE_INNER;
        let tx1 = (expanded.right().saturating_sub(1)) / DESKTOP_TILE_INNER;
        let ty1 = (expanded.bottom().saturating_sub(1)) / DESKTOP_TILE_INNER;
        let max_tx = self.tiles_x.saturating_sub(1);
        let max_ty = self.tiles_y.saturating_sub(1);
        for ty in ty0..=ty1.min(max_ty) {
            let row_base = (ty as usize) * (self.tiles_x as usize);
            for tx in tx0..=tx1.min(max_tx) {
                if let Some(slot) = self.tile_generations.get_mut(row_base + (tx as usize)) {
                    *slot = generation;
                }
            }
        }
    }
}

/// Worker-exclusive BGRA8 back buffer with coalesced dirty-rectangle tracking.
///
/// Protocols decode frames directly into [`DesktopBackBuffer`] with **zero locking**, then
/// publish dirty scanlines to the shared [`DesktopFramebuffer`] via [`Self::commit_to`].
pub struct DesktopBackBuffer {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
    dirty: Vec<DesktopRect>,
    full_dirty: bool,
}

impl DesktopBackBuffer {
    /// Creates a new back buffer initialized to black (`0x000000FF`) for `(width, height)`.
    pub fn new(width: u32, height: u32) -> Self {
        let (w, h, len) = match validate_desktop_dimensions(width, height) {
            Some(bytes) => (width, height, bytes),
            None => (0, 0, 0),
        };
        let mut bgra = vec![0u8; len];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 0xFF;
        }
        Self {
            width: w,
            height: h,
            bgra,
            dirty: Vec::with_capacity(16),
            full_dirty: len > 0,
        }
    }

    #[inline]
    pub const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[inline]
    pub const fn stride_bytes(&self) -> usize {
        (self.width as usize) * 4
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        &self.bgra
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.bgra
    }

    /// Resizes the back buffer when `(width, height)` is valid (`<= 8192×4320`), returning `true`
    /// on success or `false` if rejected by safety bounds.
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        let Some(len) = validate_desktop_dimensions(width, height) else {
            return false;
        };
        if self.width == width && self.height == height {
            return true;
        }
        self.width = width;
        self.height = height;
        self.bgra.clear();
        self.bgra.resize(len, 0);
        for px in self.bgra.as_chunks_mut::<4>().0 {
            px[3] = 0xFF;
        }
        self.dirty.clear();
        self.full_dirty = true;
        true
    }

    /// Blits packed straight-alpha BGRA8 pixels into `rect` and marks `rect` dirty.
    pub fn blit_bgra_rect(&mut self, rect: DesktopRect, src: &[u8], src_stride_bytes: usize) {
        let Some(clamped) = rect.clamp_to(self.width, self.height) else {
            return;
        };
        let row_bytes = (clamped.width as usize) * 4;
        if src_stride_bytes < row_bytes {
            return;
        }
        let dst_stride = self.stride_bytes();
        let x_off = (clamped.x as usize) * 4;
        for row in 0..(clamped.height as usize) {
            let src_start = row.saturating_mul(src_stride_bytes);
            let Some(src_end) = src_start.checked_add(row_bytes) else {
                break;
            };
            if src_end > src.len() {
                break;
            }
            let dst_start = ((clamped.y as usize) + row) * dst_stride + x_off;
            let dst_end = dst_start + row_bytes;
            if dst_end > self.bgra.len() {
                break;
            }
            self.bgra[dst_start..dst_end].copy_from_slice(&src[src_start..src_end]);
        }
        self.mark_dirty(clamped);
    }

    /// Converts packed RGBA8 pixels directly into the BGRA8 back buffer (zero temp allocation).
    pub fn blit_rgba_rect(&mut self, rect: DesktopRect, src: &[u8], src_stride_bytes: usize) {
        let Some(clamped) = rect.clamp_to(self.width, self.height) else {
            return;
        };
        let row_bytes = (clamped.width as usize) * 4;
        if src_stride_bytes < row_bytes {
            return;
        }
        let dst_stride = self.stride_bytes();
        let x_off = (clamped.x as usize) * 4;
        for row in 0..(clamped.height as usize) {
            let src_start = row.saturating_mul(src_stride_bytes);
            let Some(src_end) = src_start.checked_add(row_bytes) else {
                break;
            };
            if src_end > src.len() {
                break;
            }
            let dst_start = ((clamped.y as usize) + row) * dst_stride + x_off;
            let dst_end = dst_start + row_bytes;
            if dst_end > self.bgra.len() {
                break;
            }
            rgba_to_bgra_slice(&src[src_start..src_end], &mut self.bgra[dst_start..dst_end]);
        }
        self.mark_dirty(clamped);
    }

    /// Fills `rect` with solid BGRA pixel `[b, g, r, a]` and marks `rect` dirty.
    pub fn fill_rect(&mut self, rect: DesktopRect, bgra_pixel: [u8; 4]) {
        let Some(clamped) = rect.clamp_to(self.width, self.height) else {
            return;
        };
        let dst_stride = self.stride_bytes();
        let x_off = (clamped.x as usize) * 4;
        let row_bytes = (clamped.width as usize) * 4;
        for row in 0..(clamped.height as usize) {
            let dst_start = ((clamped.y as usize) + row) * dst_stride + x_off;
            let dst_end = dst_start + row_bytes;
            if dst_end > self.bgra.len() {
                break;
            }
            for px in self.bgra[dst_start..dst_end].as_chunks_mut::<4>().0 {
                px.copy_from_slice(&bgra_pixel);
            }
        }
        self.mark_dirty(clamped);
    }

    /// Overlap-safe screen-to-screen rectangle copy (VNC `CopyRect` / RDP `ScrBlt`).
    pub fn copy_rect(&mut self, src_x: u32, src_y: u32, dst: DesktopRect) {
        let Some(dst_c) = dst.clamp_to(self.width, self.height) else {
            return;
        };
        let Some(src_c) = DesktopRect::new(src_x, src_y, dst_c.width, dst_c.height)
            .clamp_to(self.width, self.height)
        else {
            return;
        };
        let copy_w = dst_c.width.min(src_c.width);
        let copy_h = dst_c.height.min(src_c.height);
        if copy_w == 0 || copy_h == 0 || (src_c.x == dst_c.x && src_c.y == dst_c.y) {
            return;
        }
        let stride = self.stride_bytes();
        let row_bytes = (copy_w as usize) * 4;
        let copy_bottom_up = dst_c.y > src_c.y;
        for step in 0..(copy_h as usize) {
            let row = if copy_bottom_up {
                (copy_h as usize) - 1 - step
            } else {
                step
            };
            let s_off = ((src_c.y as usize) + row) * stride + (src_c.x as usize) * 4;
            let d_off = ((dst_c.y as usize) + row) * stride + (dst_c.x as usize) * 4;
            if s_off + row_bytes <= self.bgra.len() && d_off + row_bytes <= self.bgra.len() {
                self.bgra.copy_within(s_off..(s_off + row_bytes), d_off);
            }
        }
        self.mark_dirty(DesktopRect::new(dst_c.x, dst_c.y, copy_w, copy_h));
    }

    /// Records a dirty rectangle, coalescing overlapping rects and auto-collapsing when
    /// rect count exceeds `MAX_COALESCED_DIRTY_RECTS`.
    pub fn mark_dirty(&mut self, rect: DesktopRect) {
        if self.full_dirty {
            return;
        }
        let Some(clamped) = rect.clamp_to(self.width, self.height) else {
            return;
        };
        if clamped.x == 0
            && clamped.y == 0
            && clamped.width == self.width
            && clamped.height == self.height
        {
            self.dirty.clear();
            self.full_dirty = true;
            return;
        }
        for existing in &mut self.dirty {
            if existing.intersects(clamped) {
                *existing = existing.union(clamped);
                return;
            }
        }
        if self.dirty.len() >= MAX_COALESCED_DIRTY_RECTS {
            let mut merged = clamped;
            for r in self.dirty.drain(..) {
                merged = merged.union(r);
            }
            self.dirty.push(merged);
        } else {
            self.dirty.push(clamped);
        }
    }

    #[inline]
    pub fn mark_all_dirty(&mut self) {
        self.dirty.clear();
        self.full_dirty = self.width > 0 && self.height > 0;
    }

    #[inline]
    pub fn dirty_rects(&self) -> &[DesktopRect] {
        &self.dirty
    }

    #[inline]
    pub fn is_full_dirty(&self) -> bool {
        self.full_dirty
    }

    #[inline]
    pub fn has_dirty(&self) -> bool {
        self.full_dirty || !self.dirty.is_empty()
    }

    #[inline]
    pub fn clear_dirty(&mut self) {
        self.dirty.clear();
        self.full_dirty = false;
    }

    /// Commits accumulated dirty scanlines to `fb` and clears local dirty state.
    pub fn commit_to(&mut self, fb: &DesktopFramebuffer) -> u64 {
        let generation = fb.commit_from_back(self);
        self.clear_dirty();
        generation
    }
}

/// Shared double-buffered remote desktop framebuffer with monotonic per-tile generations,
/// visibility-gated GPUI wakeups, custom cursor state, remote clipboard handoff, and telemetry.
pub struct DesktopFramebuffer {
    front: RwLock<FrontFramebufferState>,
    frame_generation: AtomicU64,
    visible: AtomicBool,
    pending_while_hidden: AtomicBool,
    frame_notify: RwLock<Arc<Notify>>,
    cursor: RwLock<DesktopCursorState>,
    cursor_generation: AtomicU64,
    telemetry: RwLock<DesktopTelemetry>,
    telemetry_generation: AtomicU64,
    remote_clipboard: Mutex<VecDeque<String>>,
}

impl DesktopFramebuffer {
    /// Creates a new shared framebuffer initialized to `(width, height)`.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            front: RwLock::new(FrontFramebufferState::new(width, height)),
            frame_generation: AtomicU64::new(0),
            visible: AtomicBool::new(true),
            pending_while_hidden: AtomicBool::new(false),
            frame_notify: RwLock::new(Arc::new(Notify::new())),
            cursor: RwLock::new(DesktopCursorState::SystemDefault),
            cursor_generation: AtomicU64::new(0),
            telemetry: RwLock::new(DesktopTelemetry::default()),
            telemetry_generation: AtomicU64::new(0),
            remote_clipboard: Mutex::new(VecDeque::with_capacity(4)),
        }
    }

    #[inline]
    pub fn dimensions(&self) -> (u32, u32) {
        let guard = self.front.read();
        (guard.width, guard.height)
    }

    #[inline]
    pub fn frame_generation(&self) -> u64 {
        self.frame_generation.load(Ordering::Acquire)
    }

    #[inline]
    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Acquire)
    }

    /// Updates visibility gating; transitioning `false -> true` with pending frames fires a single wakeup.
    pub fn set_visible(&self, visible: bool) {
        let was_visible = self.visible.swap(visible, Ordering::AcqRel);
        if visible && !was_visible && self.pending_while_hidden.swap(false, Ordering::AcqRel) {
            self.frame_notify.read().notify_one();
        }
    }

    /// Swaps the underlying [`Notify`] handle (used on pane bind and cross-window tab adoption).
    pub fn swap_notifier(&self, notify: Arc<Notify>) {
        *self.frame_notify.write() = notify;
    }

    /// Returns a clone of the current frame-ready [`Notify`] handle.
    pub fn notifier(&self) -> Arc<Notify> {
        Arc::clone(&self.frame_notify.read())
    }

    fn wake_if_visible(&self) {
        if self.visible.load(Ordering::Acquire) {
            self.frame_notify.read().notify_one();
        } else {
            self.pending_while_hidden.store(true, Ordering::Release);
        }
    }

    /// Copies only dirty scanlines from `back` into the front buffer, updates monotonic per-tile
    /// generations (with 1px gutter expansion), and wakes GPUI if visible.
    pub fn commit_from_back(&self, back: &DesktopBackBuffer) -> u64 {
        let (bw, bh) = back.dimensions();
        if bw == 0 || bh == 0 || !back.has_dirty() {
            return self.frame_generation.load(Ordering::Acquire);
        }
        let next_gen = self.frame_generation.fetch_add(1, Ordering::AcqRel) + 1;
        {
            let mut front = self.front.write();
            let resized = front.resize_if_needed(bw, bh);
            if front.width != bw || front.height != bh {
                return next_gen;
            }
            if resized || back.is_full_dirty() {
                if front.bgra.len() == back.as_slice().len() {
                    front.bgra.copy_from_slice(back.as_slice());
                    front.mark_tiles_dirty(DesktopRect::full(bw, bh), next_gen);
                }
            } else {
                let stride = back.stride_bytes();
                let src = back.as_slice();
                for &rect in back.dirty_rects() {
                    let Some(clamped) = rect.clamp_to(bw, bh) else {
                        continue;
                    };
                    let row_bytes = (clamped.width as usize) * 4;
                    let x_off = (clamped.x as usize) * 4;
                    for row in 0..(clamped.height as usize) {
                        let off = ((clamped.y as usize) + row) * stride + x_off;
                        let end = off + row_bytes;
                        if end <= src.len() && end <= front.bgra.len() {
                            front.bgra[off..end].copy_from_slice(&src[off..end]);
                        }
                    }
                    front.mark_tiles_dirty(clamped, next_gen);
                }
            }
        }
        self.wake_if_visible();
        next_gen
    }

    /// Convenience helper committing a complete packed BGRA8 frame directly to the front buffer.
    pub fn commit_full_bgra(&self, width: u32, height: u32, bgra: &[u8]) -> u64 {
        let Some(expected) = validate_desktop_dimensions(width, height) else {
            return self.frame_generation.load(Ordering::Acquire);
        };
        if bgra.len() != expected {
            return self.frame_generation.load(Ordering::Acquire);
        }
        let next_gen = self.frame_generation.fetch_add(1, Ordering::AcqRel) + 1;
        {
            let mut front = self.front.write();
            let _ = front.resize_if_needed(width, height);
            if front.bgra.len() == bgra.len() {
                front.bgra.copy_from_slice(bgra);
                front.mark_tiles_dirty(DesktopRect::full(width, height), next_gen);
            }
        }
        self.wake_if_visible();
        next_gen
    }

    /// Acquires a short read guard over the front framebuffer for dirty-tile extraction.
    #[inline]
    pub fn read_front(&self) -> RwLockReadGuard<'_, FrontFramebufferState> {
        self.front.read()
    }

    /// Extracts tile `(tx, ty)` with a `1px` neighbor gutter (clamped on screen borders) into
    /// `scratch`, returning `Some((padded_w, padded_h))` (`<= 256 × 256`).
    ///
    /// Reuses `scratch`'s allocation in steady state (`0` heap allocations per tile after warm-up).
    pub fn extract_padded_tile(
        front: &FrontFramebufferState,
        tx: u32,
        ty: u32,
        scratch: &mut Vec<u8>,
    ) -> Option<(u32, u32)> {
        if front.width == 0 || front.height == 0 || tx >= front.tiles_x || ty >= front.tiles_y {
            return None;
        }
        let ix0 = tx * DESKTOP_TILE_INNER;
        let iy0 = ty * DESKTOP_TILE_INNER;
        let iw = front.width.saturating_sub(ix0).min(DESKTOP_TILE_INNER);
        let ih = front.height.saturating_sub(iy0).min(DESKTOP_TILE_INNER);
        if iw == 0 || ih == 0 {
            return None;
        }
        let pw = iw + DESKTOP_TILE_BORDER * 2;
        let ph = ih + DESKTOP_TILE_BORDER * 2;
        let needed = (pw as usize) * (ph as usize) * 4;
        scratch.clear();
        scratch.resize(needed, 0);

        let src_stride = (front.width as usize) * 4;
        let dst_stride = (pw as usize) * 4;
        let max_x = front.width - 1;
        let max_y = front.height - 1;
        let left_sx = ix0.saturating_sub(1);
        let right_sx = (ix0 + iw).min(max_x);
        let mid_bytes = (iw as usize) * 4;
        let mid_src_x = (ix0 as usize) * 4;

        for py in 0..ph {
            let sy = if py == 0 {
                iy0.saturating_sub(1)
            } else {
                (iy0 + py - 1).min(max_y)
            };
            let src_row_off = (sy as usize) * src_stride;
            let dst_row_off = (py as usize) * dst_stride;

            // Left 1px border
            let ls = src_row_off + (left_sx as usize) * 4;
            scratch[dst_row_off..(dst_row_off + 4)].copy_from_slice(&front.bgra[ls..(ls + 4)]);

            // Interior span (single memcpy)
            let ms = src_row_off + mid_src_x;
            let md = dst_row_off + 4;
            scratch[md..(md + mid_bytes)].copy_from_slice(&front.bgra[ms..(ms + mid_bytes)]);

            // Right 1px border
            let rs = src_row_off + (right_sx as usize) * 4;
            let rd = dst_row_off + 4 + mid_bytes;
            scratch[rd..(rd + 4)].copy_from_slice(&front.bgra[rs..(rs + 4)]);
        }

        Some((pw, ph))
    }

    /// Publishes an updated remote cursor shape and wakes GPUI if visible.
    pub fn set_cursor(&self, cursor: DesktopCursorState) {
        *self.cursor.write() = cursor;
        self.cursor_generation.fetch_add(1, Ordering::AcqRel);
        self.wake_if_visible();
    }

    #[inline]
    pub fn cursor(&self) -> (u64, DesktopCursorState) {
        let generation = self.cursor_generation.load(Ordering::Acquire);
        (generation, self.cursor.read().clone())
    }

    /// Publishes an updated real-time telemetry snapshot (throttled by plugin, e.g. ~2 Hz).
    pub fn update_telemetry(&self, telemetry: DesktopTelemetry) {
        *self.telemetry.write() = telemetry;
        self.telemetry_generation.fetch_add(1, Ordering::AcqRel);
    }

    #[inline]
    pub fn telemetry(&self) -> DesktopTelemetry {
        self.telemetry.read().clone()
    }

    #[inline]
    pub fn telemetry_generation(&self) -> u64 {
        self.telemetry_generation.load(Ordering::Acquire)
    }

    /// Enqueues UTF-8 clipboard text received from the remote desktop (`VNC ServerCutText` /
    /// `RDP CLIPRDR`) and wakes the pane so `DesktopPaneView` can sync it to the OS clipboard
    /// when `DesktopClipboardMode::allows_receive()` permits.
    pub fn push_remote_clipboard(&self, text: String) {
        if text.is_empty() {
            return;
        }
        {
            let mut q = self.remote_clipboard.lock();
            if q.len() >= MAX_REMOTE_CLIPBOARD_QUEUE {
                q.pop_front();
            }
            q.push_back(text);
        }
        // Wake even if hidden? Only when visible to avoid background tab churn; will flush on focus.
        self.wake_if_visible();
    }

    /// Drains the latest pending remote clipboard text (discarding superseded intermediate entries).
    pub fn take_remote_clipboard(&self) -> Option<String> {
        let mut q = self.remote_clipboard.lock();
        let latest = q.pop_back();
        q.clear();
        latest
    }

    /// Returns `true` when remote clipboard text is awaiting OS clipboard synchronization.
    pub fn has_remote_clipboard(&self) -> bool {
        !self.remote_clipboard.lock().is_empty()
    }
}

/// Streams returned by [`DesktopSession::start`]: shared tiled framebuffer + priority control channel.
pub struct DesktopSessionStreams {
    pub framebuffer: Arc<DesktopFramebuffer>,
    pub control_rx: mpsc::UnboundedReceiver<SessionControlEvent>,
}

/// Unified asynchronous graphical remote desktop session implemented by VNC, RDP, and future
/// graphical transport plugins.
///
/// All network I/O, TLS, decompression, codec decode, and pixel conversion run strictly off the
/// GPUI thread on Pawsh's shared `"pawsh-io"` Tokio runtime. Every method on [`DesktopSession`]
/// is non-blocking so calling from GPUI event handlers can never stall a frame.
pub trait DesktopSession: Send + Sync {
    fn session_id(&self) -> SessionId;

    fn target(&self) -> &SessionTarget;

    fn capabilities(&self) -> DesktopCapabilities;

    fn initial_live_settings(&self) -> DesktopLiveSettings;

    /// Spawns the protocol handshake and background I/O/decode worker onto `runtime`, returning
    /// immediately with the shared [`DesktopFramebuffer`] and low-frequency `control_rx`.
    fn start(
        &mut self,
        runtime: &tokio::runtime::Handle,
        initial_viewport: DesktopSize,
    ) -> Result<DesktopSessionStreams, TransportError>;

    /// Enqueues a pointer, wheel, keyboard, Unicode, or special-combo input event (non-blocking).
    fn send_input(&self, event: DesktopInputEvent) -> Result<(), TransportError>;

    /// Requests a dynamic remote desktop resize (VNC `ExtendedDesktopSize` / RDP `DISP`).
    fn request_resize(&self, size: DesktopSize) -> Result<(), TransportError>;

    /// Applies updated [`DesktopLiveSettings`] mid-session (VNC `SetEncodings`/`SetPixelFormat`,
    /// FPS cap, clipboard gating, view-only, etc.).
    fn update_live_settings(&self, settings: DesktopLiveSettings) -> Result<(), TransportError>;

    /// Sends local OS clipboard UTF-8 text to the remote desktop.
    fn send_clipboard_text(&self, text: String) -> Result<(), TransportError>;

    /// Requests an immediate full-screen framebuffer refresh from the remote server.
    fn request_full_refresh(&self) -> Result<(), TransportError>;

    /// Notifies the session when its tab/pane transitions between visible and backgrounded
    /// so protocols can pause server encoding (RDP `SuppressOutputPdu`, VNC `EnableContinuousUpdates(0)`).
    fn set_visible(&self, _visible: bool) {}

    /// Delivers a plugin-defined control message (e.g. interactive auth/TOFU trust response).
    fn send_control(&self, _control: TransportControl) -> Result<(), TransportError> {
        Err(TransportError::Unsupported(
            "control commands are not supported by this desktop session".to_string(),
        ))
    }

    /// Gracefully disconnects and terminates background worker tasks.
    fn close(&self);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_string_redacts_debug_and_display() {
        let secret = SecretString::new("s3cr3t-pass!");
        assert_eq!(secret.expose(), "s3cr3t-pass!");
        assert_eq!(secret.len(), 12);
        assert!(!secret.is_empty());
        assert_eq!(format!("{secret:?}"), "SecretString([REDACTED])");
        assert_eq!(format!("{secret}"), "[REDACTED]");
        assert!(!format!("{secret:?}").contains("s3cr3t"));
    }

    #[test]
    fn dimension_validation_enforces_8k_caps() {
        assert_eq!(validate_desktop_dimensions(0, 100), None);
        assert_eq!(validate_desktop_dimensions(100, 0), None);
        assert_eq!(
            validate_desktop_dimensions(MAX_DESKTOP_WIDTH + 1, 1080),
            None
        );
        assert_eq!(
            validate_desktop_dimensions(1920, MAX_DESKTOP_HEIGHT + 1),
            None
        );
        assert_eq!(
            validate_desktop_dimensions(MAX_DESKTOP_WIDTH, MAX_DESKTOP_HEIGHT),
            Some(MAX_DESKTOP_FRAMEBUFFER_BYTES)
        );
        assert_eq!(
            validate_desktop_dimensions(1920, 1080),
            Some(1920 * 1080 * 4)
        );
    }

    #[test]
    fn pixel_converters_produce_exact_bgra8() {
        let rgba = [0x11, 0x22, 0x33, 0x80, 0xAA, 0xBB, 0xCC, 0xFF];
        let mut bgra = [0u8; 8];
        rgba_to_bgra_slice(&rgba, &mut bgra);
        assert_eq!(bgra, [0x33, 0x22, 0x11, 0x80, 0xCC, 0xBB, 0xAA, 0xFF]);

        let mut inplace = rgba;
        rgba_to_bgra_in_place(&mut inplace);
        assert_eq!(inplace, bgra);

        let rgb24 = [0x10, 0x20, 0x30];
        let mut out24 = [0u8; 4];
        rgb24_to_bgra_slice(&rgb24, &mut out24);
        assert_eq!(out24, [0x30, 0x20, 0x10, 0xFF]);

        // Pure red RGB565 (0xF800) -> BGRA [0, 0, 255, 255]
        let red565 = 0xF800u16.to_le_bytes();
        let mut out565 = [0u8; 4];
        rgb565_to_bgra_slice(&red565, &mut out565);
        assert_eq!(out565, [0x00, 0x00, 0xFF, 0xFF]);
    }

    #[test]
    fn back_buffer_dirty_commit_and_padded_tile_extraction() {
        // 510 x 260 spans 3x2 tiles (254 + 254 + 2, 254 + 6)
        let fb = DesktopFramebuffer::new(510, 260);
        let mut back = DesktopBackBuffer::new(510, 260);
        back.fill_rect(DesktopRect::new(253, 10, 4, 4), [0x10, 0x20, 0x30, 0xFF]);
        let g1 = back.commit_to(&fb);
        assert_eq!(g1, 1);
        assert!(!back.has_dirty());

        // Clear initial full_dirty, then dirty a rect straddling x=254 boundary -> BOTH tx=0 and tx=1 must bump!
        back.fill_rect(DesktopRect::new(253, 20, 2, 2), [0xAA, 0xBB, 0xCC, 0xFF]);
        let g2 = back.commit_to(&fb);
        assert_eq!(g2, 2);

        let front = fb.read_front();
        assert_eq!(front.tiles_x, 3);
        assert_eq!(front.tiles_y, 2);
        assert_eq!(front.tile_generations[0], 2); // tx=0, ty=0
        assert_eq!(front.tile_generations[1], 2); // tx=1, ty=0
        assert_eq!(front.tile_generations[2], 1); // tx=2, ty=0 untouched by g2!

        // Verify tile (1, 0) left 1px gutter equals real pixel at x=253, y=20!
        let mut scratch = Vec::new();
        let (pw, ph) = DesktopFramebuffer::extract_padded_tile(&front, 1, 0, &mut scratch)
            .expect("extract tile (1,0)");
        assert_eq!((pw, ph), (256, 256));
        // py = 20 + 1 (border) = 21, px = 0 (left border -> x = 254 - 1 = 253)
        let off = (21 * (pw as usize)) * 4;
        assert_eq!(&scratch[off..(off + 4)], &[0xAA, 0xBB, 0xCC, 0xFF]);
    }

    #[test]
    fn copy_rect_handles_overlapping_moves_without_corruption() {
        let mut back = DesktopBackBuffer::new(16, 16);
        back.fill_rect(DesktopRect::new(2, 2, 4, 4), [1, 2, 3, 255]);
        back.clear_dirty();
        // Move overlapping down-right by (1, 1)
        back.copy_rect(2, 2, DesktopRect::new(3, 3, 4, 4));
        assert!(back.has_dirty());
        let stride = back.stride_bytes();
        // Bottom-right corner of destination (6, 6) must have [1, 2, 3, 255]
        let off = 6 * stride + 6 * 4;
        assert_eq!(&back.as_slice()[off..(off + 4)], &[1, 2, 3, 255]);
    }

    #[test]
    fn scancode_keysym_and_remote_clipboard_work() {
        assert_eq!(
            key_name_to_xt_scancode("enter"),
            Some(DesktopScancode::normal(0x1C))
        );
        assert_eq!(
            key_name_to_xt_scancode("delete"),
            Some(DesktopScancode::extended(0x53))
        );
        assert_eq!(DesktopScancode::extended(0x53).to_rfb_xt_keycode(), 0x00D3);
        assert_eq!(key_to_x11_keysym("enter", None, false), Some(0xFF0D));
        assert_eq!(key_to_x11_keysym("a", None, true), Some(u32::from(b'A')));
        assert_eq!(
            key_to_x11_keysym("中", Some("中"), false),
            Some(0x0100_4E2D)
        );

        let fb = DesktopFramebuffer::new(64, 64);
        assert!(!fb.has_remote_clipboard());
        fb.push_remote_clipboard("first".to_string());
        fb.push_remote_clipboard("latest".to_string());
        assert!(fb.has_remote_clipboard());
        assert_eq!(fb.take_remote_clipboard().as_deref(), Some("latest"));
        assert!(!fb.has_remote_clipboard());
    }
}
