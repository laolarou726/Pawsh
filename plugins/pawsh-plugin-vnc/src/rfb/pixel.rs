//! Fast RFB `PixelFormat` validation, ColorMap / RGB565 LUTs, and zero-allocation
//! steady-state conversion directly into GPUI 0.3's native straight-alpha **BGRA8** layout.

use crate::rfb::RfbError;

/// RFC 6143 Section 7.4 wire PixelFormat descriptor (16 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RfbPixelFormat {
    pub bits_per_pixel: u8,
    pub depth: u8,
    pub big_endian: bool,
    pub true_color: bool,
    pub red_max: u16,
    pub green_max: u16,
    pub blue_max: u16,
    pub red_shift: u8,
    pub green_shift: u8,
    pub blue_shift: u8,
}

impl Default for RfbPixelFormat {
    fn default() -> Self {
        Self::bgra32_le()
    }
}

impl RfbPixelFormat {
    /// Preferred 32-bit true-color format matching GPUI 0.3 native straight-alpha BGRA8 on LE:
    /// wire bytes `[B, G, R, X]` -> copy directly and OR alpha `0xFF` (0 channel swaps!).
    #[inline]
    pub const fn bgra32_le() -> Self {
        Self {
            bits_per_pixel: 32,
            depth: 24,
            big_endian: false,
            true_color: true,
            red_max: 255,
            green_max: 255,
            blue_max: 255,
            red_shift: 16,
            green_shift: 8,
            blue_shift: 0,
        }
    }

    /// Standard 32-bit RGBA little-endian (`[R, G, B, X]`).
    #[inline]
    pub const fn rgba32_le() -> Self {
        Self {
            bits_per_pixel: 32,
            depth: 24,
            big_endian: false,
            true_color: true,
            red_max: 255,
            green_max: 255,
            blue_max: 255,
            red_shift: 0,
            green_shift: 8,
            blue_shift: 16,
        }
    }

    /// High-color 16-bit RGB565 little-endian (50% wire bandwidth reduction vs 32bpp).
    #[inline]
    pub const fn rgb565_le() -> Self {
        Self {
            bits_per_pixel: 16,
            depth: 16,
            big_endian: false,
            true_color: true,
            red_max: 31,
            green_max: 63,
            blue_max: 31,
            red_shift: 11,
            green_shift: 5,
            blue_shift: 0,
        }
    }

    /// Low-bandwidth 8-bit RGB332 true-color (75% wire bandwidth reduction vs 32bpp).
    #[inline]
    pub const fn rgb332() -> Self {
        Self {
            bits_per_pixel: 8,
            depth: 8,
            big_endian: false,
            true_color: true,
            red_max: 7,
            green_max: 7,
            blue_max: 3,
            red_shift: 5,
            green_shift: 2,
            blue_shift: 0,
        }
    }

    /// Bytes per wire pixel (`1`, `2`, or `4`).
    #[inline]
    pub const fn bytes_per_pixel(&self) -> usize {
        (self.bits_per_pixel / 8) as usize
    }

    /// Returns `true` when Tight encoding transmits 3-byte TPIXELs `[R, G, B]` instead of `bpp`.
    ///
    /// Per TightVNC specification: TPIXEL is 3 bytes iff `depth == 24 && bpp == 32 &&
    /// true_color && red_max == 255 && green_max == 255 && blue_max == 255`.
    #[inline]
    pub const fn uses_tight_tpixel(&self) -> bool {
        self.true_color
            && self.bits_per_pixel == 32
            && self.depth == 24
            && self.red_max == 255
            && self.green_max == 255
            && self.blue_max == 255
    }

    /// Tight TPIXEL byte length (`3` or `bytes_per_pixel()`).
    #[inline]
    pub const fn tight_pixel_bytes(&self) -> usize {
        if self.uses_tight_tpixel() {
            3
        } else {
            self.bytes_per_pixel()
        }
    }

    /// ZRLE/TRLE CPIXEL layout classification per RFC 6143 Section 7.7.5 / 7.7.6.
    #[inline]
    pub const fn cpixel_mode(&self) -> CpixelMode {
        if !self.true_color || self.bits_per_pixel != 32 || self.depth > 24 {
            return CpixelMode::Full;
        }
        let mask = ((self.red_max as u32) << self.red_shift)
            | ((self.green_max as u32) << self.green_shift)
            | ((self.blue_max as u32) << self.blue_shift);
        if (mask & 0xFF00_0000) == 0 {
            CpixelMode::Low24
        } else if mask.trailing_zeros() >= 8 {
            CpixelMode::High24
        } else {
            CpixelMode::Full
        }
    }

