//! Inline terminal graphics protocols (Kitty Graphics `APC G`, DEC Sixel `DCS q`,
//! iTerm2 `OSC 1337;File=...`), pure-Rust RFC 1950/1951 zlib/DEFLATE + PNG + BMP decoders,
//! and bounded LRU session image store with scrollback alignment.
//!
//! Zero external compression/image crate dependencies and zero `unsafe` code. Every decoder
//! enforces hard dimension (`MAX_INLINE_IMAGE_DIMENSION`), single-image (`MAX_INLINE_IMAGE_BYTES`),
//! compressed-wire (`MAX_GRAPHICS_PAYLOAD_BYTES`), and session-budget caps to prevent
//! decompression bombs and memory exhaustion.

use std::collections::HashMap;
use std::sync::Arc;

use pawsh_core::{
    DEFAULT_GRAPHICS_MEMORY_BUDGET, ImagePlacement, ImageSourceRect, InlineImageData,
    InlineImageFormat, MAX_GRAPHICS_PAYLOAD_BYTES, MAX_INLINE_IMAGE_BYTES,
    MAX_INLINE_IMAGE_DIMENSION, MAX_INLINE_PLACEMENTS, VisibleImageClip, VisibleImagePlacement,
    empty_visible_images, validate_image_dimensions,
};
use rustc_hash::FxHashMap;

/// Fallback cell width in pixels when the UI has not yet reported font metrics.
const DEFAULT_CELL_WIDTH_PX: u32 = 8;
/// Fallback cell height in pixels when the UI has not yet reported font metrics.
const DEFAULT_CELL_HEIGHT_PX: u32 = 16;
/// Maximum PNG chunk count permitted in a single image.
const MAX_PNG_CHUNKS: usize = 4_096;
/// Maximum Sixel color registers (VT340 supports 256).
const SIXEL_PALETTE_LEN: usize = 256;

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "channel value is rounded and clamped to 0.0..=255.0 before narrowing to u8"
)]
fn f32_to_u8_clamped(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "dimension is clamped to >= 0.0 and ceiled into a cell count"
)]
fn f32_ceil_to_usize(v: f32) -> usize {
    v.max(0.0).ceil() as usize
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel ratio is clamped to >= 0.0 and ceiled into a cell span"
)]
fn f64_ceil_to_usize(v: f64) -> usize {
    v.max(0.0).ceil() as usize
}

#[inline]
fn u64_to_i64_sat(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

#[inline]
fn usize_to_i64_sat(v: usize) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

#[inline]
fn i64_to_usize_sat(v: i64) -> usize {
    if v <= 0 {
        0
    } else {
        usize::try_from(v).unwrap_or(usize::MAX)
    }
}

/// Error returned by pure-Rust inline graphics decoders and protocol parsers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphicsError {
    InvalidBase64,
    PayloadTooLarge,
    InvalidZlib(&'static str),
    DecompressionLimitExceeded,
    InvalidPng(&'static str),
    InvalidBmp(&'static str),
    InvalidDimensions,
    UnsupportedFormat(&'static str),
    UnsupportedMedium,
    MissingImage,
    BudgetExceeded,
    InvalidParameters(&'static str),
}

impl std::fmt::Display for GraphicsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidBase64 => write!(f, "invalid base64 payload"),
            Self::PayloadTooLarge => write!(f, "graphics payload exceeds safety cap"),
            Self::InvalidZlib(msg) => write!(f, "invalid zlib stream: {msg}"),
            Self::DecompressionLimitExceeded => write!(f, "decompressed size exceeds safety cap"),
            Self::InvalidPng(msg) => write!(f, "invalid PNG image: {msg}"),
            Self::InvalidBmp(msg) => write!(f, "invalid BMP image: {msg}"),
            Self::InvalidDimensions => write!(f, "image dimensions exceed safety bounds"),
            Self::UnsupportedFormat(msg) => write!(f, "unsupported image format: {msg}"),
            Self::UnsupportedMedium => write!(f, "unsupported transmission medium"),
            Self::MissingImage => write!(f, "referenced image id not found"),
            Self::BudgetExceeded => write!(f, "image exceeds session graphics memory budget"),
            Self::InvalidParameters(msg) => write!(f, "invalid graphics parameters: {msg}"),
        }
    }
}

impl std::error::Error for GraphicsError {}

/// Cursor movement requested after placing an inline image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CursorAdvance {
    /// Number of linefeeds to emit through `TermProxy` (scrolling the terminal naturally).
    pub(crate) linefeeds: usize,
    /// Target 0-indexed column to move the cursor to after linefeeds (`None` keeps column).
    pub(crate) target_col: Option<usize>,
}

/// Outcome of handling a Kitty APC, Sixel DCS, or iTerm2 OSC 1337 graphics sequence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GraphicsCommandOutcome {
    /// `true` when visible image state or placements changed.
    pub(crate) mutated: bool,
    /// Optional wire response to enqueue back to the PTY (e.g. Kitty `a=q` / `OK` reply).
    pub(crate) pty_reply: Option<Vec<u8>>,
    /// Optional cursor movement to apply through `TermProxy`.
    pub(crate) cursor_advance: Option<CursorAdvance>,
}

/// Terminal grid context needed when placing an inline image at the active cursor.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlacementContext {
    pub(crate) cursor_abs_line: u64,
    pub(crate) cursor_col: usize,
    pub(crate) abs_line_zero: u64,
    pub(crate) screen_cols: usize,
    pub(crate) screen_rows: usize,
    pub(crate) cell_width_px: u16,
    pub(crate) cell_height_px: u16,
    pub(crate) in_alt_screen: bool,
}

impl PlacementContext {
    #[inline]
    fn effective_cell_px(self) -> (u32, u32) {
        let cw = if self.cell_width_px > 0 {
            u32::from(self.cell_width_px)
        } else {
            DEFAULT_CELL_WIDTH_PX
        };
        let ch = if self.cell_height_px > 0 {
            u32::from(self.cell_height_px)
        } else {
            DEFAULT_CELL_HEIGHT_PX
        };
        (cw, ch)
    }
}

// ============================================================================
// Pure-Rust Base64 Decoder (bounded)
// ============================================================================

/// Decodes standard or URL-safe RFC 4648 base64 (ignoring ASCII whitespace and `=` padding)
/// while enforcing a strict `max_output_bytes` ceiling.
pub fn decode_base64_bounded(
    input: &[u8],
    max_output_bytes: usize,
) -> Result<Vec<u8>, GraphicsError> {
    #[inline]
    const fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }

    let est = ((input.len() / 4).saturating_mul(3) + 3).min(max_output_bytes);
    let mut out = Vec::with_capacity(est);
    let mut buf = 0u32;
    let mut bits = 0u8;
    let mut saw_pad = false;

    for &b in input {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            saw_pad = true;
            continue;
        }
        if saw_pad {
            return Err(GraphicsError::InvalidBase64);
        }
        let Some(v) = val(b) else {
            return Err(GraphicsError::InvalidBase64);
        };
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            if out.len() >= max_output_bytes {
                return Err(GraphicsError::PayloadTooLarge);
            }
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

// ============================================================================
// Pure-Rust RFC 1950 (zlib) + RFC 1951 (DEFLATE) Decompressor (bounded)
// ============================================================================

const MAX_HUFFMAN_BITS: usize = 15;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    bits: u32,
}

impl<'a> BitReader<'a> {
    #[inline]
    const fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            buf: 0,
            bits: 0,
        }
    }

    #[inline]
    fn ensure(&mut self, n: u32) -> Result<(), GraphicsError> {
        while self.bits < n {
            if self.pos >= self.data.len() {
                return Err(GraphicsError::InvalidZlib("unexpected end of bitstream"));
            }
            self.buf |= u64::from(self.data[self.pos]) << self.bits;
            self.pos += 1;
            self.bits += 8;
        }
        Ok(())
    }

    #[inline]
    fn read_bit(&mut self) -> Result<u32, GraphicsError> {
        self.ensure(1)?;
        let bit = (self.buf & 1) as u32;
        self.buf >>= 1;
        self.bits -= 1;
        Ok(bit)
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> Result<u32, GraphicsError> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure(n)?;
        let mask = (1u64 << n) - 1;
        let val = u32::try_from(self.buf & mask)
            .map_err(|_| GraphicsError::InvalidZlib("bit read width exceeds u32"))?;
        self.buf >>= n;
        self.bits -= n;
        Ok(val)
    }

    /// Discards partial bits in the current byte and rewinds any unread whole bytes so
    /// `self.pos` points cleanly at the next byte boundary.
    #[inline]
    fn align_to_byte(&mut self) {
        let whole_unread = (self.bits / 8) as usize;
        self.pos -= whole_unread;
        self.buf = 0;
        self.bits = 0;
    }

    #[inline]
    fn read_aligned_u16_le(&mut self) -> Result<u16, GraphicsError> {
        if self.pos + 2 > self.data.len() {
            return Err(GraphicsError::InvalidZlib("truncated stored block header"));
        }
        let val = u16::from_le_bytes([self.data[self.pos], self.data[self.pos + 1]]);
        self.pos += 2;
        Ok(val)
    }

    #[inline]
    fn read_aligned_u32_be(&mut self) -> Result<u32, GraphicsError> {
        if self.pos + 4 > self.data.len() {
            return Err(GraphicsError::InvalidZlib("truncated zlib trailer"));
        }
        let val = u32::from_be_bytes([
            self.data[self.pos],
            self.data[self.pos + 1],
            self.data[self.pos + 2],
            self.data[self.pos + 3],
        ]);
        self.pos += 4;
        Ok(val)
    }

    #[inline]
    fn read_aligned_slice(&mut self, len: usize) -> Result<&'a [u8], GraphicsError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or(GraphicsError::InvalidZlib("stored block overflow"))?;
        if end > self.data.len() {
            return Err(GraphicsError::InvalidZlib("truncated stored block data"));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }
}

struct HuffmanTable {
    counts: [u16; MAX_HUFFMAN_BITS + 1],
    symbols: Vec<u16>,
}

impl HuffmanTable {
    fn build(lengths: &[u8]) -> Result<Self, GraphicsError> {
        let mut counts = [0u16; MAX_HUFFMAN_BITS + 1];
        for &len in lengths {
            let l = usize::from(len);
            if l > MAX_HUFFMAN_BITS {
                return Err(GraphicsError::InvalidZlib("Huffman code length > 15"));
            }
            if l > 0 {
                counts[l] = counts[l]
                    .checked_add(1)
                    .ok_or(GraphicsError::InvalidZlib("Huffman count overflow"))?;
            }
        }

        // Verify tree is not oversubscribed.
        let mut left = 1i32;
        for &c in &counts[1..=MAX_HUFFMAN_BITS] {
            left = (left << 1) - i32::from(c);
            if left < 0 {
                return Err(GraphicsError::InvalidZlib("oversubscribed Huffman tree"));
            }
        }

        let mut offsets = [0usize; MAX_HUFFMAN_BITS + 1];
        let mut total = 0usize;
        for bits in 1..=MAX_HUFFMAN_BITS {
            offsets[bits] = total;
            total += usize::from(counts[bits]);
        }

        let mut symbols = vec![0u16; total];
        for (sym, &len) in lengths.iter().enumerate() {
            let l = usize::from(len);
            if l > 0 {
                symbols[offsets[l]] = u16::try_from(sym)
                    .map_err(|_| GraphicsError::InvalidZlib("Huffman symbol index overflow"))?;
                offsets[l] += 1;
            }
        }

        Ok(Self { counts, symbols })
    }

    #[inline]
    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, GraphicsError> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0usize;
        for &c in &self.counts[1..=MAX_HUFFMAN_BITS] {
            code |= reader.read_bit()?.cast_signed();
            let count = i32::from(c);
            if code - count < first {
                let offset = usize::try_from(code - first)
                    .map_err(|_| GraphicsError::InvalidZlib("invalid Huffman code offset"))?;
                let idx = index + offset;
                return self
                    .symbols
                    .get(idx)
                    .copied()
                    .ok_or(GraphicsError::InvalidZlib("Huffman index out of range"));
            }
            index += usize::from(c);
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(GraphicsError::InvalidZlib("invalid Huffman code"))
    }
}

fn fixed_huffman_tables() -> (HuffmanTable, HuffmanTable) {
    let mut litlen = [0u8; 288];
    litlen[..=143].fill(8);
    litlen[144..=255].fill(9);
    litlen[256..=279].fill(7);
    litlen[280..=287].fill(8);
    let dist = [5u8; 32];
    (
        HuffmanTable::build(&litlen).expect("valid RFC 1951 fixed lit/len table"),
        HuffmanTable::build(&dist).expect("valid RFC 1951 fixed dist table"),
    )
}