    /// ZRLE/TRLE CPIXEL byte length (`3` or `bytes_per_pixel()`).
    #[inline]
    pub const fn cpixel_bytes(&self) -> usize {
        match self.cpixel_mode() {
            CpixelMode::Low24 | CpixelMode::High24 => 3,
            CpixelMode::Full => self.bytes_per_pixel(),
        }
    }

    /// Returns `true` when wire pixels are already in `[B, G, R, X]` order on little-endian.
    #[inline]
    pub const fn is_native_bgra32_le(&self) -> bool {
        self.true_color
            && self.bits_per_pixel == 32
            && !self.big_endian
            && self.red_max == 255
            && self.green_max == 255
            && self.blue_max == 255
            && self.red_shift == 16
            && self.green_shift == 8
            && self.blue_shift == 0
    }

    /// Returns `true` when wire pixels are `[R, G, B, X]` on little-endian.
    #[inline]
    pub const fn is_rgba32_le(&self) -> bool {
        self.true_color
            && self.bits_per_pixel == 32
            && !self.big_endian
            && self.red_max == 255
            && self.green_max == 255
            && self.blue_max == 255
            && self.red_shift == 0
            && self.green_shift == 8
            && self.blue_shift == 16
    }

    /// Validates wire pixel format invariants.
    pub fn validate(&self) -> Result<(), RfbError> {
        if !matches!(self.bits_per_pixel, 8 | 16 | 32) {
            return Err(RfbError::InvalidPixelFormat(format!(
                "unsupported bits_per_pixel {}",
                self.bits_per_pixel
            )));
        }
        if self.depth == 0 || self.depth > self.bits_per_pixel {
            return Err(RfbError::InvalidPixelFormat(format!(
                "invalid depth {} for {}bpp",
                self.depth, self.bits_per_pixel
            )));
        }
        if self.true_color {
            for (name, max, shift) in [
                ("red", self.red_max, self.red_shift),
                ("green", self.green_max, self.green_shift),
                ("blue", self.blue_max, self.blue_shift),
            ] {
                if max == 0 || shift >= self.bits_per_pixel {
                    return Err(RfbError::InvalidPixelFormat(format!(
                        "invalid {name} channel max={max} shift={shift} for {}bpp",
                        self.bits_per_pixel
                    )));
                }
            }
        }
        Ok(())
    }

    /// Encodes to exact 16-byte RFB wire format.
    pub const fn to_wire_bytes(self) -> [u8; 16] {
        let r = self.red_max.to_be_bytes();
        let g = self.green_max.to_be_bytes();
        let b = self.blue_max.to_be_bytes();
        [
            self.bits_per_pixel,
            self.depth,
            self.big_endian as u8,
            self.true_color as u8,
            r[0],
            r[1],
            g[0],
            g[1],
            b[0],
            b[1],
            self.red_shift,
            self.green_shift,
            self.blue_shift,
            0,
            0,
            0,
        ]
    }

    /// Parses and validates a 16-byte RFB wire `PixelFormat`.
    pub fn from_wire_bytes(raw: [u8; 16]) -> Result<Self, RfbError> {
        let pf = Self {
            bits_per_pixel: raw[0],
            depth: raw[1],
            big_endian: raw[2] != 0,
            true_color: raw[3] != 0,
            red_max: u16::from_be_bytes([raw[4], raw[5]]),
            green_max: u16::from_be_bytes([raw[6], raw[7]]),
            blue_max: u16::from_be_bytes([raw[8], raw[9]]),
            red_shift: raw[10],
            green_shift: raw[11],
            blue_shift: raw[12],
        };
        pf.validate()?;
        Ok(pf)
    }
}

/// ZRLE/TRLE CPIXEL packing mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpixelMode {
    /// Fits in least-significant 24 bits (3 bytes per pixel).
    Low24,
    /// Fits in most-significant 24 bits (3 bytes per pixel).
    High24,
    /// Full `bytes_per_pixel()` per pixel.
    Full,
}

/// Reusable zero-alloc pixel converter translating wire pixels to GPUI-native BGRA8 (`u32` LE).
///
/// Builds L1/L2 lookup tables lazily whenever `PixelFormat` or `ColorMap` changes so 16-bit
/// (`RGB565`) and 8-bit (`RGB332` / indexed color map) decoding execute as single-instruction
/// table lookups in the steady state.
pub struct PixelConverter {
    format: RfbPixelFormat,
    /// 256-entry BGRA8 lookup table used for 8bpp true-color and indexed `SetColourMapEntries`.
    lut8: [u32; 256],
    /// Optional lazily populated 65536-entry BGRA8 lookup table (`256 KiB`) for 16bpp modes.
    lut16: Option<Vec<u32>>,
}

impl Default for PixelConverter {
    fn default() -> Self {
        Self::new(RfbPixelFormat::bgra32_le())
    }
}

impl PixelConverter {
    pub fn new(format: RfbPixelFormat) -> Self {
        let mut conv = Self {
            format,
            lut8: [0xFF00_0000; 256],
            lut16: None,
        };
        conv.rebuild_luts();
        conv
    }

    #[inline]
    pub const fn format(&self) -> &RfbPixelFormat {
        &self.format
    }

    /// Switches active wire `PixelFormat` and refreshes LUTs (only allocates `lut16` on 16bpp).
    pub fn set_format(&mut self, format: RfbPixelFormat) {
        if self.format == format {
            return;
        }
        self.format = format;
        self.rebuild_luts();
    }

    /// Applies RFB `SetColourMapEntries` (server message 1) into `lut8`.
    pub fn update_color_map(&mut self, first_color: u16, entries: &[(u16, u16, u16)]) {
        for (i, &(r16, g16, b16)) in entries.iter().enumerate() {
            let idx = usize::from(first_color).saturating_add(i);
            if idx >= 256 {
                break;
            }
            let r = (r16 >> 8) as u8;
            let g = (g16 >> 8) as u8;
            let b = (b16 >> 8) as u8;
            self.lut8[idx] = pack_bgra_u32(b, g, r);
        }
    }

    fn rebuild_luts(&mut self) {
        if self.format.bits_per_pixel == 8 && self.format.true_color {
            for i in 0..256u32 {
                self.lut8[i as usize] = self.decode_true_color_u32(i);
            }
        }
        if self.format.bits_per_pixel == 16 && self.format.true_color {
            let mut table = self
                .lut16
                .take()
                .unwrap_or_else(|| vec![0xFF00_0000u32; 65_536]);
            table.resize(65_536, 0xFF00_0000u32);
            for raw in 0..65_536u32 {
                let raw_u16 = u16::try_from(raw).unwrap_or(0);
                let pixel_val = if self.format.big_endian {
                    u32::from(u16::from_be_bytes(raw_u16.to_ne_bytes()))
                } else {
                    u32::from(u16::from_le_bytes(raw_u16.to_ne_bytes()))
                };
                table[raw as usize] = self.decode_true_color_u32(pixel_val);
            }
            self.lut16 = Some(table);
        } else {
            self.lut16 = None;
        }
    }

    #[inline]
    fn decode_true_color_u32(&self, raw: u32) -> u32 {
        let r = scale_channel(
            (raw >> self.format.red_shift) & u32::from(self.format.red_max),
            self.format.red_max,
        );
        let g = scale_channel(
            (raw >> self.format.green_shift) & u32::from(self.format.green_max),
            self.format.green_max,
        );
        let b = scale_channel(
            (raw >> self.format.blue_shift) & u32::from(self.format.blue_max),
            self.format.blue_max,
        );
        pack_bgra_u32(b, g, r)
    }