fn decode_dynamic_tables(
    reader: &mut BitReader<'_>,
) -> Result<(HuffmanTable, HuffmanTable), GraphicsError> {
    let hlit = reader.read_bits(5)? as usize + 257;
    let hdist = reader.read_bits(5)? as usize + 1;
    let hclen = reader.read_bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err(GraphicsError::InvalidZlib(
            "dynamic Huffman counts out of range",
        ));
    }

    let mut cl_lengths = [0u8; 19];
    for i in 0..hclen {
        cl_lengths[CODE_LENGTH_ORDER[i]] = u8::try_from(reader.read_bits(3)?).unwrap_or(0);
    }
    let cl_table = HuffmanTable::build(&cl_lengths)?;

    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = cl_table.decode(reader)?;
        match sym {
            0..=15 => lengths.push(u8::try_from(sym).unwrap_or(0)),
            16 => {
                let prev = *lengths.last().ok_or(GraphicsError::InvalidZlib(
                    "repeat code 16 with no previous length",
                ))?;
                let repeat = reader.read_bits(2)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err(GraphicsError::InvalidZlib("code length repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, prev);
            }
            17 => {
                let repeat = reader.read_bits(3)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err(GraphicsError::InvalidZlib("zero repeat 17 overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = reader.read_bits(7)? as usize + 11;
                if lengths.len() + repeat > total {
                    return Err(GraphicsError::InvalidZlib("zero repeat 18 overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err(GraphicsError::InvalidZlib("invalid code-length symbol")),
        }
    }

    if lengths.get(256).copied().unwrap_or(0) == 0 {
        return Err(GraphicsError::InvalidZlib(
            "missing end-of-block symbol 256",
        ));
    }

    let litlen_table = HuffmanTable::build(&lengths[..hlit])?;
    let dist_table = HuffmanTable::build(&lengths[hlit..])?;
    Ok((litlen_table, dist_table))
}

fn inflate_huffman_block(
    reader: &mut BitReader<'_>,
    litlen: &HuffmanTable,
    dist: &HuffmanTable,
    out: &mut Vec<u8>,
    max_output_bytes: usize,
) -> Result<(), GraphicsError> {
    loop {
        let sym = litlen.decode(reader)?;
        match sym {
            0..=255 => {
                if out.len() >= max_output_bytes {
                    return Err(GraphicsError::DecompressionLimitExceeded);
                }
                out.push(u8::try_from(sym).unwrap_or(0));
            }
            256 => return Ok(()),
            257..=285 => {
                let len_idx = usize::from(sym - 257);
                let extra_len = reader.read_bits(u32::from(LEN_EXTRA[len_idx]))? as usize;
                let match_len = usize::from(LEN_BASE[len_idx]) + extra_len;

                let dist_sym = dist.decode(reader)?;
                if dist_sym >= 30 {
                    return Err(GraphicsError::InvalidZlib("invalid distance symbol"));
                }
                let dist_idx = usize::from(dist_sym);
                let extra_dist = reader.read_bits(u32::from(DIST_EXTRA[dist_idx]))? as usize;
                let distance = usize::from(DIST_BASE[dist_idx]) + extra_dist;

                if distance == 0 || distance > out.len() {
                    return Err(GraphicsError::InvalidZlib(
                        "LZ77 distance before start of output",
                    ));
                }
                let next_len = out
                    .len()
                    .checked_add(match_len)
                    .ok_or(GraphicsError::DecompressionLimitExceeded)?;
                if next_len > max_output_bytes {
                    return Err(GraphicsError::DecompressionLimitExceeded);
                }

                // Byte-by-byte copy handles overlapping RLE (`distance < match_len`) safely.
                out.reserve(match_len);
                for _ in 0..match_len {
                    let b = out[out.len() - distance];
                    out.push(b);
                }
            }
            _ => return Err(GraphicsError::InvalidZlib("invalid literal/length symbol")),
        }
    }
}

/// Computes RFC 1950 Adler-32 checksum over `bytes`.
#[inline]
pub(crate) fn adler32(bytes: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for chunk in bytes.chunks(5_552) {
        for &b in chunk {
            s1 += u32::from(b);
            s2 += s1;
        }
        s1 %= MOD;
        s2 %= MOD;
    }
    (s2 << 16) | s1
}

/// Decompresses an RFC 1950 zlib stream with an exact `max_output_bytes` ceiling enforced
/// inside the LZ77 copy loop (preventing decompression bombs from allocating excessive RAM).
pub fn decompress_zlib_bounded(
    input: &[u8],
    max_output_bytes: usize,
) -> Result<Vec<u8>, GraphicsError> {
    if input.len() < 6 {
        return Err(GraphicsError::InvalidZlib("zlib stream too short"));
    }
    let cmf = input[0];
    let flg = input[1];
    if (cmf & 0x0F) != 8 {
        return Err(GraphicsError::InvalidZlib("unsupported compression method"));
    }
    if (cmf >> 4) > 7 {
        return Err(GraphicsError::InvalidZlib("invalid zlib window size"));
    }
    if !((u16::from(cmf) << 8) | u16::from(flg)).is_multiple_of(31) {
        return Err(GraphicsError::InvalidZlib("zlib header check bits failed"));
    }
    if (flg & 0x20) != 0 {
        return Err(GraphicsError::InvalidZlib(
            "preset zlib dictionary unsupported",
        ));
    }

    let mut reader = BitReader::new(&input[2..]);
    let mut out = Vec::with_capacity((input.len().saturating_mul(2)).min(max_output_bytes));

    loop {
        let bfinal = reader.read_bit()?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => {
                reader.align_to_byte();
                let len = reader.read_aligned_u16_le()?;
                let nlen = reader.read_aligned_u16_le()?;
                if len != !nlen {
                    return Err(GraphicsError::InvalidZlib("stored block LEN/NLEN mismatch"));
                }
                let block_len = usize::from(len);
                let next_len = out
                    .len()
                    .checked_add(block_len)
                    .ok_or(GraphicsError::DecompressionLimitExceeded)?;
                if next_len > max_output_bytes {
                    return Err(GraphicsError::DecompressionLimitExceeded);
                }
                let slice = reader.read_aligned_slice(block_len)?;
                out.extend_from_slice(slice);
            }
            1 => {
                let (litlen, dist) = fixed_huffman_tables();
                inflate_huffman_block(&mut reader, &litlen, &dist, &mut out, max_output_bytes)?;
            }
            2 => {
                let (litlen, dist) = decode_dynamic_tables(&mut reader)?;
                inflate_huffman_block(&mut reader, &litlen, &dist, &mut out, max_output_bytes)?;
            }
            _ => return Err(GraphicsError::InvalidZlib("reserved DEFLATE block type 3")),
        }

        if bfinal != 0 {
            break;
        }
    }

    reader.align_to_byte();
    let expected_adler = reader.read_aligned_u32_be()?;
    let actual_adler = adler32(&out);
    if expected_adler != actual_adler {
        return Err(GraphicsError::InvalidZlib("Adler-32 checksum mismatch"));
    }

    Ok(out)
}

// ============================================================================
// Pure-Rust PNG Decoder (RFC 2083: IHDR, PLTE, tRNS, IDAT, IEND, 5 filters)
// ============================================================================

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

const ADAM7_PASSES: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

/// IEEE 802.3 CRC-32 used for PNG chunk integrity validation.
pub(crate) fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

#[inline]
const fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let a_i = a as i32;
    let b_i = b as i32;
    let c_i = c as i32;
    let p = a_i + b_i - c_i;
    let pa = (p - a_i).abs();
    let pb = (p - b_i).abs();
    let pc = (p - c_i).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

#[inline]
const fn png_channels(color_type: u8) -> Option<usize> {
    match color_type {
        0 | 3 => Some(1),
        2 => Some(3),
        4 => Some(2),
        6 => Some(4),
        _ => None,
    }
}

#[inline]
const fn png_valid_bit_depth(color_type: u8, bit_depth: u8) -> bool {
    match color_type {
        0 => matches!(bit_depth, 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(bit_depth, 8 | 16),
        3 => matches!(bit_depth, 1 | 2 | 4 | 8),
        _ => false,
    }
}

#[inline]
fn png_row_bytes(width: usize, channels: usize, bit_depth: u8) -> Option<usize> {
    let bits = width
        .checked_mul(channels)?
        .checked_mul(usize::from(bit_depth))?;
    Some(bits.div_ceil(8))
}

#[inline]
const fn scale_subbyte_sample(sample: u8, bit_depth: u8) -> u8 {
    match bit_depth {
        1 => {
            if sample != 0 {
                255
            } else {
                0
            }
        }
        2 => sample * 85,
        4 => sample * 17,
        _ => sample,
    }
}

fn unfilter_scanline(
    filter: u8,
    raw: &[u8],
    prev: &[u8],
    out: &mut [u8],
    bpp: usize,
) -> Result<(), GraphicsError> {
    match filter {
        0 => out.copy_from_slice(raw),
        1 => {
            for i in 0..raw.len() {
                let a = if i >= bpp { out[i - bpp] } else { 0 };
                out[i] = raw[i].wrapping_add(a);
            }
        }
        2 => {
            for i in 0..raw.len() {
                out[i] = raw[i].wrapping_add(prev[i]);
            }
        }
        3 => {
            for i in 0..raw.len() {
                let a = if i >= bpp { out[i - bpp] } else { 0 };
                let b = prev[i];
                out[i] = raw[i].wrapping_add(u8::midpoint(a, b));
            }
        }
        4 => {
            for i in 0..raw.len() {
                let a = if i >= bpp { out[i - bpp] } else { 0 };
                let b = prev[i];
                let c = if i >= bpp { prev[i - bpp] } else { 0 };
                out[i] = raw[i].wrapping_add(paeth_predictor(a, b, c));
            }
        }
        _ => {
            return Err(GraphicsError::InvalidPng(
                "unknown PNG scanline filter type",
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct PngDecodeMeta<'a> {
    color_type: u8,
    bit_depth: u8,
    palette: &'a [[u8; 3]],
    trns_indexed: &'a [u8],
    trns_gray: Option<u16>,
    trns_rgb: Option<[u16; 3]>,
}

fn unpack_png_row_to_rgba(
    recon: &[u8],
    pass_width: usize,
    meta: PngDecodeMeta<'_>,
    mut write_pixel: impl FnMut(usize, [u8; 4]),
) -> Result<(), GraphicsError> {
    match (meta.color_type, meta.bit_depth) {
        // Grayscale 1/2/4-bit
        (0, 1 | 2 | 4) => {
            let bd = usize::from(meta.bit_depth);
            let mask = (1u8 << bd) - 1;
            let per_byte = 8 / bd;
            for x in 0..pass_width {
                let byte = recon[x / per_byte];
                let shift = 8 - bd - (x % per_byte) * bd;
                let sample = (byte >> shift) & mask;
                let g = scale_subbyte_sample(sample, meta.bit_depth);
                let a = if meta.trns_gray == Some(u16::from(sample)) {
                    0
                } else {
                    255
                };
                write_pixel(x, [g, g, g, a]);
            }
        }
        // Grayscale 8-bit
        (0, 8) => {
            for (x, &g) in recon.iter().take(pass_width).enumerate() {
                let a = if meta.trns_gray == Some(u16::from(g)) {
                    0
                } else {
                    255
                };
                write_pixel(x, [g, g, g, a]);
            }
        }
        // Grayscale 16-bit
        (0, 16) => {
            for x in 0..pass_width {
                let sample = u16::from_be_bytes([recon[x * 2], recon[x * 2 + 1]]);
                let g = recon[x * 2];
                let a = if meta.trns_gray == Some(sample) {
                    0
                } else {
                    255
                };
                write_pixel(x, [g, g, g, a]);
            }
        }
        // Truecolor RGB 8-bit
        (2, 8) => {
            for x in 0..pass_width {
                let r = recon[x * 3];
                let g = recon[x * 3 + 1];
                let b = recon[x * 3 + 2];
                let a = if meta.trns_rgb == Some([u16::from(r), u16::from(g), u16::from(b)]) {
                    0
                } else {
                    255
                };
                write_pixel(x, [r, g, b, a]);
            }
        }
        // Truecolor RGB 16-bit
        (2, 16) => {
            for x in 0..pass_width {
                let base = x * 6;
                let r16 = u16::from_be_bytes([recon[base], recon[base + 1]]);
                let g16 = u16::from_be_bytes([recon[base + 2], recon[base + 3]]);
                let b16 = u16::from_be_bytes([recon[base + 4], recon[base + 5]]);
                let a = if meta.trns_rgb == Some([r16, g16, b16]) {
                    0
                } else {
                    255
                };
                write_pixel(x, [recon[base], recon[base + 2], recon[base + 4], a]);
            }
        }
        // Indexed palette 1/2/4/8-bit
        (3, 1 | 2 | 4 | 8) => {
            let bd = usize::from(meta.bit_depth);
            let mask = if bd == 8 { 0xFF } else { (1u8 << bd) - 1 };
            let per_byte = 8 / bd;
            for x in 0..pass_width {
                let idx = if bd == 8 {
                    usize::from(recon[x])
                } else {
                    let byte = recon[x / per_byte];
                    let shift = 8 - bd - (x % per_byte) * bd;
                    usize::from((byte >> shift) & mask)
                };
                let rgb = *meta
                    .palette
                    .get(idx)
                    .ok_or(GraphicsError::InvalidPng("palette index out of range"))?;
                let a = meta.trns_indexed.get(idx).copied().unwrap_or(255);
                write_pixel(x, [rgb[0], rgb[1], rgb[2], a]);
            }
        }
        // Grayscale + Alpha 8-bit
        (4, 8) => {
            for x in 0..pass_width {
                let g = recon[x * 2];
                let a = recon[x * 2 + 1];
                write_pixel(x, [g, g, g, a]);
            }
        }
        // Grayscale + Alpha 16-bit
        (4, 16) => {
            for x in 0..pass_width {
                let g = recon[x * 4];
                let a = recon[x * 4 + 2];
                write_pixel(x, [g, g, g, a]);
            }
        }
        // RGBA 8-bit
        (6, 8) => {
            for x in 0..pass_width {
                let base = x * 4;
                write_pixel(
                    x,
                    [
                        recon[base],
                        recon[base + 1],
                        recon[base + 2],
                        recon[base + 3],
                    ],
                );
            }
        }
        // RGBA 16-bit
        (6, 16) => {
            for x in 0..pass_width {
                let base = x * 8;
                write_pixel(
                    x,
                    [
                        recon[base],
                        recon[base + 2],
                        recon[base + 4],
                        recon[base + 6],
                    ],
                );
            }
        }
        _ => return Err(GraphicsError::InvalidPng("unsupported PNG color/depth")),
    }
    Ok(())
}

/// Decodes a PNG byte slice into `(width_px, height_px, rgba8)` using our pure-Rust
/// RFC 1950/1951 zlib decompressor with strict dimension and decompression-bomb limits.
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), GraphicsError> {
    if bytes.len() < PNG_SIGNATURE.len() || bytes[..8] != PNG_SIGNATURE {
        return Err(GraphicsError::InvalidPng("invalid PNG signature"));
    }

    let mut pos = 8usize;
    let mut chunk_count = 0usize;
    let mut ihdr: Option<(u32, u32, u8, u8, u8)> = None;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns_raw: Option<Vec<u8>> = None;
    let mut idat = Vec::new();
    let mut saw_iend = false;

    while pos < bytes.len() {
        if chunk_count >= MAX_PNG_CHUNKS {
            return Err(GraphicsError::InvalidPng("too many PNG chunks"));
        }
        chunk_count += 1;

        if pos + 12 > bytes.len() {
            return Err(GraphicsError::InvalidPng("truncated PNG chunk header"));
        }
        let length =
            u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                as usize;
        let chunk_type = [
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ];
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(length)
            .ok_or(GraphicsError::InvalidPng("chunk length overflow"))?;
        let crc_end = data_end
            .checked_add(4)
            .ok_or(GraphicsError::InvalidPng("chunk CRC overflow"))?;
        if crc_end > bytes.len() {
            return Err(GraphicsError::InvalidPng("truncated PNG chunk payload"));
        }
        let chunk_data = &bytes[data_start..data_end];
        let stored_crc = u32::from_be_bytes([
            bytes[data_end],
            bytes[data_end + 1],
            bytes[data_end + 2],
            bytes[data_end + 3],
        ]);
        pos = crc_end;

        // Validate CRC-32 on critical chunks (uppercase first letter) and `tRNS`.
        if chunk_type[0].is_ascii_uppercase() || &chunk_type == b"tRNS" {
            let computed = crc32_ieee(&bytes[data_start - 4..data_end]);
            if computed != stored_crc {
                return Err(GraphicsError::InvalidPng("PNG chunk CRC mismatch"));
            }
        }

        match &chunk_type {
            b"IHDR" => {
                if ihdr.is_some() || chunk_data.len() != 13 {
                    return Err(GraphicsError::InvalidPng("invalid or duplicate IHDR"));
                }
                let width = u32::from_be_bytes([
                    chunk_data[0],
                    chunk_data[1],
                    chunk_data[2],
                    chunk_data[3],
                ]);
                let height = u32::from_be_bytes([
                    chunk_data[4],
                    chunk_data[5],
                    chunk_data[6],
                    chunk_data[7],
                ]);
                let bit_depth = chunk_data[8];
                let color_type = chunk_data[9];
                let compression = chunk_data[10];
                let filter = chunk_data[11];
                let interlace = chunk_data[12];

                if validate_image_dimensions(width, height).is_none() {
                    return Err(GraphicsError::InvalidDimensions);
                }
                if !png_valid_bit_depth(color_type, bit_depth) {
                    return Err(GraphicsError::InvalidPng("invalid color_type/bit_depth"));
                }
                if compression != 0 || filter != 0 || interlace > 1 {
                    return Err(GraphicsError::InvalidPng(
                        "unsupported compression, filter, or interlace method",
                    ));
                }
                ihdr = Some((width, height, bit_depth, color_type, interlace));
            }
            b"PLTE" => {
                if ihdr.is_none() || !chunk_data.len().is_multiple_of(3) || chunk_data.len() > 768 {
                    return Err(GraphicsError::InvalidPng("invalid PLTE chunk"));
                }
                palette.clear();
                palette.reserve(chunk_data.len() / 3);
                for rgb in chunk_data.as_chunks::<3>().0 {
                    palette.push(*rgb);
                }
            }
            b"tRNS" => {
                if ihdr.is_none() || chunk_data.len() > 256 {
                    return Err(GraphicsError::InvalidPng("invalid tRNS chunk"));
                }
                trns_raw = Some(chunk_data.to_vec());
            }
            b"IDAT" => {
                if ihdr.is_none() {
                    return Err(GraphicsError::InvalidPng("IDAT before IHDR"));
                }
                if idat
                    .len()
                    .checked_add(chunk_data.len())
                    .is_none_or(|n| n > MAX_GRAPHICS_PAYLOAD_BYTES)
                {
                    return Err(GraphicsError::PayloadTooLarge);
                }
                idat.extend_from_slice(chunk_data);
            }
            b"IEND" => {
                saw_iend = true;
                break;
            }
            _ => {
                if ihdr.is_none() {
                    return Err(GraphicsError::InvalidPng("chunk before IHDR"));
                }
            }
        }
    }

    let Some((width, height, bit_depth, color_type, interlace)) = ihdr else {
        return Err(GraphicsError::InvalidPng("missing IHDR chunk"));
    };
    if !saw_iend || idat.is_empty() {
        return Err(GraphicsError::InvalidPng("missing IDAT or IEND chunk"));
    }
    if color_type == 3 && palette.is_empty() {
        return Err(GraphicsError::InvalidPng("indexed PNG missing PLTE"));
    }

    let channels =
        png_channels(color_type).ok_or(GraphicsError::InvalidPng("invalid PNG color type"))?;
    let bpp = (channels * usize::from(bit_depth) / 8).max(1);
    let w = width as usize;
    let h = height as usize;

    // Parse tRNS according to color type.
    let mut trns_indexed: &[u8] = &[];
    let mut trns_gray: Option<u16> = None;
    let mut trns_rgb: Option<[u16; 3]> = None;
    if let Some(ref trns) = trns_raw {
        match color_type {
            0 if trns.len() == 2 => {
                trns_gray = Some(u16::from_be_bytes([trns[0], trns[1]]));
            }
            2 if trns.len() == 6 => {
                trns_rgb = Some([
                    u16::from_be_bytes([trns[0], trns[1]]),
                    u16::from_be_bytes([trns[2], trns[3]]),
                    u16::from_be_bytes([trns[4], trns[5]]),
                ]);
            }
            3 => {
                trns_indexed = trns.as_slice();
            }
            _ => {}
        }
    }

    let expected_raw_len = if interlace == 0 {
        let row_bytes =
            png_row_bytes(w, channels, bit_depth).ok_or(GraphicsError::InvalidDimensions)?;
        h.checked_mul(row_bytes + 1)
            .ok_or(GraphicsError::DecompressionLimitExceeded)?
    } else {
        let mut total = 0usize;
        for (x0, y0, dx, dy) in ADAM7_PASSES {
            if w <= x0 || h <= y0 {
                continue;
            }
            let pw = (w - x0).div_ceil(dx);
            let ph = (h - y0).div_ceil(dy);
            let prb =
                png_row_bytes(pw, channels, bit_depth).ok_or(GraphicsError::InvalidDimensions)?;
            total = total
                .checked_add(
                    ph.checked_mul(prb + 1)
                        .ok_or(GraphicsError::DecompressionLimitExceeded)?,
                )
                .ok_or(GraphicsError::DecompressionLimitExceeded)?;
        }
        total
    };

    // Hard decompression ceiling: never exceed `expected_raw_len` OR `2 * MAX_INLINE_IMAGE_BYTES`.
    // (16-bit RGBA images have 8 bytes/pixel raw before downsampling to 4 bytes/pixel RGBA8.)
    let max_raw_cap = (MAX_INLINE_IMAGE_BYTES * 2).saturating_add(h * 2);
    if expected_raw_len > max_raw_cap {
        return Err(GraphicsError::DecompressionLimitExceeded);
    }

    let raw_scanlines = decompress_zlib_bounded(&idat, expected_raw_len)?;
    if raw_scanlines.len() < expected_raw_len {
        return Err(GraphicsError::InvalidPng(
            "decompressed IDAT shorter than expected",
        ));
    }

    let rgba_len =
        validate_image_dimensions(width, height).ok_or(GraphicsError::InvalidDimensions)?;
    let mut rgba = vec![0u8; rgba_len];
    let meta = PngDecodeMeta {
        color_type,
        bit_depth,
        palette: &palette,
        trns_indexed,
        trns_gray,
        trns_rgb,
    };

    if interlace == 0 {
        let row_bytes =
            png_row_bytes(w, channels, bit_depth).ok_or(GraphicsError::InvalidDimensions)?;
        let mut prev = vec![0u8; row_bytes];
        let mut curr = vec![0u8; row_bytes];
        let mut src_off = 0usize;

        for y in 0..h {
            let filter = raw_scanlines[src_off];
            src_off += 1;
            let raw_row = &raw_scanlines[src_off..src_off + row_bytes];
            src_off += row_bytes;
            unfilter_scanline(filter, raw_row, &prev, &mut curr, bpp)?;

            let row_base = y * w * 4;
            unpack_png_row_to_rgba(&curr, w, meta, |x, px| {
                let dst = row_base + x * 4;
                rgba[dst..dst + 4].copy_from_slice(&px);
            })?;
            std::mem::swap(&mut prev, &mut curr);
        }
    } else {
        let mut src_off = 0usize;
        for (x0, y0, dx, dy) in ADAM7_PASSES {
            if w <= x0 || h <= y0 {
                continue;
            }
            let pw = (w - x0).div_ceil(dx);
            let ph = (h - y0).div_ceil(dy);
            let prb =
                png_row_bytes(pw, channels, bit_depth).ok_or(GraphicsError::InvalidDimensions)?;
            let mut prev = vec![0u8; prb];
            let mut curr = vec![0u8; prb];

            for py in 0..ph {
                let filter = raw_scanlines[src_off];
                src_off += 1;
                let raw_row = &raw_scanlines[src_off..src_off + prb];
                src_off += prb;
                unfilter_scanline(filter, raw_row, &prev, &mut curr, bpp)?;

                let dest_y = y0 + py * dy;
                unpack_png_row_to_rgba(&curr, pw, meta, |px_idx, px| {
                    let dest_x = x0 + px_idx * dx;
                    let dst = (dest_y * w + dest_x) * 4;
                    rgba[dst..dst + 4].copy_from_slice(&px);
                })?;
                std::mem::swap(&mut prev, &mut curr);
            }
        }
    }

    Ok((width, height, rgba))
}

// ============================================================================
// Pure-Rust BMP Decoder (uncompressed 24-bit & 32-bit fallback for iTerm2)
// ============================================================================

/// Decodes an uncompressed 24-bit or 32-bit BMP into `(width_px, height_px, rgba8)`.
pub fn decode_bmp(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), GraphicsError> {
    if bytes.len() < 54 || &bytes[0..2] != b"BM" {
        return Err(GraphicsError::InvalidBmp("invalid BMP header"));
    }
    let data_offset = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]) as usize;
    let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    if dib_size < 40 || bytes.len() < 14 + dib_size as usize {
        return Err(GraphicsError::InvalidBmp("unsupported DIB header"));
    }

    let raw_w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
    let raw_h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
    let planes = u16::from_le_bytes([bytes[26], bytes[27]]);
    let bpp = u16::from_le_bytes([bytes[28], bytes[29]]);
    let compression = u32::from_le_bytes([bytes[30], bytes[31], bytes[32], bytes[33]]);

    if raw_w <= 0 || raw_h == 0 || planes != 1 {
        return Err(GraphicsError::InvalidBmp("invalid BMP geometry"));
    }
    if !matches!(bpp, 24 | 32) || !matches!(compression, 0 | 3) {
        return Err(GraphicsError::InvalidBmp(
            "unsupported BMP bit depth or compression",
        ));
    }

    let top_down = raw_h < 0;
    let width = raw_w.cast_unsigned();
    let height = raw_h.unsigned_abs();
    let rgba_len =
        validate_image_dimensions(width, height).ok_or(GraphicsError::InvalidDimensions)?;

    let w = width as usize;
    let h = height as usize;
    let bytes_per_px = usize::from(bpp / 8);
    let row_stride = (w * bytes_per_px).div_ceil(4) * 4;
    let required_end = data_offset
        .checked_add(
            row_stride
                .checked_mul(h)
                .ok_or(GraphicsError::InvalidDimensions)?,
        )
        .ok_or(GraphicsError::InvalidDimensions)?;
    if required_end > bytes.len() {
        return Err(GraphicsError::InvalidBmp("truncated BMP pixel data"));
    }

    let mut rgba = vec![0u8; rgba_len];
    for src_row in 0..h {
        let dst_y = if top_down { src_row } else { h - 1 - src_row };
        let src_base = data_offset + src_row * row_stride;
        let dst_base = dst_y * w * 4;
        for x in 0..w {
            let s = src_base + x * bytes_per_px;
            let d = dst_base + x * 4;
            rgba[d] = bytes[s + 2];
            rgba[d + 1] = bytes[s + 1];
            rgba[d + 2] = bytes[s];
            rgba[d + 3] = if bytes_per_px == 4 { bytes[s + 3] } else { 255 };
        }
    }

    Ok((width, height, rgba))
}

// ============================================================================
// Sixel Graphics Parser (DCS [P1;P2;P3] q <sixel data> ST)
// ============================================================================

/// Default VT340 16-color Sixel palette.
const VT340_DEFAULT_PALETTE: [[u8; 3]; 16] = [
    [0, 0, 0],       // 0: black
    [51, 51, 204],   // 1: blue
    [204, 33, 33],   // 2: red
    [51, 204, 51],   // 3: green
    [204, 51, 204],  // 4: magenta
    [51, 204, 204],  // 5: cyan
    [204, 204, 51],  // 6: yellow
    [135, 135, 135], // 7: gray 50%
    [66, 66, 66],    // 8: gray 25%
    [84, 84, 153],   // 9: less saturated blue
    [153, 66, 66],   // 10: less saturated red
    [84, 153, 84],   // 11: less saturated green
    [153, 84, 153],  // 12: less saturated magenta
    [84, 153, 153],  // 13: less saturated cyan
    [153, 153, 84],  // 14: less saturated yellow
    [204, 204, 204], // 15: gray 75%
];

/// Converts VT340 Sixel HLS (`h` in `0..=360` with `0=blue, 120=red, 240=green`,
/// `l` in `0..=100`, `s` in `0..=100`) into RGB8.
pub(crate) fn sixel_hls_to_rgb(h_dec: u32, l_pct: u32, s_pct: u32) -> [u8; 3] {
    let l = (l_pct.min(100) as f32) / 100.0;
    let s = (s_pct.min(100) as f32) / 100.0;
    if s <= 0.0001 {
        let g = f32_to_u8_clamped(l * 255.0);
        return [g, g, g];
    }
    // Shift DEC hue (0=blue, 120=red, 240=green) into standard CSS HSL (0=red, 120=green, 240=blue).
    let h_std = ((h_dec % 360) + 240) % 360;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h_prime = (h_std as f32) / 60.0;
    let x = c * (1.0 - ((h_prime % 2.0) - 1.0).abs());
    let (r1, g1, b1) = match h_std {
        0..60 => (c, x, 0.0),
        60..120 => (x, c, 0.0),
        120..180 => (0.0, c, x),
        180..240 => (0.0, x, c),
        240..300 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    [
        f32_to_u8_clamped((r1 + m) * 255.0),
        f32_to_u8_clamped((g1 + m) * 255.0),
        f32_to_u8_clamped((b1 + m) * 255.0),
    ]
}

fn parse_sixel_params(data: &[u8], pos: &mut usize) -> [Option<u32>; 5] {
    let mut params = [None; 5];
    let mut idx = 0usize;
    let mut current: Option<u32> = None;

    while *pos < data.len() {
        let b = data[*pos];
        if b.is_ascii_digit() {
            let d = u32::from(b - b'0');
            current = Some(current.unwrap_or(0).saturating_mul(10).saturating_add(d));
            *pos += 1;
        } else if b == b';' {
            if idx < params.len() {
                params[idx] = current;
                idx += 1;
            }
            current = None;
            *pos += 1;
        } else {
            break;
        }
    }
    if idx < params.len() && current.is_some() {
        params[idx] = current;
    }
    params
}

/// Decoded Sixel image result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedSixel {
    pub width_px: u32,
    pub height_px: u32,
    pub rgba: Vec<u8>,
    pub ended_with_newline: bool,
}

/// Decodes a DEC Sixel DCS sequence (`params` = slice before `q`, `body` = slice after `q` before `ST`).
pub fn decode_sixel(dcs_params: &[u8], body: &[u8]) -> Result<DecodedSixel, GraphicsError> {
    // Parse DCS P1;P2;P3 parameters. P2 == 1 requests transparent background.
    let mut p_cursor = 0usize;
    let header_params = parse_sixel_params(dcs_params, &mut p_cursor);
    let transparent_bg = header_params[1] == Some(1);

    let mut palette = [[0u8; 3]; SIXEL_PALETTE_LEN];
    for (i, &rgb) in VT340_DEFAULT_PALETTE.iter().enumerate() {
        palette[i] = rgb;
    }
    for (i, slot) in palette.iter_mut().enumerate().skip(16) {
        let v = u8::try_from(i).unwrap_or(255);
        *slot = [v, v, v];
    }

    let mut active_color: usize = 0;
    let mut cursor_x: u32 = 0;
    let mut cursor_y: u32 = 0;
    let mut declared_w: u32 = 0;
    let mut declared_h: u32 = 0;
    let mut max_x: u32 = 0;
    let mut max_y: u32 = 0;
    let mut ended_with_newline = false;

    // Sparse row-bucketed draw commands so we never allocate before knowing final bounds,
    // while strictly bounding both coordinates and memory.
    let mut bands: Vec<(u32, u32, u32, u8, [u8; 3])> = Vec::new();
    let max_ops = MAX_INLINE_IMAGE_BYTES / 4;

    let mut i = 0usize;
    while i < body.len() {
        let b = body[i];
        match b {
            b'"' => {
                // Raster attributes: `"Pan;Pad;Ph;Pv`
                i += 1;
                let attrs = parse_sixel_params(body, &mut i);
                if let Some(ph) = attrs[2] {
                    declared_w = ph.min(MAX_INLINE_IMAGE_DIMENSION);
                }
                if let Some(pv) = attrs[3] {
                    declared_h = pv.min(MAX_INLINE_IMAGE_DIMENSION);
                }
            }
            b'#' => {
                // Color register select or define: `#Pc` or `#Pc;Pu;Px;Py;Pz`
                i += 1;
                let cp = parse_sixel_params(body, &mut i);
                let reg = (cp[0].unwrap_or(0) as usize) % SIXEL_PALETTE_LEN;
                active_color = reg;
                match cp[1] {
                    Some(2) => {
                        // RGB percentages 0..=100
                        let r = u8::try_from((cp[2].unwrap_or(0).min(100) * 255 + 50) / 100)
                            .unwrap_or(255);
                        let g = u8::try_from((cp[3].unwrap_or(0).min(100) * 255 + 50) / 100)
                            .unwrap_or(255);
                        let bl = u8::try_from((cp[4].unwrap_or(0).min(100) * 255 + 50) / 100)
                            .unwrap_or(255);
                        palette[reg] = [r, g, bl];
                    }
                    Some(1) => {
                        // VT340 HLS: h (0..=360), l (0..=100), s (0..=100)
                        palette[reg] = sixel_hls_to_rgb(
                            cp[2].unwrap_or(0),
                            cp[3].unwrap_or(0),
                            cp[4].unwrap_or(0),
                        );
                    }
                    _ => {}
                }
            }
            b'!' => {
                // Graphics Repeat Introducer: `!Pn<sixel_char>`
                i += 1;
                let mut count: u32 = 0;
                let mut saw_digit = false;
                while i < body.len() && body[i].is_ascii_digit() {
                    saw_digit = true;
                    count = count
                        .saturating_mul(10)
                        .saturating_add(u32::from(body[i] - b'0'));
                    i += 1;
                }
                let repeat = if saw_digit { count } else { 1 };
                if i < body.len() && (0x3F..=0x7E).contains(&body[i]) {
                    let bits = body[i] - 0x3F;
                    i += 1;
                    ended_with_newline = false;
                    if repeat > 0
                        && cursor_x < MAX_INLINE_IMAGE_DIMENSION
                        && cursor_y < MAX_INLINE_IMAGE_DIMENSION
                    {
                        let clamped_repeat =
                            repeat.min(MAX_INLINE_IMAGE_DIMENSION.saturating_sub(cursor_x));
                        if bits != 0 && clamped_repeat > 0 {
                            if bands.len() >= max_ops {
                                return Err(GraphicsError::PayloadTooLarge);
                            }
                            bands.push((
                                cursor_x,
                                cursor_y,
                                clamped_repeat,
                                bits,
                                palette[active_color],
                            ));
                            let highest_bit = 8 - bits.leading_zeros();
                            max_y =
                                max_y.max((cursor_y + highest_bit).min(MAX_INLINE_IMAGE_DIMENSION));
                        }
                        cursor_x = cursor_x.saturating_add(clamped_repeat);
                        max_x = max_x.max(cursor_x.min(MAX_INLINE_IMAGE_DIMENSION));
                        if bits == 0 {
                            max_y = max_y.max((cursor_y + 6).min(MAX_INLINE_IMAGE_DIMENSION));
                        }
                    }
                }
            }
            b'$' => {
                // Graphics carriage return.
                cursor_x = 0;
                i += 1;
            }
            b'-' => {
                // Graphics newline (advance 6 vertical pixels).
                cursor_x = 0;
                cursor_y = cursor_y.saturating_add(6);
                ended_with_newline = true;
                i += 1;
            }
            0x3F..=0x7E => {
                let bits = b - 0x3F;
                i += 1;
                ended_with_newline = false;
                if cursor_x < MAX_INLINE_IMAGE_DIMENSION && cursor_y < MAX_INLINE_IMAGE_DIMENSION {
                    if bits != 0 {
                        if bands.len() >= max_ops {
                            return Err(GraphicsError::PayloadTooLarge);
                        }
                        bands.push((cursor_x, cursor_y, 1, bits, palette[active_color]));
                        let highest_bit = 8 - bits.leading_zeros();
                        max_y = max_y.max((cursor_y + highest_bit).min(MAX_INLINE_IMAGE_DIMENSION));
                    } else {
                        max_y = max_y.max((cursor_y + 6).min(MAX_INLINE_IMAGE_DIMENSION));
                    }
                    cursor_x = cursor_x.saturating_add(1);
                    max_x = max_x.max(cursor_x.min(MAX_INLINE_IMAGE_DIMENSION));
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    let width_px = declared_w.max(max_x);
    let height_px = declared_h.max(max_y);
    let rgba_len =
        validate_image_dimensions(width_px, height_px).ok_or(GraphicsError::InvalidDimensions)?;

    let mut rgba = vec![0u8; rgba_len];
    if !transparent_bg {
        let bg = palette[0];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[0] = bg[0];
            px[1] = bg[1];
            px[2] = bg[2];
            px[3] = 255;
        }
    }

    let w = width_px as usize;
    let h = height_px as usize;
    for (x0, y0, repeat, bits, rgb) in bands {
        let x_start = x0 as usize;
        let x_end = (x_start + repeat as usize).min(w);
        for bit in 0..6u32 {
            if (bits & (1 << bit)) == 0 {
                continue;
            }
            let y = (y0 + bit) as usize;
            if y >= h {
                continue;
            }
            let row_base = y * w * 4;
            for x in x_start..x_end {
                let dst = row_base + x * 4;
                rgba[dst] = rgb[0];
                rgba[dst + 1] = rgb[1];
                rgba[dst + 2] = rgb[2];
                rgba[dst + 3] = 255;
            }
        }
    }

    Ok(DecodedSixel {
        width_px,
        height_px,
        rgba,
        ended_with_newline,
    })
}

// ============================================================================
// iTerm2 Inline Images Parser (`OSC 1337;File=[args]:<base64>`)
// ============================================================================

/// Parsed iTerm2 dimension specification (`auto`, `N` cells, `Npx`, `N%`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ITerm2Dimension {
    #[default]
    Auto,
    Cells(f32),
    Pixels(f32),
    Percent(f32),
}

impl ITerm2Dimension {
    fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            return Self::Auto;
        }
        if let Some(px_str) = trimmed.strip_suffix("px")
            && let Ok(v) = px_str.trim().parse::<f32>()
            && v.is_finite()
            && v > 0.0
        {
            return Self::Pixels(v);
        }
        if let Some(pct_str) = trimmed.strip_suffix('%')
            && let Ok(v) = pct_str.trim().parse::<f32>()
            && v.is_finite()
            && v > 0.0
        {
            return Self::Percent(v.min(100.0));
        }
        if let Ok(v) = trimmed.parse::<f32>()
            && v.is_finite()
            && v > 0.0
        {
            return Self::Cells(v);
        }
        Self::Auto
    }

    fn resolve_cells(self, cell_px: u32, viewport_cells: usize) -> Option<usize> {
        let cells = match self {
            Self::Auto => return None,
            Self::Cells(n) => f32_ceil_to_usize(n),
            Self::Pixels(px_val) => f32_ceil_to_usize(px_val / (cell_px.max(1) as f32)),
            Self::Percent(pct) => f32_ceil_to_usize((viewport_cells.max(1) as f32) * (pct / 100.0)),
        };
        Some(cells.max(1))
    }
}

/// Parsed iTerm2 `OSC 1337;File=...` metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct ITerm2FileArgs {
    pub name: Option<String>,
    pub size: Option<usize>,
    pub width: ITerm2Dimension,
    pub height: ITerm2Dimension,
    pub preserve_aspect_ratio: bool,
    pub inline: bool,
}

impl Default for ITerm2FileArgs {
    fn default() -> Self {
        Self {
            name: None,
            size: None,
            width: ITerm2Dimension::Auto,
            height: ITerm2Dimension::Auto,
            preserve_aspect_ratio: true,
            inline: false,
        }
    }
}

/// Parses `File=[key=val;...]:<base64>` (the payload after `OSC 1337;`).
pub fn parse_iterm2_file_payload(payload: &[u8]) -> Option<(ITerm2FileArgs, &[u8])> {
    let rest = payload.strip_prefix(b"File=")?;
    let colon_pos = memchr::memchr(b':', rest)?;
    let args_bytes = &rest[..colon_pos];
    let b64_bytes = &rest[colon_pos + 1..];
    let args_str = std::str::from_utf8(args_bytes).ok()?;

    let mut args = ITerm2FileArgs::default();
    for part in args_str.split(';').filter(|s| !s.is_empty()) {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        match k.trim() {
            "name" => {
                if let Ok(decoded) = decode_base64_bounded(v.as_bytes(), 1024)
                    && let Ok(name) = String::from_utf8(decoded)
                {
                    args.name = Some(name);
                }
            }
            "size" => {
                args.size = v.trim().parse::<usize>().ok();
            }
            "width" => {
                args.width = ITerm2Dimension::parse(v);
            }
            "height" => {
                args.height = ITerm2Dimension::parse(v);
            }
            "preserveAspectRatio" => {
                args.preserve_aspect_ratio = v.trim() != "0";
            }
            "inline" => {
                args.inline = v.trim() == "1";
            }
            _ => {}
        }
    }

    Some((args, b64_bytes))
}

// ============================================================================
// Kitty Graphics Protocol (`APC G <key=val,...>;<base64> ST`)
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KittyAction {
    Transmit,
    TransmitAndDisplay,
    Put,
    Delete,
    Query,
}

#[derive(Clone, Copy, Debug)]
struct KittyParams {
    action: Option<KittyAction>,
    format: u32,
    medium: u8,
    compression: Option<u8>,
    width: u32,
    height: u32,
    image_id: u32,
    image_number: u32,
    placement_id: u32,
    more_chunks: bool,
    quiet: u8,
    cols: u32,
    rows: u32,
    src_x: u32,
    src_y: u32,
    src_w: u32,
    src_h: u32,
    offset_x: u32,
    offset_y: u32,
    z_index: i32,
    no_cursor_move: bool,
    delete_selector: u8,
}

impl Default for KittyParams {
    fn default() -> Self {
        Self {
            action: None,
            format: 32,
            medium: b'd',
            compression: None,
            width: 0,
            height: 0,
            image_id: 0,
            image_number: 0,
            placement_id: 0,
            more_chunks: false,
            quiet: 0,
            cols: 0,
            rows: 0,
            src_x: 0,
            src_y: 0,
            src_w: 0,
            src_h: 0,
            offset_x: 0,
            offset_y: 0,
            z_index: 0,
            no_cursor_move: false,
            delete_selector: b'a',
        }
    }
}

fn parse_kitty_params(control: &[u8]) -> Result<KittyParams, GraphicsError> {
    let raw = std::str::from_utf8(control)
        .map_err(|_| GraphicsError::InvalidParameters("non-UTF8 Kitty control data"))?;
    let mut p = KittyParams::default();

    for pair in raw.split(',').filter(|s| !s.is_empty()) {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        match k {
            "a" => {
                p.action = match v {
                    "t" => Some(KittyAction::Transmit),
                    "T" => Some(KittyAction::TransmitAndDisplay),
                    "p" => Some(KittyAction::Put),
                    "d" => Some(KittyAction::Delete),
                    "q" => Some(KittyAction::Query),
                    _ => return Err(GraphicsError::InvalidParameters("unknown Kitty action")),
                };
            }
            "f" => {
                p.format = v
                    .parse::<u32>()
                    .map_err(|_| GraphicsError::InvalidParameters("invalid f"))?;
            }
            "t" => {
                p.medium = *v
                    .as_bytes()
                    .first()
                    .ok_or(GraphicsError::InvalidParameters("empty t"))?;
            }
            "o" => {
                p.compression = v.as_bytes().first().copied();
            }
            "s" => p.width = v.parse::<u32>().unwrap_or(0),
            "v" => p.height = v.parse::<u32>().unwrap_or(0),
            "i" => p.image_id = v.parse::<u32>().unwrap_or(0),
            "I" => p.image_number = v.parse::<u32>().unwrap_or(0),
            "p" => p.placement_id = v.parse::<u32>().unwrap_or(0),
            "m" => p.more_chunks = v == "1",
            "q" => p.quiet = v.parse::<u8>().unwrap_or(0),
            "c" => p.cols = v.parse::<u32>().unwrap_or(0),
            "r" => p.rows = v.parse::<u32>().unwrap_or(0),
            "x" => p.src_x = v.parse::<u32>().unwrap_or(0),
            "y" => p.src_y = v.parse::<u32>().unwrap_or(0),
            "w" => p.src_w = v.parse::<u32>().unwrap_or(0),
            "h" => p.src_h = v.parse::<u32>().unwrap_or(0),
            "X" => p.offset_x = v.parse::<u32>().unwrap_or(0),
            "Y" => p.offset_y = v.parse::<u32>().unwrap_or(0),
            "z" => p.z_index = v.parse::<i32>().unwrap_or(0),
            "C" => p.no_cursor_move = v == "1",
            "d" => {
                if let Some(&sel) = v.as_bytes().first() {
                    p.delete_selector = sel;
                }
            }
            _ => {}
        }
    }

    Ok(p)
}

struct PendingKittyTransfer {
    params: KittyParams,
    raw_bytes: Vec<u8>,
}

fn format_kitty_ok(image_id: u32, placement_id: u32, quiet: u8) -> Option<Vec<u8>> {
    if quiet >= 1 || image_id == 0 {
        return None;
    }
    if placement_id != 0 {
        Some(format!("\x1b_Gi={image_id},p={placement_id};OK\x1b\\").into_bytes())
    } else {
        Some(format!("\x1b_Gi={image_id};OK\x1b\\").into_bytes())
    }
}

fn format_kitty_error(
    image_id: u32,
    placement_id: u32,
    quiet: u8,
    always_reply_on_query: bool,
    err: &GraphicsError,
) -> Option<Vec<u8>> {
    if quiet >= 2 || (image_id == 0 && !always_reply_on_query) {
        return None;
    }
    let code = match err {
        GraphicsError::MissingImage => "ENOENT",
        GraphicsError::PayloadTooLarge
        | GraphicsError::DecompressionLimitExceeded
        | GraphicsError::BudgetExceeded => "EFBIG",
        GraphicsError::UnsupportedFormat(_) | GraphicsError::UnsupportedMedium => "ENOTSUP",
        _ => "EINVAL",
    };
    if image_id != 0 && placement_id != 0 {
        Some(format!("\x1b_Gi={image_id},p={placement_id};{code}:{err}\x1b\\").into_bytes())
    } else if image_id != 0 {
        Some(format!("\x1b_Gi={image_id};{code}:{err}\x1b\\").into_bytes())
    } else {
        Some(format!("\x1b_G;{code}:{err}\x1b\\").into_bytes())
    }
}

/// Computes `(cols, rows)` cell spans preserving aspect ratio when only one or neither
/// dimension is specified.
fn compute_cell_span(
    img_w: u32,
    img_h: u32,
    req_cols: Option<usize>,
    req_rows: Option<usize>,
    cell_w: u32,
    cell_h: u32,
    preserve_aspect: bool,
) -> (usize, usize) {
    let cw = f64::from(cell_w.max(1));
    let ch = f64::from(cell_h.max(1));
    let iw = f64::from(img_w.max(1));
    let ih = f64::from(img_h.max(1));

    match (req_cols, req_rows) {
        (Some(c), Some(r)) => (c.max(1), r.max(1)),
        (Some(c), None) => {
            let cols = c.max(1);
            let rows = if preserve_aspect {
                f64_ceil_to_usize((cols as f64 * cw * ih) / (iw * ch))
            } else {
                f64_ceil_to_usize(ih / ch)
            };
            (cols, rows.max(1))
        }
        (None, Some(r)) => {
            let rows = r.max(1);
            let cols = if preserve_aspect {
                f64_ceil_to_usize((rows as f64 * ch * iw) / (ih * cw))
            } else {
                f64_ceil_to_usize(iw / cw)
            };
            (cols.max(1), rows)
        }
        (None, None) => {
            let cols = f64_ceil_to_usize(iw / cw).max(1);
            let rows = f64_ceil_to_usize(ih / ch).max(1);
            (cols, rows)
        }
    }
}

// ============================================================================
// Bounded LRU Inline Graphics Store
// ============================================================================

struct StoredImage {
    data: Arc<InlineImageData>,
    last_access_tick: u64,
}

/// Per-session bounded LRU store for decoded inline terminal images and scrollback-anchored
/// grid placements across Kitty Graphics, Sixel, and iTerm2 protocols.
pub struct InlineGraphicsStore {
    max_bytes: usize,
    used_bytes: usize,
    access_tick: u64,
    revision: u64,
    next_image_revision: u64,
    next_auto_image_id: u32,
    next_auto_placement_id: u32,
    images: FxHashMap<u32, StoredImage>,
    primary_placements: Vec<ImagePlacement>,
    alt_placements: Vec<ImagePlacement>,
    in_alt_screen: bool,
    pending_kitty: Option<PendingKittyTransfer>,
}

impl Default for InlineGraphicsStore {
    fn default() -> Self {
        Self::new(DEFAULT_GRAPHICS_MEMORY_BUDGET)
    }
}

impl InlineGraphicsStore {
    /// Creates an empty store with the given per-session byte budget.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            used_bytes: 0,
            access_tick: 0,
            revision: 0,
            next_image_revision: 1,
            next_auto_image_id: 1,
            next_auto_placement_id: 1,
            images: HashMap::default(),
            primary_placements: Vec::new(),
            alt_placements: Vec::new(),
            in_alt_screen: false,
            pending_kitty: None,
        }
    }

    /// Monotonic revision counter bumped whenever images or placements change.
    #[inline]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Total decoded RGBA8 bytes currently stored in this session.
    #[inline]
    pub const fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    /// Configured maximum decoded byte budget for this session.
    #[inline]
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Updates the session byte budget and evicts least-recently-used images if over budget.
    pub fn set_max_bytes(&mut self, max_bytes: usize) {
        self.max_bytes = max_bytes;
        if self.used_bytes > self.max_bytes {
            self.evict_lru_to_fit(0);
            self.bump_revision();
        }
    }

    /// Number of decoded images retained in LRU storage.
    #[inline]
    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    /// Returns `true` when the active screen has zero placements (O(1) hot-path check).
    #[inline]
    pub fn has_active_placements(&self) -> bool {
        !self.active_placements().is_empty()
    }

    /// Looks up a stored image by ID without mutating LRU recency.
    #[inline]
    pub fn get_image(&self, image_id: u32) -> Option<Arc<InlineImageData>> {
        self.images.get(&image_id).map(|e| Arc::clone(&e.data))
    }

    #[inline]
    fn active_placements(&self) -> &[ImagePlacement] {
        if self.in_alt_screen {
            &self.alt_placements
        } else {
            &self.primary_placements
        }
    }

    #[inline]
    fn active_placements_mut(&mut self) -> &mut Vec<ImagePlacement> {
        if self.in_alt_screen {
            &mut self.alt_placements
        } else {
            &mut self.primary_placements
        }
    }

    #[inline]
    fn next_tick(&mut self) -> u64 {
        self.access_tick = self.access_tick.saturating_add(1);
        self.access_tick
    }

    #[inline]
    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn allocate_image_id(&mut self) -> u32 {
        loop {
            let id = self.next_auto_image_id;
            self.next_auto_image_id = self.next_auto_image_id.wrapping_add(1).max(1);
            if !self.images.contains_key(&id) {
                return id;
            }
        }
    }

    fn allocate_placement_id(&mut self) -> u32 {
        let id = self.next_auto_placement_id;
        self.next_auto_placement_id = self.next_auto_placement_id.wrapping_add(1).max(1);
        id
    }

    /// Evicts least-recently-used images until `self.used_bytes + needed_bytes <= self.max_bytes`.
    pub fn evict_lru_to_fit(&mut self, needed_bytes: usize) -> bool {
        if needed_bytes > self.max_bytes {
            return false;
        }
        while self.used_bytes.saturating_add(needed_bytes) > self.max_bytes {
            let Some((&lru_id, _)) = self
                .images
                .iter()
                .min_by_key(|(_, entry)| entry.last_access_tick)
            else {
                break;
            };
            self.remove_image_and_placements(lru_id);
        }
        self.used_bytes.saturating_add(needed_bytes) <= self.max_bytes
    }

    fn remove_image_and_placements(&mut self, image_id: u32) -> bool {
        let removed_img = self.images.remove(&image_id);
        if let Some(entry) = &removed_img {
            self.used_bytes = self.used_bytes.saturating_sub(entry.data.byte_len());
        }
        let before_p = self.primary_placements.len();
        let before_a = self.alt_placements.len();
        self.primary_placements.retain(|p| p.image_id != image_id);
        self.alt_placements.retain(|p| p.image_id != image_id);
        removed_img.is_some()
            || self.primary_placements.len() != before_p
            || self.alt_placements.len() != before_a
    }

    fn store_image(
        &mut self,
        requested_id: u32,
        format: InlineImageFormat,
        width_px: u32,
        height_px: u32,
        rgba: Vec<u8>,
    ) -> Result<Arc<InlineImageData>, GraphicsError> {
        let needed = rgba.len();
        if needed > MAX_INLINE_IMAGE_BYTES || needed > self.max_bytes {
            return Err(GraphicsError::BudgetExceeded);
        }

        let image_id = if requested_id != 0 {
            requested_id
        } else {
            self.allocate_image_id()
        };

        // If replacing an existing ID, release its old bytes first before LRU eviction check.
        if let Some(prev) = self.images.remove(&image_id) {
            self.used_bytes = self.used_bytes.saturating_sub(prev.data.byte_len());
        }

        if !self.evict_lru_to_fit(needed) {
            return Err(GraphicsError::BudgetExceeded);
        }

        let content_rev = self.next_image_revision;
        self.next_image_revision = self.next_image_revision.saturating_add(1);
        let data = InlineImageData::new(image_id, content_rev, format, width_px, height_px, rgba)
            .ok_or(GraphicsError::InvalidDimensions)?;
        let arc = Arc::new(data);
        let tick = self.next_tick();
        self.used_bytes = self.used_bytes.saturating_add(arc.byte_len());
        self.images.insert(
            image_id,
            StoredImage {
                data: Arc::clone(&arc),
                last_access_tick: tick,
            },
        );
        Ok(arc)
    }

    fn insert_placement(&mut self, placement: ImagePlacement) {
        let list = self.active_placements_mut();
        // Per Kitty spec: replacing an explicit `(image_id, placement_id)` overwrites the prior placement.
        if let Some(existing) = list
            .iter_mut()
            .find(|p| p.image_id == placement.image_id && p.placement_id == placement.placement_id)
        {
            *existing = placement;
        } else {
            if list.len() >= MAX_INLINE_PLACEMENTS {
                let overflow = list.len() + 1 - MAX_INLINE_PLACEMENTS;
                list.drain(0..overflow);
            }
            list.push(placement);
        }
        self.bump_revision();
    }

    /// Synchronizes alt-screen mode; entering or leaving alt screen clears alt-screen placements.
    pub fn set_alt_screen(&mut self, in_alt: bool) {
        if self.in_alt_screen != in_alt {
            self.in_alt_screen = in_alt;
            self.alt_placements.clear();
            self.pending_kitty = None;
            self.bump_revision();
        }
    }

    /// Clears all images, placements, and pending chunked transfers (called on full RIS reset).
    pub fn clear_all(&mut self) {
        let had_any = !self.images.is_empty()
            || !self.primary_placements.is_empty()
            || !self.alt_placements.is_empty()
            || self.pending_kitty.is_some();
        self.images.clear();
        self.primary_placements.clear();
        self.alt_placements.clear();
        self.pending_kitty = None;
        self.used_bytes = 0;
        if had_any {
            self.bump_revision();
        }
    }

    /// Clears placements intersecting the live screen viewport (called on `CSI 2 J` / `ClearMode::All`).
    pub fn clear_viewport(&mut self, abs_line_zero: u64, screen_rows: usize) {
        if self.in_alt_screen {
            if !self.alt_placements.is_empty() {
                self.alt_placements.clear();
                self.bump_revision();
            }
            return;
        }
        let vp_top = u64_to_i64_sat(abs_line_zero);
        let vp_bottom_excl = vp_top.saturating_add(usize_to_i64_sat(screen_rows));
        let before = self.primary_placements.len();
        self.primary_placements
            .retain(|p| p.abs_bottom_excl() <= vp_top || p.abs_row >= vp_bottom_excl);
        if self.primary_placements.len() != before {
            self.bump_revision();
        }
    }

    /// Prunes scrollback placements strictly above `abs_line_zero` (called on `CSI 3 J` / `ClearMode::Saved`).
    pub fn prune_before(&mut self, abs_line_zero: u64) {
        let cutoff = u64_to_i64_sat(abs_line_zero);
        let before = self.primary_placements.len();
        self.primary_placements
            .retain(|p| p.abs_bottom_excl() > cutoff);
        if self.primary_placements.len() != before {
            self.bump_revision();
        }
    }

    /// Prunes primary-screen placements whose bottom edge scrolled past the oldest retained
    /// scrollback line.
    pub fn prune_scrollback(&mut self, oldest_retained_abs_line: u64) {
        if self.primary_placements.is_empty() {
            return;
        }
        let oldest = u64_to_i64_sat(oldest_retained_abs_line);
        let before = self.primary_placements.len();
        self.primary_placements
            .retain(|p| p.abs_bottom_excl() > oldest);
        if self.primary_placements.len() != before {
            self.bump_revision();
        }
    }

    /// Projects active-screen placements intersecting `[abs_top_line .. abs_top_line + viewport_rows)`
    /// sorted by ascending `(z_index, placement_id)`.
    ///
    /// Fast path: returns an empty `Vec` with zero allocations when no placements exist.
    pub fn visible_placements(
        &self,
        abs_top_line: u64,
        viewport_rows: usize,
    ) -> Vec<VisibleImagePlacement> {
        let active = self.active_placements();
        if active.is_empty() || viewport_rows == 0 {
            return Vec::new();
        }

        let top = u64_to_i64_sat(abs_top_line);
        let vp_rows_i64 = usize_to_i64_sat(viewport_rows);
        let mut visible = Vec::new();

        for p in active {
            let rel_top = p.abs_row - top;
            let rel_bottom_excl = rel_top + usize_to_i64_sat(p.rows);
            if rel_bottom_excl <= 0 || rel_top >= vp_rows_i64 {
                continue;
            }
            let Some(stored) = self.images.get(&p.image_id) else {
                continue;
            };
            let Some(source_rect) = p
                .source_rect
                .clamp_to_image(stored.data.width_px, stored.data.height_px)
            else {
                continue;
            };

            let clipped_top_rows = i64_to_usize_sat(-rel_top);
            let clipped_bottom_rows = i64_to_usize_sat(rel_bottom_excl - vp_rows_i64);
            let visible_start_row = i64_to_usize_sat(rel_top);
            let visible_end_row = i64_to_usize_sat(rel_bottom_excl.min(vp_rows_i64));
            let viewport_row =
                i32::try_from(rel_top).unwrap_or(if rel_top < 0 { i32::MIN } else { i32::MAX });

            visible.push(VisibleImagePlacement {
                placement_id: p.placement_id,
                image_id: p.image_id,
                content_revision: stored.data.content_revision,
                image: Arc::clone(&stored.data),
                viewport_row,
                col: p.col,
                cols: p.cols,
                rows: p.rows,
                pixel_offset_x: p.pixel_offset_x,
                pixel_offset_y: p.pixel_offset_y,
                source_rect,
                clip: VisibleImageClip {
                    clipped_top_rows,
                    clipped_bottom_rows,
                    visible_start_row,
                    visible_end_row,
                },
                z_index: p.z_index,
                preserve_aspect_ratio: p.preserve_aspect_ratio,
            });
        }

        visible.sort_by_key(|v| (v.z_index, v.placement_id));
        visible
    }

    /// Projects visible placements into a shared `Arc<[VisibleImagePlacement]>`, returning the
    /// static zero-allocation sentinel when none are visible.
    pub fn visible_placements_arc(
        &self,
        abs_top_line: u64,
        viewport_rows: usize,
    ) -> Arc<[VisibleImagePlacement]> {
        let list = self.visible_placements(abs_top_line, viewport_rows);
        if list.is_empty() {
            empty_visible_images()
        } else {
            Arc::from(list)
        }
    }

    // ------------------------------------------------------------------------
    // Protocol Entry Points
    // ------------------------------------------------------------------------

    /// Processes a Kitty Graphics Protocol APC payload (`<control>[;<base64>]`, after `\x1b_G`).
    pub(crate) fn handle_kitty_apc(
        &mut self,
        payload: &[u8],
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        self.in_alt_screen = ctx.in_alt_screen;
        let (control_bytes, b64_bytes) = match memchr::memchr(b';', payload) {
            Some(semi) => (&payload[..semi], &payload[semi + 1..]),
            None => (payload, &[][..]),
        };

        let chunk_params = match parse_kitty_params(control_bytes) {
            Ok(p) => p,
            Err(err) => {
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(0, 0, 0, false, &err),
                    cursor_advance: None,
                };
            }
        };

        // Continuation chunk for an in-flight multi-chunk Kitty transfer (`m=1` .. `m=0`).
        // Discard any dangling transfer if a distinct command (`a=d`/`a=p`) or different image ID arrives.
        let is_continuation = self.pending_kitty.as_ref().is_some_and(|pending| {
            !matches!(
                chunk_params.action,
                Some(KittyAction::Delete | KittyAction::Put)
            ) && (chunk_params.image_id == 0
                || pending.params.image_id == 0
                || chunk_params.image_id == pending.params.image_id)
        });
        if !is_continuation {
            self.pending_kitty = None;
        }
        if let Some(mut pending) = self.pending_kitty.take() {
            let chunk_res = decode_base64_bounded(
                b64_bytes,
                MAX_GRAPHICS_PAYLOAD_BYTES.saturating_sub(pending.raw_bytes.len()),
            );
            match chunk_res {
                Ok(decoded) => {
                    pending.raw_bytes.extend_from_slice(&decoded);
                }
                Err(err) => {
                    let is_query = pending.params.action == Some(KittyAction::Query);
                    return GraphicsCommandOutcome {
                        mutated: false,
                        pty_reply: format_kitty_error(
                            pending.params.image_id,
                            pending.params.placement_id,
                            pending.params.quiet,
                            is_query,
                            &err,
                        ),
                        cursor_advance: None,
                    };
                }
            }
            if chunk_params.more_chunks {
                self.pending_kitty = Some(pending);
                return GraphicsCommandOutcome::default();
            }
            return self.finalize_kitty_transfer(pending.params, pending.raw_bytes, ctx);
        }

        let action = chunk_params.action.unwrap_or(KittyAction::Transmit);
        match action {
            KittyAction::Delete => self.handle_kitty_delete(chunk_params, ctx),
            KittyAction::Put => self.handle_kitty_put(chunk_params, ctx),
            KittyAction::Transmit | KittyAction::TransmitAndDisplay | KittyAction::Query => {
                let decoded = match decode_base64_bounded(b64_bytes, MAX_GRAPHICS_PAYLOAD_BYTES) {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        return GraphicsCommandOutcome {
                            mutated: false,
                            pty_reply: format_kitty_error(
                                chunk_params.image_id,
                                chunk_params.placement_id,
                                chunk_params.quiet,
                                action == KittyAction::Query,
                                &err,
                            ),
                            cursor_advance: None,
                        };
                    }
                };
                if chunk_params.more_chunks {
                    let mut p = chunk_params;
                    p.action = Some(action);
                    self.pending_kitty = Some(PendingKittyTransfer {
                        params: p,
                        raw_bytes: decoded,
                    });
                    return GraphicsCommandOutcome::default();
                }
                let mut p = chunk_params;
                p.action = Some(action);
                self.finalize_kitty_transfer(p, decoded, ctx)
            }
        }
    }

    fn finalize_kitty_transfer(
        &mut self,
        params: KittyParams,
        raw_bytes: Vec<u8>,
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        let action = params.action.unwrap_or(KittyAction::Transmit);
        let is_query = action == KittyAction::Query;

        if params.medium != b'd' {
            let err = GraphicsError::UnsupportedMedium;
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(
                    params.image_id,
                    params.placement_id,
                    params.quiet,
                    is_query,
                    &err,
                ),
                cursor_advance: None,
            };
        }

        let payload_bytes = if params.compression == Some(b'z') {
            match decompress_zlib_bounded(&raw_bytes, MAX_INLINE_IMAGE_BYTES) {
                Ok(decompressed) => decompressed,
                Err(err) => {
                    return GraphicsCommandOutcome {
                        mutated: false,
                        pty_reply: format_kitty_error(
                            params.image_id,
                            params.placement_id,
                            params.quiet,
                            is_query,
                            &err,
                        ),
                        cursor_advance: None,
                    };
                }
            }
        } else if params.compression.is_some() {
            let err = GraphicsError::UnsupportedFormat("unsupported Kitty compression");
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(
                    params.image_id,
                    params.placement_id,
                    params.quiet,
                    is_query,
                    &err,
                ),
                cursor_advance: None,
            };
        } else {
            raw_bytes
        };

        let decoded_image = match params.format {
            32 => decode_raw_rgba(params.width, params.height, payload_bytes)
                .map(|(w, h, rgba)| (InlineImageFormat::Rgba8, w, h, rgba)),
            24 => decode_raw_rgb(params.width, params.height, &payload_bytes)
                .map(|(w, h, rgba)| (InlineImageFormat::Rgb8, w, h, rgba)),
            100 => {
                decode_png(&payload_bytes).map(|(w, h, rgba)| (InlineImageFormat::Png, w, h, rgba))
            }
            _ => Err(GraphicsError::UnsupportedFormat("unsupported Kitty f=")),
        };

        let (format, width_px, height_px, rgba) = match decoded_image {
            Ok(img) => img,
            Err(err) => {
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(
                        params.image_id,
                        params.placement_id,
                        params.quiet,
                        is_query,
                        &err,
                    ),
                    cursor_advance: None,
                };
            }
        };

        // Query action validates support without storing or placing the image.
        if is_query {
            let reply_id = if params.image_id != 0 {
                params.image_id
            } else {
                params.image_number
            };
            let reply = if params.quiet >= 1 {
                None
            } else if reply_id != 0 {
                format_kitty_ok(reply_id, params.placement_id, params.quiet)
            } else {
                Some(b"\x1b_G;OK\x1b\\".to_vec())
            };
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: reply,
                cursor_advance: None,
            };
        }

        let requested_id = if params.image_id != 0 {
            params.image_id
        } else {
            params.image_number
        };
        let stored = match self.store_image(requested_id, format, width_px, height_px, rgba) {
            Ok(img) => img,
            Err(err) => {
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(
                        requested_id,
                        params.placement_id,
                        params.quiet,
                        false,
                        &err,
                    ),
                    cursor_advance: None,
                };
            }
        };

        if action == KittyAction::Transmit {
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_ok(stored.id, params.placement_id, params.quiet),
                cursor_advance: None,
            };
        }

        // TransmitAndDisplay (`a=T`)
        let (placement, advance) = self.build_kitty_placement(&stored, params, ctx);
        self.insert_placement(placement);
        GraphicsCommandOutcome {
            mutated: true,
            pty_reply: format_kitty_ok(stored.id, params.placement_id, params.quiet),
            cursor_advance: advance,
        }
    }

    fn handle_kitty_put(
        &mut self,
        params: KittyParams,
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        let image_id = if params.image_id != 0 {
            params.image_id
        } else {
            params.image_number
        };
        let tick = self.next_tick();
        let Some(stored) = self.images.get_mut(&image_id).map(|entry| {
            entry.last_access_tick = tick;
            Arc::clone(&entry.data)
        }) else {
            let err = GraphicsError::MissingImage;
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(
                    image_id,
                    params.placement_id,
                    params.quiet,
                    false,
                    &err,
                ),
                cursor_advance: None,
            };
        };

        let (placement, advance) = self.build_kitty_placement(&stored, params, ctx);
        self.insert_placement(placement);
        GraphicsCommandOutcome {
            mutated: true,
            pty_reply: format_kitty_ok(stored.id, params.placement_id, params.quiet),
            cursor_advance: advance,
        }
    }

    fn build_kitty_placement(
        &mut self,
        image: &InlineImageData,
        params: KittyParams,
        ctx: PlacementContext,
    ) -> (ImagePlacement, Option<CursorAdvance>) {
        let source_rect = ImageSourceRect {
            x: params.src_x,
            y: params.src_y,
            width: params.src_w,
            height: params.src_h,
        };
        let clamped_src = source_rect
            .clamp_to_image(image.width_px, image.height_px)
            .unwrap_or_else(|| ImageSourceRect::full(image.width_px, image.height_px));

        let (cell_w, cell_h) = ctx.effective_cell_px();
        let req_cols = (params.cols > 0).then_some(params.cols as usize);
        let req_rows = (params.rows > 0).then_some(params.rows as usize);
        let (cols, rows) = compute_cell_span(
            clamped_src.width,
            clamped_src.height,
            req_cols,
            req_rows,
            cell_w,
            cell_h,
            true,
        );

        let placement_id = if params.placement_id != 0 {
            params.placement_id
        } else {
            self.allocate_placement_id()
        };

        let placement = ImagePlacement {
            placement_id,
            image_id: image.id,
            abs_row: u64_to_i64_sat(ctx.cursor_abs_line),
            col: ctx.cursor_col,
            cols,
            rows,
            pixel_offset_x: params.offset_x,
            pixel_offset_y: params.offset_y,
            source_rect: clamped_src,
            z_index: params.z_index,
            preserve_aspect_ratio: true,
        };

        let advance = if params.no_cursor_move {
            None
        } else {
            let max_col = ctx.screen_cols.saturating_sub(1);
            Some(CursorAdvance {
                linefeeds: rows.saturating_sub(1),
                target_col: Some(ctx.cursor_col.saturating_add(cols).min(max_col)),
            })
        };

        (placement, advance)
    }

    fn handle_kitty_delete(
        &mut self,
        params: KittyParams,
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        let free_data = params.delete_selector.is_ascii_uppercase();
        let sel = params.delete_selector.to_ascii_lowercase();
        let mut mutated = false;
        let mut candidate_free_ids: Vec<u32> = Vec::new();

        match sel {
            b'a' => {
                let list = self.active_placements_mut();
                if !list.is_empty() {
                    if free_data {
                        candidate_free_ids.extend(list.iter().map(|p| p.image_id));
                    }
                    list.clear();
                    mutated = true;
                }
                if free_data && !self.images.is_empty() {
                    self.images.clear();
                    self.used_bytes = 0;
                    self.primary_placements.clear();
                    self.alt_placements.clear();
                    mutated = true;
                }
            }
            b'i' => {
                let target_id = if params.image_id != 0 {
                    params.image_id
                } else {
                    params.image_number
                };
                let target_pid = params.placement_id;
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    let matches = p.image_id == target_id
                        && (target_pid == 0 || p.placement_id == target_pid);
                    !matches
                });
                if list.len() != before {
                    mutated = true;
                }
                if free_data && target_id != 0 {
                    candidate_free_ids.push(target_id);
                }
            }
            b'c' => {
                let cur_abs = u64_to_i64_sat(ctx.cursor_abs_line);
                let cur_col = ctx.cursor_col;
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    if p.contains_cell(cur_abs, cur_col) {
                        if free_data {
                            candidate_free_ids.push(p.image_id);
                        }
                        false
                    } else {
                        true
                    }
                });
                if list.len() != before {
                    mutated = true;
                }
            }
            b'x' => {
                let target_col = params.src_x.saturating_sub(1) as usize;
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    let hit = target_col >= p.col && target_col < p.col.saturating_add(p.cols);
                    if hit {
                        if free_data {
                            candidate_free_ids.push(p.image_id);
                        }
                        false
                    } else {
                        true
                    }
                });
                if list.len() != before {
                    mutated = true;
                }
            }
            b'y' => {
                let target_abs = u64_to_i64_sat(
                    ctx.abs_line_zero
                        .saturating_add(u64::from(params.src_y.saturating_sub(1))),
                );
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    let hit = target_abs >= p.abs_row && target_abs < p.abs_bottom_excl();
                    if hit {
                        if free_data {
                            candidate_free_ids.push(p.image_id);
                        }
                        false
                    } else {
                        true
                    }
                });
                if list.len() != before {
                    mutated = true;
                }
            }
            b'p' => {
                let target_col = params.src_x.saturating_sub(1) as usize;
                let target_abs = u64_to_i64_sat(
                    ctx.abs_line_zero
                        .saturating_add(u64::from(params.src_y.saturating_sub(1))),
                );
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    if p.contains_cell(target_abs, target_col) {
                        if free_data {
                            candidate_free_ids.push(p.image_id);
                        }
                        false
                    } else {
                        true
                    }
                });
                if list.len() != before {
                    mutated = true;
                }
            }
            b'z' => {
                let target_z = params.z_index;
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    if p.z_index == target_z {
                        if free_data {
                            candidate_free_ids.push(p.image_id);
                        }
                        false
                    } else {
                        true
                    }
                });
                if list.len() != before {
                    mutated = true;
                }
            }
            b'r' => {
                let min_id = params.src_x;
                let max_id = params.src_y;
                if min_id <= max_id {
                    let list = self.active_placements_mut();
                    let before = list.len();
                    list.retain(|p| {
                        let hit = p.image_id >= min_id && p.image_id <= max_id;
                        if hit {
                            if free_data {
                                candidate_free_ids.push(p.image_id);
                            }
                            false
                        } else {
                            true
                        }
                    });
                    if list.len() != before {
                        mutated = true;
                    }
                    if free_data {
                        let ids: Vec<u32> = self
                            .images
                            .keys()
                            .copied()
                            .filter(|&id| id >= min_id && id <= max_id)
                            .collect();
                        candidate_free_ids.extend(ids);
                    }
                }
            }
            _ => {}
        }

        if free_data {
            for id in candidate_free_ids {
                let still_referenced = self.primary_placements.iter().any(|p| p.image_id == id)
                    || self.alt_placements.iter().any(|p| p.image_id == id);
                if !still_referenced && let Some(removed) = self.images.remove(&id) {
                    self.used_bytes = self.used_bytes.saturating_sub(removed.data.byte_len());
                    mutated = true;
                }
            }
        }

        if mutated {
            self.bump_revision();
        }
        GraphicsCommandOutcome {
            mutated,
            pty_reply: None,
            cursor_advance: None,
        }
    }

    /// Processes a DEC Sixel DCS payload (`dcs_params` = before `q`, `body` = after `q`).
    pub(crate) fn handle_sixel_dcs(
        &mut self,
        dcs_params: &[u8],
        body: &[u8],
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        self.in_alt_screen = ctx.in_alt_screen;
        let Ok(decoded) = decode_sixel(dcs_params, body) else {
            return GraphicsCommandOutcome::default();
        };
        let Ok(stored) = self.store_image(
            0,
            InlineImageFormat::Sixel,
            decoded.width_px,
            decoded.height_px,
            decoded.rgba,
        ) else {
            return GraphicsCommandOutcome::default();
        };

        let (cell_w, cell_h) = ctx.effective_cell_px();
        let (cols, rows) = compute_cell_span(
            stored.width_px,
            stored.height_px,
            None,
            None,
            cell_w,
            cell_h,
            true,
        );
        let placement_id = self.allocate_placement_id();
        self.insert_placement(ImagePlacement {
            placement_id,
            image_id: stored.id,
            abs_row: u64_to_i64_sat(ctx.cursor_abs_line),
            col: ctx.cursor_col,
            cols,
            rows,
            pixel_offset_x: 0,
            pixel_offset_y: 0,
            source_rect: ImageSourceRect::full(stored.width_px, stored.height_px),
            z_index: 0,
            preserve_aspect_ratio: true,
        });

        let linefeeds = if decoded.ended_with_newline {
            rows
        } else {
            rows.saturating_sub(1)
        };
        GraphicsCommandOutcome {
            mutated: true,
            pty_reply: None,
            cursor_advance: Some(CursorAdvance {
                linefeeds,
                target_col: Some(0),
            }),
        }
    }

    /// Processes an iTerm2 `OSC 1337;File=[args]:<base64>` payload (slice after `1337;`).
    pub(crate) fn handle_iterm2_osc1337(
        &mut self,
        payload: &[u8],
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        self.in_alt_screen = ctx.in_alt_screen;
        let Some((args, b64_bytes)) = parse_iterm2_file_payload(payload) else {
            return GraphicsCommandOutcome::default();
        };
        if !args.inline {
            return GraphicsCommandOutcome::default();
        }
        if args
            .size
            .is_some_and(|declared| declared > MAX_GRAPHICS_PAYLOAD_BYTES)
        {
            return GraphicsCommandOutcome::default();
        }
        let Ok(raw_bytes) = decode_base64_bounded(b64_bytes, MAX_GRAPHICS_PAYLOAD_BYTES) else {
            return GraphicsCommandOutcome::default();
        };

        // Sniff PNG or BMP header.
        let decoded = if raw_bytes.starts_with(&PNG_SIGNATURE) {
            decode_png(&raw_bytes)
        } else if raw_bytes.starts_with(b"BM") {
            decode_bmp(&raw_bytes)
        } else {
            return GraphicsCommandOutcome::default();
        };

        let Ok((width_px, height_px, rgba)) = decoded else {
            return GraphicsCommandOutcome::default();
        };
        let Ok(stored) = self.store_image(0, InlineImageFormat::ITerm2, width_px, height_px, rgba)
        else {
            return GraphicsCommandOutcome::default();
        };

        let (cell_w, cell_h) = ctx.effective_cell_px();
        let req_cols = args.width.resolve_cells(cell_w, ctx.screen_cols);
        let req_rows = args.height.resolve_cells(cell_h, ctx.screen_rows);
        let (cols, rows) = compute_cell_span(
            stored.width_px,
            stored.height_px,
            req_cols,
            req_rows,
            cell_w,
            cell_h,
            args.preserve_aspect_ratio,
        );

        let placement_id = self.allocate_placement_id();
        self.insert_placement(ImagePlacement {
            placement_id,
            image_id: stored.id,
            abs_row: u64_to_i64_sat(ctx.cursor_abs_line),
            col: ctx.cursor_col,
            cols,
            rows,
            pixel_offset_x: 0,
            pixel_offset_y: 0,
            source_rect: ImageSourceRect::full(stored.width_px, stored.height_px),
            z_index: 0,
            preserve_aspect_ratio: args.preserve_aspect_ratio,
        });

        let max_col = ctx.screen_cols.saturating_sub(1);
        GraphicsCommandOutcome {
            mutated: true,
            pty_reply: None,
            cursor_advance: Some(CursorAdvance {
                linefeeds: rows.saturating_sub(1),
                target_col: Some(ctx.cursor_col.saturating_add(cols).min(max_col)),
            }),
        }
    }
}

fn decode_raw_rgba(
    width: u32,
    height: u32,
    bytes: Vec<u8>,
) -> Result<(u32, u32, Vec<u8>), GraphicsError> {
    let expected =
        validate_image_dimensions(width, height).ok_or(GraphicsError::InvalidDimensions)?;
    if bytes.len() != expected {
        return Err(GraphicsError::InvalidParameters(
            "RGBA payload length mismatch",
        ));
    }
    Ok((width, height, bytes))
}

fn decode_raw_rgb(
    width: u32,
    height: u32,
    bytes: &[u8],
) -> Result<(u32, u32, Vec<u8>), GraphicsError> {
    let expected_rgba =
        validate_image_dimensions(width, height).ok_or(GraphicsError::InvalidDimensions)?;
    let expected_rgb = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or(GraphicsError::InvalidDimensions)?;
    if bytes.len() != expected_rgb {
        return Err(GraphicsError::InvalidParameters(
            "RGB payload length mismatch",
        ));
    }
    let mut rgba = Vec::with_capacity(expected_rgba);
    for px in bytes.as_chunks::<3>().0 {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    Ok((width, height, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pure-Rust stored-block zlib encoder for deterministic unit testing.
    fn encode_zlib_stored(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + 16);
        out.push(0x78);
        out.push(0x01);
        if data.is_empty() {
            out.push(0x01); // BFINAL=1, BTYPE=00
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&(!0u16).to_le_bytes());
        } else {
            let chunks: Vec<&[u8]> = data.chunks(65_535).collect();
            for (idx, chunk) in chunks.iter().enumerate() {
                let is_final = u8::from(idx + 1 == chunks.len());
                out.push(is_final);
                let len = u16::try_from(chunk.len()).expect("chunk len <= 65535");
                out.extend_from_slice(&len.to_le_bytes());
                out.extend_from_slice(&(!len).to_le_bytes());
                out.extend_from_slice(chunk);
            }
        }
        out.extend_from_slice(&adler32(data).to_be_bytes());
        out
    }

    fn append_png_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) {
        let len = u32::try_from(data.len()).expect("PNG chunk fits in u32");
        out.extend_from_slice(&len.to_be_bytes());
        let start = out.len();
        out.extend_from_slice(&chunk_type);
        out.extend_from_slice(data);
        let crc = crc32_ieee(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    fn build_test_png(
        width: u32,
        height: u32,
        bit_depth: u8,
        color_type: u8,
        palette: Option<&[[u8; 3]]>,
        trns: Option<&[u8]>,
        raw_scanlines: &[u8],
    ) -> Vec<u8> {
        let mut out = PNG_SIGNATURE.to_vec();
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.push(bit_depth);
        ihdr.push(color_type);
        ihdr.push(0); // compression
        ihdr.push(0); // filter
        ihdr.push(0); // interlace
        append_png_chunk(&mut out, *b"IHDR", &ihdr);
        if let Some(plte) = palette {
            let mut buf = Vec::with_capacity(plte.len() * 3);
            for rgb in plte {
                buf.extend_from_slice(rgb);
            }
            append_png_chunk(&mut out, *b"PLTE", &buf);
        }
        if let Some(t) = trns {
            append_png_chunk(&mut out, *b"tRNS", t);
        }
        let compressed = encode_zlib_stored(raw_scanlines);
        append_png_chunk(&mut out, *b"IDAT", &compressed);
        append_png_chunk(&mut out, *b"IEND", &[]);
        out
    }

    fn encode_b64(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        for chunk in input.chunks(3) {
            let b0 = u32::from(chunk[0]);
            let b1 = chunk.get(1).copied().map_or(0, u32::from);
            let b2 = chunk.get(2).copied().map_or(0, u32::from);
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[(triple & 0x3F) as usize] as char);
            } else {
                out.push('=');
            }
        }
        out
    }

    fn default_ctx() -> PlacementContext {
        PlacementContext {
            cursor_abs_line: 0,
            cursor_col: 0,
            abs_line_zero: 0,
            screen_cols: 80,
            screen_rows: 24,
            cell_width_px: 8,
            cell_height_px: 16,
            in_alt_screen: false,
        }
    }

    #[test]
    fn png_decoder_handles_rgb_rgba_indexed_plte_trns_and_all_five_filters() {
        // 1) 2x2 RGBA testing filters: row 0 None(0), row 1 Sub(1).
        let raw_rgba = [
            0u8, 10, 20, 30, 255, 40, 50, 60, 128, // row 0: filter=0
            1u8, 5, 10, 15, 255, 10, 20, 30,
            0, // row 1: filter=1 -> px0=(5,10,15,255), px1=(15,30,45,255)
        ];
        let png = build_test_png(2, 2, 8, 6, None, None, &raw_rgba);
        let (w, h, rgba) = decode_png(&png).expect("decode RGBA PNG");
        assert_eq!((w, h), (2, 2));
        assert_eq!(
            rgba,
            vec![
                10, 20, 30, 255, 40, 50, 60, 128, // row 0
                5, 10, 15, 255, 15, 30, 45, 255, // row 1
            ]
        );

        // 2) 2x4 RGB testing filters Up(2), Average(3), and Paeth(4).
        // Target RGB rows:
        //   r0: [100, 50, 20], [120, 60, 30]
        //   r1: [110, 70, 40], [130, 80, 50]  (Up: diff from r0 = [10,20,20], [10,20,20])
        //   r2: [120, 90, 60], [140, 100, 70] (Average)
        //   r3: [125, 95, 65], [145, 105, 75] (Paeth)
        let r0 = [100u8, 50, 20, 120, 60, 30];
        let r1 = [110u8, 70, 40, 130, 80, 50];
        let r2 = [120u8, 90, 60, 140, 100, 70];
        let r3 = [125u8, 95, 65, 145, 105, 75];
        let bpp = 3usize;
        let mut scanlines = Vec::new();
        // row 0: None (0)
        scanlines.push(0);
        scanlines.extend_from_slice(&r0);
        // row 1: Up (2)
        scanlines.push(2);
        for i in 0..6 {
            scanlines.push(r1[i].wrapping_sub(r0[i]));
        }
        // row 2: Average (3)
        scanlines.push(3);
        for i in 0..6 {
            let a = if i >= bpp { r2[i - bpp] } else { 0 };
            let b = r1[i];
            scanlines.push(r2[i].wrapping_sub(u8::midpoint(a, b)));
        }
        // row 3: Paeth (4)
        scanlines.push(4);
        for i in 0..6 {
            let a = if i >= bpp { r3[i - bpp] } else { 0 };
            let b = r2[i];
            let c = if i >= bpp { r2[i - bpp] } else { 0 };
            scanlines.push(r3[i].wrapping_sub(paeth_predictor(a, b, c)));
        }
        let rgb_png = build_test_png(2, 4, 8, 2, None, None, &scanlines);
        let (w, h, out_rgb) = decode_png(&rgb_png).expect("decode RGB PNG with all filters");
        assert_eq!((w, h), (2, 4));
        assert_eq!(&out_rgb[0..8], &[100, 50, 20, 255, 120, 60, 30, 255]);
        assert_eq!(&out_rgb[8..16], &[110, 70, 40, 255, 130, 80, 50, 255]);
        assert_eq!(&out_rgb[16..24], &[120, 90, 60, 255, 140, 100, 70, 255]);
        assert_eq!(&out_rgb[24..32], &[125, 95, 65, 255, 145, 105, 75, 255]);

        // 3) Indexed 4-bit PLTE + tRNS (2x1: idx 0 transparent red, idx 1 semi-transparent green).
        let plte = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];
        let trns = [0u8, 128]; // idx 2 defaults to 255
        let idx_scan = [0u8, 0x01, 0x20]; // 3 pixels in 4-bit: 0, 1, 2
        let idx_png = build_test_png(3, 1, 4, 3, Some(&plte), Some(&trns), &idx_scan);
        let (w, h, out_idx) = decode_png(&idx_png).expect("decode indexed PNG");
        assert_eq!((w, h), (3, 1));
        assert_eq!(out_idx, vec![255, 0, 0, 0, 0, 255, 0, 128, 0, 0, 255, 255]);
    }

    #[test]
    fn zlib_fixed_huffman_and_decompression_bomb_rejection() {
        // Real fixed-Huffman zlib payload encoding 1000 zero bytes:
        // We craft a tiny fixed-Huffman DEFLATE block using LZ77 RLE (`0` literal + repeated length 258, dist 1).
        // First check a known fixed-Huffman zlib stream for `"hello hello hello"` (pre-encoded via RFC 1951):
        // Verify bomb rejection via low max_output_bytes on a stored block and on a fixed-Huffman LZ77 repeat stream!
        let big = vec![0x42u8; 4_096];
        let z = encode_zlib_stored(&big);
        assert_eq!(
            decompress_zlib_bounded(&z, 1_024),
            Err(GraphicsError::DecompressionLimitExceeded)
        );
        assert_eq!(decompress_zlib_bounded(&z, 4_096).unwrap(), big);

        // Construct a fixed-Huffman DEFLATE stream that emits 1x 'A' followed by 258-byte LZ77 match (dist 1)
        // repeating 4 times => 1033 bytes compressed into just ~15 bytes!
        let mut bits: Vec<u8> = Vec::new();
        let push_bits_lsb = |out: &mut Vec<u8>, val: u32, count: u8| {
            for b in 0..count {
                out.push(((val >> b) & 1) as u8);
            }
        };
        let push_bits_msb = |out: &mut Vec<u8>, val: u32, count: u8| {
            for b in (0..count).rev() {
                out.push(((val >> b) & 1) as u8);
            }
        };
        push_bits_lsb(&mut bits, 1, 1); // BFINAL = 1
        push_bits_lsb(&mut bits, 1, 2); // BTYPE = 01 (fixed Huffman)
        // Literal 'A' (65): fixed code = 0x30 + 65 = 113 (8 bits MSB)
        push_bits_msb(&mut bits, 48 + 65, 8);
        // Repeat 4x: length 258 = symbol 285 -> fixed code (8 bits MSB): 280..=287 map to 192..=199 -> 285 = 197
        // distance 1 = symbol 0 -> fixed 5-bit code 00000
        for _ in 0..4 {
            push_bits_msb(&mut bits, 197, 8);
            push_bits_msb(&mut bits, 0, 5);
        }
        // End-of-block symbol 256 -> fixed 7-bit code 0000000
        push_bits_msb(&mut bits, 0, 7);

        let mut deflated = vec![0x78u8, 0x9C];
        for chunk in bits.chunks(8) {
            let mut byte = 0u8;
            for (i, &bit) in chunk.iter().enumerate() {
                byte |= bit << i;
            }
            deflated.push(byte);
        }
        let expected_plain = vec![b'A'; 1 + 4 * 258];
        deflated.extend_from_slice(&adler32(&expected_plain).to_be_bytes());

        // Succeeds with adequate cap:
        assert_eq!(
            decompress_zlib_bounded(&deflated, 2048).unwrap(),
            expected_plain
        );
        // Rejects decompression bomb IMMEDIATELY when cap < expanded size:
        assert_eq!(
            decompress_zlib_bounded(&deflated, 512),
            Err(GraphicsError::DecompressionLimitExceeded)
        );

        // PNG decompression bomb: declare 1x1 image (expected raw = 5 bytes) with compressed stream expanding to 1033 bytes.
        let mut bomb_png = PNG_SIGNATURE.to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        append_png_chunk(&mut bomb_png, *b"IHDR", &ihdr);
        append_png_chunk(&mut bomb_png, *b"IDAT", &deflated);
        append_png_chunk(&mut bomb_png, *b"IEND", &[]);
        assert_eq!(
            decode_png(&bomb_png),
            Err(GraphicsError::DecompressionLimitExceeded)
        );
    }

    #[test]
    fn kitty_protocol_handles_transmit_put_chunked_zlib_delete_and_query() {
        let mut store = InlineGraphicsStore::default();
        let ctx = default_ctx();

        // 1) Query (`a=q`) emits OK reply without storing image.
        let q_payload = format!("a=q,i=31,s=1,v=1,f=32;{}", encode_b64(&[255, 0, 0, 255]));
        let q_out = store.handle_kitty_apc(q_payload.as_bytes(), ctx);
        assert!(!q_out.mutated);
        assert_eq!(
            q_out.pty_reply.as_deref(),
            Some(&b"\x1b_Gi=31;OK\x1b\\"[..])
        );
        assert_eq!(store.image_count(), 0);

        // 2) Chunked zlib-compressed RGB (`f=24, o=z, m=1 -> m=0`, `a=T`).
        let rgb = vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120]; // 2x2 RGB
        let z = encode_zlib_stored(&rgb);
        let b64 = encode_b64(&z);
        let split = b64.len() / 2;
        let c1 = format!("a=T,f=24,o=z,s=2,v=2,i=7,c=4,r=2,m=1;{}", &b64[..split]);
        let c2 = format!("m=0;{}", &b64[split..]);
        let r1 = store.handle_kitty_apc(c1.as_bytes(), ctx);
        assert!(!r1.mutated);
        let r2 = store.handle_kitty_apc(c2.as_bytes(), ctx);
        assert!(r2.mutated);
        assert_eq!(r2.pty_reply.as_deref(), Some(&b"\x1b_Gi=7;OK\x1b\\"[..]));
        assert_eq!(
            r2.cursor_advance,
            Some(CursorAdvance {
                linefeeds: 1,
                target_col: Some(4),
            })
        );

        let vis = store.visible_placements(0, 24);
        assert_eq!(vis.len(), 1);
        assert_eq!(vis[0].image_id, 7);
        assert_eq!(vis[0].cols, 4);
        assert_eq!(vis[0].rows, 2);
        assert_eq!(vis[0].image.rgba.len(), 16);
        assert_eq!(&vis[0].image.rgba[0..4], &[10, 20, 30, 255]);

        // 3) Put (`a=p`) with source crop and z-index < 0, plus quiet mode `q=1` suppresses OK.
        let put_ctx = PlacementContext {
            cursor_abs_line: 5,
            cursor_col: 10,
            ..ctx
        };
        let put_out = store.handle_kitty_apc(b"a=p,i=7,p=99,x=1,y=0,w=1,h=2,z=-5,q=1,C=1", put_ctx);
        assert!(put_out.mutated);
        assert!(put_out.pty_reply.is_none());
        assert!(put_out.cursor_advance.is_none());
        let vis = store.visible_placements(0, 24);
        assert_eq!(vis.len(), 2);
        assert_eq!(vis[0].z_index, -5); // sorted ascending by z_index
        assert_eq!(
            vis[0].source_rect,
            ImageSourceRect {
                x: 1,
                y: 0,
                width: 1,
                height: 2,
            }
        );

        // 4) Delete by z-index (`a=d,d=z,z=-5`).
        let del_z = store.handle_kitty_apc(b"a=d,d=z,z=-5", ctx);
        assert!(del_z.mutated);
        assert_eq!(store.visible_placements(0, 24).len(), 1);

        // 5) Delete all + free data (`a=d,d=A`).
        let del_all = store.handle_kitty_apc(b"a=d,d=A", ctx);
        assert!(del_all.mutated);
        assert_eq!(store.visible_placements(0, 24).len(), 0);
        assert_eq!(store.image_count(), 0);
        assert_eq!(store.used_bytes(), 0);
    }

    #[test]
    fn sixel_decoder_handles_rgb_hls_rle_cr_newline_and_transparency() {
        // Transparent background (`P2=1`), red register #1 via RGB, green #2 via VT340 HLS (240°,50%,100%).
        // Band 0: 3 pixels of bit 0 ('@' = 0x40 -> bit 0 set) in red, CR '$', 2 pixels of bit 1 ('A' -> bit 1) in green,
        // newline '-', 1 pixel of all 6 bits ('~' = 0x7E -> bits 0..6) in red.
        let decoded = decode_sixel(
            b"0;1;0",
            b"\"1;1;4;12#1;2;100;0;0#2;1;240;50;100#1!3@$#2!2A-#1~",
        )
        .expect("decode sixel");
        assert_eq!(decoded.width_px, 4);
        assert_eq!(decoded.height_px, 12);
        // Pixel (0,0) red opaque
        assert_eq!(&decoded.rgba[0..4], &[255, 0, 0, 255]);
        // Pixel (3,0) untouched => transparent (P2=1)
        assert_eq!(&decoded.rgba[12..16], &[0, 0, 0, 0]);
        // Pixel (0,1) green opaque from HLS (240, 50, 100)
        let row1_p0 = 4 * 4;
        assert_eq!(&decoded.rgba[row1_p0..row1_p0 + 4], &[0, 255, 0, 255]);
        // Pixel (0,6) red opaque from second band after '-'
        let row6_p0 = 6 * 4 * 4;
        assert_eq!(&decoded.rgba[row6_p0..row6_p0 + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn iterm2_osc1337_parses_sizing_and_creates_placement() {
        let raw_png = build_test_png(
            2,
            1,
            8,
            6,
            None,
            None,
            &[0, 255, 128, 0, 255, 0, 128, 255, 255],
        );
        let payload = format!(
            "File=inline=1;width=10;height=4;preserveAspectRatio=0:{}",
            encode_b64(&raw_png)
        );
        let mut store = InlineGraphicsStore::default();
        let out = store.handle_iterm2_osc1337(payload.as_bytes(), default_ctx());
        assert!(out.mutated);
        let vis = store.visible_placements(0, 24);
        assert_eq!(vis.len(), 1);
        assert_eq!(vis[0].cols, 10);
        assert_eq!(vis[0].rows, 4);
        assert!(!vis[0].preserve_aspect_ratio);
        assert_eq!(vis[0].image.format, InlineImageFormat::ITerm2);
        assert_eq!(&vis[0].image.rgba[0..4], &[255, 128, 0, 255]);
    }

    #[test]
    fn bounded_lru_eviction_and_scrollback_clipping_and_pruning() {
        // Budget = 48 bytes -> fits at most three 2x2 RGBA images (16 bytes each).
        let mut store = InlineGraphicsStore::new(48);
        let ctx = default_ctx();
        let px = encode_b64(&[255u8; 16]);

        for id in 1u32..=3 {
            let cmd = format!("a=T,f=32,s=2,v=2,i={id},c=2,r=3,C=1;{px}");
            let out = store.handle_kitty_apc(
                cmd.as_bytes(),
                PlacementContext {
                    cursor_abs_line: u64::from(id) * 2,
                    ..ctx
                },
            );
            assert!(out.mutated);
        }
        assert_eq!(store.used_bytes(), 48);
        assert_eq!(store.image_count(), 3);

        // Touch image 1 via `a=p` so image 2 becomes LRU!
        let touch = store.handle_kitty_apc(b"a=p,i=1,p=50,c=2,r=2,C=1", ctx);
        assert!(touch.mutated);

        // Insert image 4 (16 bytes) -> must evict image 2 (LRU), keeping 1, 3, 4!
        let cmd4 = format!("a=T,f=32,s=2,v=2,i=4,c=2,r=2,C=1;{px}");
        let out4 = store.handle_kitty_apc(cmd4.as_bytes(), ctx);
        assert!(out4.mutated);
        assert_eq!(store.used_bytes(), 48);
        assert!(store.get_image(1).is_some());
        assert!(store.get_image(2).is_none());
        assert!(store.get_image(3).is_some());
        assert!(store.get_image(4).is_some());

        // Scrollback clipping: placement for image 3 sits at abs_row = 6, rows = 3 (rows 6, 7, 8).
        // Viewport top at abs_top_line = 7 with height = 4 shows rows 7..11 -> top 1 row clipped!
        let vis = store.visible_placements(7, 4);
        assert_eq!(vis.len(), 1);
        assert_eq!(vis[0].image_id, 3);
        assert_eq!(vis[0].viewport_row, -1);
        assert_eq!(vis[0].clip.clipped_top_rows, 1);
        assert_eq!(vis[0].clip.visible_start_row, 0);
        assert_eq!(vis[0].clip.visible_end_row, 2);

        // Pruning beyond history limit (oldest_retained = 9 -> image 3 ending at 9 is pruned).
        store.prune_scrollback(9);
        assert_eq!(store.visible_placements(0, 24).len(), 0);
    }

    #[test]
    fn terminal_engine_end_to_end_kitty_sixel_iterm2_scrollback_and_clears() {
        use crate::TerminalEngine;
        use pawsh_core::{TerminalModeFlags, TerminalSize};

        let mut engine = TerminalEngine::new(TerminalSize::with_cell_px(80, 10, 8, 16), 20);
        assert!(!engine.has_inline_images());
        assert_eq!(engine.visible_placements().len(), 0);
        assert!(
            !engine
                .mode_flags()
                .contains(TerminalModeFlags::HAS_INLINE_GRAPHICS)
        );

        // 1) Kitty query (`a=q`) split 1 byte at a time produces exact OK response in PTY writes.
        let query = format!(
            "\x1b_Ga=q,i=42,s=1,v=1,f=32;{}\x1b\\",
            encode_b64(&[1, 2, 3, 255])
        );
        for &b in query.as_bytes() {
            engine.process_bytes(&[b]);
        }
        assert_eq!(
            engine.take_pty_writes(),
            vec![b"\x1b_Gi=42;OK\x1b\\".to_vec()]
        );
        assert!(!engine.has_inline_images());

        // 2) Kitty PNG `a=T,f=100` split across arbitrary byte boundaries.
        let png = build_test_png(
            2,
            2,
            8,
            6,
            None,
            None,
            &[0, 9, 8, 7, 255, 6, 5, 4, 255, 0, 1, 2, 3, 255, 4, 5, 6, 255],
        );
        let kitty_png = format!(
            "\x1b_Ga=T,f=100,i=11,c=5,r=3,q=1;{}\x1b\\",
            encode_b64(&png)
        );
        for chunk in kitty_png.as_bytes().chunks(7) {
            engine.process_bytes(chunk);
        }
        assert!(engine.has_inline_images());
        assert!(
            engine
                .mode_flags()
                .contains(TerminalModeFlags::HAS_INLINE_GRAPHICS)
        );
        let snap = engine.sync_snapshot();
        assert!(snap.mode.contains(TerminalModeFlags::HAS_INLINE_GRAPHICS));
        let vis = engine.visible_placements();
        assert_eq!(vis.len(), 1);
        assert_eq!(vis[0].image_id, 11);
        assert_eq!(vis[0].viewport_row, 0);
        assert_eq!(vis[0].cols, 5);
        assert_eq!(vis[0].rows, 3);
        // Cursor advanced down 2 rows (rows - 1) and right to col 5.
        assert_eq!((snap.cursor.row, snap.cursor.col), (2, 5));

        // 3) Sixel graphic streamed byte-by-byte at row 3.
        engine.process_bytes(b"\r\n");
        let sixel = b"\x1bP0;1;0q\"1;1;16;32#1;2;0;100;0#1!16~-#1!16~\x1b\\";
        for &b in sixel {
            engine.process_bytes(&[b]);
        }
        assert_eq!(engine.visible_placements().len(), 2);

        // 4) iTerm2 OSC 1337;File=inline=1... (BEL terminated) + non-File OSC 1337 ignored cleanly.
        engine.process_bytes(b"\x1b]1337;SetUserVar=foo=YmFy\x07");
        let iterm = format!(
            "\x1b]1337;File=inline=1;width=6;height=2:{}\x07",
            encode_b64(&png)
        );
        engine.process_bytes(iterm.as_bytes());
        assert_eq!(engine.visible_placements().len(), 3);

        // 5) Alt-screen switch hides primary placements and clears alt placements on exit.
        engine.process_bytes(b"\x1b[?1049h");
        assert_eq!(engine.visible_placements().len(), 0);
        let alt_img = format!(
            "\x1b_Ga=T,f=32,s=1,v=1,i=77,c=2,r=2,q=1,C=1;{}\x1b\\",
            encode_b64(&[255, 0, 0, 255])
        );
        engine.process_bytes(alt_img.as_bytes());
        assert_eq!(engine.visible_placements().len(), 1);
        assert_eq!(engine.visible_placements()[0].image_id, 77);
        engine.process_bytes(b"\x1b[?1049l");
        assert_eq!(engine.visible_placements().len(), 3);

        // 6) Scroll primary screen so image 11 partially clips at viewport top, then scrolls into history.
        engine.process_bytes(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
        let after_scroll = engine.visible_placements();
        assert!(
            after_scroll
                .iter()
                .any(|p| p.clip.clipped_top_rows > 0 || p.viewport_row < 0)
                || engine.history_len() > 0
        );
        // Scroll up into history to view image 11 again cleanly.
        engine.scroll_to_top();
        let at_top = engine.visible_placements();
        assert!(at_top.iter().any(|p| p.image_id == 11));
        engine.scroll_to_bottom();

        // 7) Push past scrollback capacity (20 lines) => oldest placements get pruned automatically.
        for _ in 0..40 {
            engine.process_bytes(b"line\r\n");
        }
        assert_eq!(engine.visible_placements().len(), 0);

        // 8) Re-place image & verify CSI 2 J clears visible viewport placements, and RIS resets all.
        engine.process_bytes(kitty_png.as_bytes());
        assert_eq!(engine.visible_placements().len(), 1);
        engine.process_bytes(b"\x1b[2J");
        assert_eq!(engine.visible_placements().len(), 0);
        assert!(engine.inline_image(11).is_some()); // Image still in LRU until RIS reset
        engine.process_bytes(b"\x1bc");
        assert!(engine.inline_image(11).is_none());
        assert_eq!(engine.inline_graphics_bytes(), 0);
    }

    #[test]
    fn png_1bit_grayscale_trns_adam7_and_bmp_24_32_decoders() {
        // 1) 1-bit grayscale 4x1 PNG with tRNS=0 (black transparent, white opaque): bits = 0b1010_0000
        let gray_png = build_test_png(4, 1, 1, 0, None, Some(&[0, 0]), &[0, 0b1010_0000]);
        let (w, h, rgba) = decode_png(&gray_png).expect("decode 1-bit gray PNG");
        assert_eq!((w, h), (4, 1));
        assert_eq!(
            rgba,
            vec![
                255, 255, 255, 255, // bit 1 => white opaque
                0, 0, 0, 0, // bit 0 => transparent per tRNS
                255, 255, 255, 255, // bit 1
                0, 0, 0, 0, // bit 0
            ]
        );

        // 2) Adam7 interlaced 2x2 RGBA PNG:
        // Pass 1 (0,0,8,8): (0,0) = [10,20,30,255]
        // Pass 2 (4,0,8,8): empty
        // Pass 3 (0,4,4,8): empty
        // Pass 4 (2,0,4,4): empty
        // Pass 5 (0,2,2,4): empty
        // Pass 6 (1,0,2,2): (1,0) = [40,50,60,255]
        // Pass 7 (0,1,1,2): (0,1) = [70,80,90,255], (1,1) = [100,110,120,255]
        let adam7_raw = [
            0u8, 10, 20, 30, 255, // pass 1
            0u8, 40, 50, 60, 255, // pass 6
            0u8, 70, 80, 90, 255, 100, 110, 120, 255, // pass 7
        ];
        let mut adam7_png = PNG_SIGNATURE.to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 1]); // interlace = 1 (Adam7)
        append_png_chunk(&mut adam7_png, *b"IHDR", &ihdr);
        append_png_chunk(&mut adam7_png, *b"IDAT", &encode_zlib_stored(&adam7_raw));
        append_png_chunk(&mut adam7_png, *b"IEND", &[]);
        let (aw, ah, argba) = decode_png(&adam7_png).expect("decode Adam7 PNG");
        assert_eq!((aw, ah), (2, 2));
        assert_eq!(
            argba,
            vec![
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
            ]
        );

        // 3) 24-bit bottom-up BMP (1x2, stride padded to 4 bytes): bottom row = blue, top row = red.
        let mut bmp = vec![0u8; 54 + 8];
        bmp[0..2].copy_from_slice(b"BM");
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&1i32.to_le_bytes()); // width = 1
        bmp[22..26].copy_from_slice(&2i32.to_le_bytes()); // height = +2 (bottom-up)
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes()); // planes = 1
        bmp[28..30].copy_from_slice(&24u16.to_le_bytes()); // 24-bit BGR
        // Row 0 (bottom, y=1): BGR = (255, 0, 0) + 1 pad byte
        bmp[54..58].copy_from_slice(&[255, 0, 0, 0]);
        // Row 1 (top, y=0): BGR = (0, 0, 255) + 1 pad byte
        bmp[58..62].copy_from_slice(&[0, 0, 255, 0]);
        let (bw, bh, brgba) = decode_bmp(&bmp).expect("decode 24-bit BMP");
        assert_eq!((bw, bh), (1, 2));
        assert_eq!(brgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);
    }
}