    /// Decodes a single wire pixel (`bpp` bytes) to straight-alpha `[B, G, R, 0xFF]`.
    #[inline]
    pub fn decode_pixel(&self, src: &[u8]) -> [u8; 4] {
        match self.format.bits_per_pixel {
            32 if src.len() >= 4 => {
                if self.format.is_native_bgra32_le() {
                    [src[0], src[1], src[2], 0xFF]
                } else if self.format.is_rgba32_le() {
                    [src[2], src[1], src[0], 0xFF]
                } else {
                    let raw = if self.format.big_endian {
                        u32::from_be_bytes([src[0], src[1], src[2], src[3]])
                    } else {
                        u32::from_le_bytes([src[0], src[1], src[2], src[3]])
                    };
                    self.decode_true_color_u32(raw).to_ne_bytes()
                }
            }
            16 if src.len() >= 2 => {
                if let Some(ref lut) = self.lut16 {
                    let idx = usize::from(u16::from_ne_bytes([src[0], src[1]]));
                    lut[idx].to_ne_bytes()
                } else {
                    let raw = if self.format.big_endian {
                        u32::from(u16::from_be_bytes([src[0], src[1]]))
                    } else {
                        u32::from(u16::from_le_bytes([src[0], src[1]]))
                    };
                    self.decode_true_color_u32(raw).to_ne_bytes()
                }
            }
            8 if !src.is_empty() => self.lut8[usize::from(src[0])].to_ne_bytes(),
            _ => [0, 0, 0, 0xFF],
        }
    }

    /// Decodes a single Tight TPIXEL (`3` bytes `[R, G, B]` when `uses_tight_tpixel()`, else `bpp`).
    #[inline]
    pub fn decode_tpixel(&self, src: &[u8]) -> [u8; 4] {
        if self.format.uses_tight_tpixel() && src.len() >= 3 {
            // Tight TPIXEL wire order is always [R, G, B] -> GPUI BGRA8 is [B, G, R, 0xFF].
            [src[2], src[1], src[0], 0xFF]
        } else {
            self.decode_pixel(src)
        }
    }

    /// Decodes a single ZRLE/TRLE CPIXEL (`3` bytes when `Low24`/`High24`, else `bpp`).
    #[inline]
    pub fn decode_cpixel(&self, src: &[u8]) -> [u8; 4] {
        match self.format.cpixel_mode() {
            CpixelMode::Low24 if src.len() >= 3 => {
                if self.format.is_native_bgra32_le() {
                    // LE Low24 = bytes [0, 1, 2] of 32-bit pixel = [B, G, R]!
                    [src[0], src[1], src[2], 0xFF]
                } else if self.format.is_rgba32_le() {
                    [src[2], src[1], src[0], 0xFF]
                } else {
                    let raw = if self.format.big_endian {
                        (u32::from(src[0]) << 16) | (u32::from(src[1]) << 8) | u32::from(src[2])
                    } else {
                        u32::from(src[0]) | (u32::from(src[1]) << 8) | (u32::from(src[2]) << 16)
                    };
                    self.decode_true_color_u32(raw).to_ne_bytes()
                }
            }
            CpixelMode::High24 if src.len() >= 3 => {
                let raw = if self.format.big_endian {
                    (u32::from(src[0]) << 24) | (u32::from(src[1]) << 16) | (u32::from(src[2]) << 8)
                } else {
                    (u32::from(src[0]) << 8) | (u32::from(src[1]) << 16) | (u32::from(src[2]) << 24)
                };
                self.decode_true_color_u32(raw).to_ne_bytes()
            }
            _ => self.decode_pixel(src),
        }
    }

    /// Converts a contiguous slice of `pixel_count` wire pixels into `dst_bgra` (`pixel_count * 4` bytes)
    /// with **zero heap allocations**.
    pub fn convert_pixels_to_bgra(&self, src: &[u8], dst_bgra: &mut [u8]) {
        let bpp = self.format.bytes_per_pixel();
        if bpp == 0 {
            return;
        }
        let pixel_count = (src.len() / bpp).min(dst_bgra.len() / 4);
        if pixel_count == 0 {
            return;
        }

        if self.format.is_native_bgra32_le() {
            let byte_len = pixel_count * 4;
            dst_bgra[..byte_len].copy_from_slice(&src[..byte_len]);
            force_opaque_alpha_bgra_in_place(&mut dst_bgra[..byte_len]);
            return;
        }

        if self.format.is_rgba32_le() {
            let src_chunks = src[..pixel_count * 4].as_chunks::<4>().0;
            let dst_chunks = dst_bgra[..pixel_count * 4].as_chunks_mut::<4>().0;
            for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 0xFF;
            }
            return;
        }

        match self.format.bits_per_pixel {
            32 => {
                let src_chunks = src[..pixel_count * 4].as_chunks::<4>().0;
                let dst_chunks = dst_bgra[..pixel_count * 4].as_chunks_mut::<4>().0;
                for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
                    let raw = if self.format.big_endian {
                        u32::from_be_bytes(*s)
                    } else {
                        u32::from_le_bytes(*s)
                    };
                    d.copy_from_slice(&self.decode_true_color_u32(raw).to_ne_bytes());
                }
            }
            16 => {
                let src_chunks = src[..pixel_count * 2].as_chunks::<2>().0;
                let dst_chunks = dst_bgra[..pixel_count * 4].as_chunks_mut::<4>().0;
                if let Some(ref lut) = self.lut16 {
                    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
                        let idx = usize::from(u16::from_ne_bytes(*s));
                        d.copy_from_slice(&lut[idx].to_ne_bytes());
                    }
                } else {
                    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
                        let raw = if self.format.big_endian {
                            u32::from(u16::from_be_bytes(*s))
                        } else {
                            u32::from(u16::from_le_bytes(*s))
                        };
                        d.copy_from_slice(&self.decode_true_color_u32(raw).to_ne_bytes());
                    }
                }
            }
            8 => {
                let dst_chunks = dst_bgra[..pixel_count * 4].as_chunks_mut::<4>().0;
                for (&s, d) in src[..pixel_count].iter().zip(dst_chunks.iter_mut()) {
                    d.copy_from_slice(&self.lut8[usize::from(s)].to_ne_bytes());
                }
            }
            _ => {}
        }
    }

    /// Blits a wire-encoded raw rectangle `(x, y, w, h)` directly into a BGRA8 framebuffer
    /// (`fb_bgra`, stride = `fb_width * 4`) with **zero heap allocations**.
    #[allow(
        clippy::too_many_arguments,
        reason = "hot-path zero-alloc rectangle blit requires geometry, source slice, and destination framebuffer"
    )]
    pub fn blit_raw_rect_to_fb(
        &self,
        src_wire: &[u8],
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        fb_width: usize,
        fb_bgra: &mut [u8],
    ) {
        let bpp = self.format.bytes_per_pixel();
        let rw = usize::from(w);
        let rh = usize::from(h);
        if rw == 0 || rh == 0 || bpp == 0 {
            return;
        }
        let src_row_bytes = rw * bpp;
        let dst_row_bytes = rw * 4;
        let fb_stride = fb_width * 4;
        let dst_x_off = usize::from(x) * 4;

        // Fast whole-buffer path when rect spans the full width starting at x = 0.
        if x == 0 && rw == fb_width {
            let dst_start = usize::from(y) * fb_stride;
            let total_dst = rh * fb_stride;
            let total_src = rh * src_row_bytes;
            if dst_start + total_dst <= fb_bgra.len() && total_src <= src_wire.len() {
                self.convert_pixels_to_bgra(
                    &src_wire[..total_src],
                    &mut fb_bgra[dst_start..dst_start + total_dst],
                );
                return;
            }
        }

        for row in 0..rh {
            let src_start = row * src_row_bytes;
            let dst_start = (usize::from(y) + row) * fb_stride + dst_x_off;
            if src_start + src_row_bytes > src_wire.len()
                || dst_start + dst_row_bytes > fb_bgra.len()
            {
                break;
            }
            self.convert_pixels_to_bgra(
                &src_wire[src_start..src_start + src_row_bytes],
                &mut fb_bgra[dst_start..dst_start + dst_row_bytes],
            );
        }
    }
}

/// Sets the alpha byte (index 3 of each BGRA8 pixel) to `0xFF` in-place using 64-bit word ops
/// so LLVM auto-vectorizes across SSE2/AVX2/NEON.
#[inline]
pub fn force_opaque_alpha_bgra_in_place(bgra: &mut [u8]) {
    #[cfg(target_endian = "little")]
    const ALPHA_MASK_U64: u64 = 0xFF00_0000_FF00_0000;
    #[cfg(target_endian = "big")]
    const ALPHA_MASK_U64: u64 = 0x0000_00FF_0000_00FF;

    let (chunks8, rem) = bgra.as_chunks_mut::<8>();
    for chunk in chunks8 {
        let word = u64::from_ne_bytes(*chunk);
        chunk.copy_from_slice(&(word | ALPHA_MASK_U64).to_ne_bytes());
    }
    for px in rem.as_chunks_mut::<4>().0 {
        px[3] = 0xFF;
    }
}

/// Scales an integer channel value `v` in `0..=max` cleanly to `0..=255`.
#[inline]
#[allow(
    clippy::cast_possible_truncation,
    reason = "channel value `v` is masked by `max` so scaled output is strictly in 0..=255"
)]
const fn scale_channel(v: u32, max: u16) -> u8 {
    if max == 255 {
        v as u8
    } else if max == 0 {
        0
    } else {
        ((v * 255 + (max as u32) / 2) / (max as u32)) as u8
    }
}

/// Packs straight-alpha BGRA8 bytes `[b, g, r, 0xFF]` into a native-endian `u32`.
#[inline]
pub const fn pack_bgra_u32(b: u8, g: u8, r: u8) -> u32 {
    u32::from_ne_bytes([b, g, r, 0xFF])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_format_wire_roundtrip_and_validation() {
        for pf in [
            RfbPixelFormat::bgra32_le(),
            RfbPixelFormat::rgba32_le(),
            RfbPixelFormat::rgb565_le(),
            RfbPixelFormat::rgb332(),
        ] {
            let wire = pf.to_wire_bytes();
            let decoded = RfbPixelFormat::from_wire_bytes(wire).unwrap();
            assert_eq!(decoded, pf);
        }
        assert!(RfbPixelFormat::bgra32_le().uses_tight_tpixel());
        assert_eq!(RfbPixelFormat::bgra32_le().cpixel_mode(), CpixelMode::Low24);
        assert_eq!(RfbPixelFormat::bgra32_le().cpixel_bytes(), 3);
        assert!(!RfbPixelFormat::rgb565_le().uses_tight_tpixel());
    }

    #[test]
    fn converts_32bit_16bit_8bit_and_colormap_accurately() {
        // 32-bit BGRA LE: sets alpha to 0xFF without swapping channels.
        let conv32 = PixelConverter::new(RfbPixelFormat::bgra32_le());
        let src = [0x11, 0x22, 0x33, 0x00, 0xAA, 0xBB, 0xCC, 0x00];
        let mut dst = [0u8; 8];
        conv32.convert_pixels_to_bgra(&src, &mut dst);
        assert_eq!(dst, [0x11, 0x22, 0x33, 0xFF, 0xAA, 0xBB, 0xCC, 0xFF]);

        // 32-bit RGBA LE: swaps R and B into BGRA8.
        let conv_rgba = PixelConverter::new(RfbPixelFormat::rgba32_le());
        let mut dst_rgba = [0u8; 4];
        conv_rgba.convert_pixels_to_bgra(&[0xFF, 0x80, 0x10, 0x00], &mut dst_rgba);
        assert_eq!(dst_rgba, [0x10, 0x80, 0xFF, 0xFF]);

        // 16-bit RGB565 LE: pure red (0xF800) -> [B=0, G=0, R=255, A=255].
        let conv16 = PixelConverter::new(RfbPixelFormat::rgb565_le());
        let mut dst16 = [0u8; 4];
        conv16.convert_pixels_to_bgra(&0xF800u16.to_le_bytes(), &mut dst16);
        assert_eq!(dst16, [0x00, 0x00, 0xFF, 0xFF]);

        // 8-bit RGB332: pure white (0xFF) -> [255, 255, 255, 255].
        let conv8 = PixelConverter::new(RfbPixelFormat::rgb332());
        let mut dst8 = [0u8; 4];
        conv8.convert_pixels_to_bgra(&[0xFF], &mut dst8);
        assert_eq!(dst8, [0xFF, 0xFF, 0xFF, 0xFF]);

        // Indexed 8-bit color map.
        let mut conv_cm = PixelConverter::new(RfbPixelFormat {
            bits_per_pixel: 8,
            depth: 8,
            big_endian: false,
            true_color: false,
            red_max: 0,
            green_max: 0,
            blue_max: 0,
            red_shift: 0,
            green_shift: 0,
            blue_shift: 0,
        });
        conv_cm.update_color_map(7, &[(0x1200, 0x3400, 0x5600)]);
        assert_eq!(conv_cm.decode_pixel(&[7]), [0x56, 0x34, 0x12, 0xFF]);
    }
}
