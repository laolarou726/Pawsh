//! Pure-Rust ZMODEM wire codec: constants, header framing (`ZHEX`, `ZBIN`, `ZBIN32`),
//! `ZDLE` escaping/unescaping, data subpacket CRC-16/CRC-32 encoding, `ZFILE` metadata
//! parsing/formatting, and fuzz-ready decoders.

use crate::transfer::util::{
    TransferError, crc16_xmodem, crc16_xmodem_update, crc32_ieee, crc32_ieee_update,
};

// ---------------------------------------------------------------------------
// ZMODEM Wire Constants
// ---------------------------------------------------------------------------

pub const ZPAD: u8 = b'*'; // 0x2A
pub const ZDLE: u8 = 0x18; // CAN
pub const ZDLEE: u8 = ZDLE ^ 0x40; // 0x58
pub const ZBIN: u8 = b'A'; // 0x41 (16-bit CRC binary header)
pub const ZHEX: u8 = b'B'; // 0x42 (16-bit CRC hex header)
pub const ZBIN32: u8 = b'C'; // 0x43 (32-bit CRC binary header)

pub const ZCRCE: u8 = b'h'; // 0x68: CRC next, frame ends, header follows
pub const ZCRCG: u8 = b'i'; // 0x69: CRC next, frame continues nonstop
pub const ZCRCQ: u8 = b'j'; // 0x6A: CRC next, frame continues, ZACK expected
pub const ZCRCW: u8 = b'k'; // 0x6B: CRC next, ZACK expected, end of frame
pub const ZRUB0: u8 = b'l'; // 0x6C: escaped 0x7F
pub const ZRUB1: u8 = b'm'; // 0x6D: escaped 0xFF

pub const XON: u8 = 0x11;
pub const XOFF: u8 = 0x13;

/// `ZRINIT` capability bit in `ZF0`: receiver can send and receive in full duplex.
pub const CANFDX: u8 = 0x01;
/// `ZRINIT` capability bit in `ZF0`: receiver can overlap I/O.
pub const CANOVIO: u8 = 0x02;
/// `ZRINIT` capability bit in `ZF0`: receiver supports 32-bit CRC (`ZBIN32`).
pub const CANFC32: u8 = 0x20;

/// Exact 10-byte ZMODEM cancel sequence (`5× CAN` + `5× BS`) transmitted on user cancel/abort.
pub const ZCAN_SEQ: [u8; 10] = [0x18, 0x18, 0x18, 0x18, 0x18, 0x08, 0x08, 0x08, 0x08, 0x08];

/// Hard upper bound on a single ZMODEM data subpacket payload (`64 KiB`).
pub const MAX_ZMODEM_SUBPACKET_LEN: usize = 64 * 1024;

/// Hard upper bound on a `ZFILE` / `ZSINIT` metadata subpacket (`4 KiB`).
pub const MAX_ZMODEM_FILE_META_LEN: usize = 4096;

/// Maximum non-header junk bytes skipped while scanning for the next frame header.
pub(crate) const MAX_HEADER_SCAN_BYTES: usize = 64 * 1024;

/// Wire encoding of a ZMODEM frame header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZmodemEncoding {
    Hex,
    Bin16,
    Bin32,
}

/// ZMODEM frame types per Forsberg specification / `lrzsz`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ZmodemFrameType {
    RqInit = 0,
    RInit = 1,
    SInit = 2,
    Ack = 3,
    File = 4,
    Skip = 5,
    Nak = 6,
    Abort = 7,
    Fin = 8,
    RPos = 9,
    Data = 10,
    Eof = 11,
    FErr = 12,
    Crc = 13,
    Challenge = 14,
    Compl = 15,
    Can = 16,
    FreeCnt = 17,
    Command = 18,
    Stderr = 19,
}

impl ZmodemFrameType {
    /// Converts a raw wire byte into a known [`ZmodemFrameType`].
    #[must_use]
    pub const fn from_u8(val: u8) -> Option<Self> {
        match val {
            0 => Some(Self::RqInit),
            1 => Some(Self::RInit),
            2 => Some(Self::SInit),
            3 => Some(Self::Ack),
            4 => Some(Self::File),
            5 => Some(Self::Skip),
            6 => Some(Self::Nak),
            7 => Some(Self::Abort),
            8 => Some(Self::Fin),
            9 => Some(Self::RPos),
            10 => Some(Self::Data),
            11 => Some(Self::Eof),
            12 => Some(Self::FErr),
            13 => Some(Self::Crc),
            14 => Some(Self::Challenge),
            15 => Some(Self::Compl),
            16 => Some(Self::Can),
            17 => Some(Self::FreeCnt),
            18 => Some(Self::Command),
            19 => Some(Self::Stderr),
            _ => None,
        }
    }
}

/// Decoded 5-byte ZMODEM header (`frame_type` + 4 flag/position parameter bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZmodemFrame {
    pub encoding: ZmodemEncoding,
    pub frame_type: ZmodemFrameType,
    pub params: [u8; 4],
}

impl ZmodemFrame {
    /// Constructs a position-bearing header (`ZRPOS`, `ZDATA`, `ZEOF`, `ZACK`, `ZCOMPL`).
    /// ZMODEM stores 32-bit positions little-endian (`ZP0`..`ZP3`).
    #[must_use]
    pub const fn with_position(
        encoding: ZmodemEncoding,
        frame_type: ZmodemFrameType,
        pos: u32,
    ) -> Self {
        Self {
            encoding,
            frame_type,
            params: pos.to_le_bytes(),
        }
    }

    /// Constructs a flag-bearing header (`ZRINIT`, `ZFILE`, `ZSINIT`).
    /// ZMODEM lays out flags `[ZF3, ZF2, ZF1, ZF0]`.
    #[must_use]
    pub const fn with_flags(
        encoding: ZmodemEncoding,
        frame_type: ZmodemFrameType,
        zf0: u8,
        zf1: u8,
        zf2: u8,
        zf3: u8,
    ) -> Self {
        Self {
            encoding,
            frame_type,
            params: [zf3, zf2, zf1, zf0],
        }
    }

    /// Constructs a standard `ZRINIT` hex header advertising full-duplex, overlap I/O, and CRC-32.
    #[must_use]
    pub const fn zrinit_default() -> Self {
        Self::with_flags(
            ZmodemEncoding::Hex,
            ZmodemFrameType::RInit,
            CANFDX | CANOVIO | CANFC32,
            0,
            0,
            0,
        )
    }

    /// Constructs a synthetic `ZCAN` frame used when 5 consecutive `ZDLE` bytes are received.
    #[must_use]
    pub const fn zcan() -> Self {
        Self {
            encoding: ZmodemEncoding::Hex,
            frame_type: ZmodemFrameType::Can,
            params: [0; 4],
        }
    }

    /// Interprets `params` as a little-endian 32-bit ZMODEM position (`ZP0..ZP3`).
    #[inline]
    #[must_use]
    pub const fn position(self) -> u32 {
        u32::from_le_bytes(self.params)
    }

    /// Returns flag byte `ZF0` (`params[3]`).
    #[inline]
    #[must_use]
    pub const fn zf0(self) -> u8 {
        self.params[3]
    }

    /// Returns `true` when this header uses 32-bit CRC (`ZBIN32`).
    #[inline]
    #[must_use]
    pub const fn uses_crc32(self) -> bool {
        matches!(self.encoding, ZmodemEncoding::Bin32)
    }

    /// Encodes this header onto the wire in exact `lrzsz`-compatible format.
    #[must_use]
    pub fn encode(self) -> Vec<u8> {
        let header = [
            self.frame_type as u8,
            self.params[0],
            self.params[1],
            self.params[2],
            self.params[3],
        ];
        match self.encoding {
            ZmodemEncoding::Hex => {
                let crc = crc16_xmodem(&header);
                let [crc_hi, crc_lo] = crc.to_be_bytes();
                let mut out = Vec::with_capacity(22);
                out.push(ZPAD);
                out.push(ZPAD);
                out.push(ZDLE);
                out.push(ZHEX);
                for &b in &header {
                    push_hex_byte(b, &mut out);
                }
                push_hex_byte(crc_hi, &mut out);
                push_hex_byte(crc_lo, &mut out);
                out.push(b'\r');
                out.push(0x8A); // lrzsz parity-set LF
                if !matches!(self.frame_type, ZmodemFrameType::Ack | ZmodemFrameType::Fin) {
                    out.push(XON);
                }
                out
            }
            ZmodemEncoding::Bin16 => {
                let crc = crc16_xmodem(&header);
                let mut out = Vec::with_capacity(18);
                out.push(ZPAD);
                out.push(ZDLE);
                out.push(ZBIN);
                let mut prev = 0u8;
                for &b in &header {
                    zdle_escape_byte(b, prev, &mut out);
                    prev = b;
                }
                for b in crc.to_be_bytes() {
                    zdle_escape_byte(b, prev, &mut out);
                    prev = b;
                }
                out
            }
            ZmodemEncoding::Bin32 => {
                let crc = crc32_ieee(&header);
                let mut out = Vec::with_capacity(22);
                out.push(ZPAD);
                out.push(ZDLE);
                out.push(ZBIN32);
                let mut prev = 0u8;
                for &b in &header {
                    zdle_escape_byte(b, prev, &mut out);
                    prev = b;
                }
                // ZBIN32 transmits CRC-32 little-endian (LSB first) per Forsberg / lrzsz.
                for b in crc.to_le_bytes() {
                    zdle_escape_byte(b, prev, &mut out);
                    prev = b;
                }
                out
            }
        }
    }
}

#[inline]
fn push_hex_byte(b: u8, out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(HEX[(b >> 4) as usize]);
    out.push(HEX[(b & 0x0F) as usize]);
}

#[inline]
pub(crate) fn parse_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[inline]
pub(crate) fn parse_hex_byte(hi: u8, lo: u8) -> Option<u8> {
    Some((parse_hex_nibble(hi)? << 4) | parse_hex_nibble(lo)?)
}

/// Appends `b` to `out` using ZMODEM `ZDLE` escaping for all control/flow-control/escape bytes
/// (`0x10`, `0x11`, `0x13`, `0x18`, `0x7F`, `0x8D`, `0x90`, `0x91`, `0x93`, `0xFF`, and
/// `0x0D` immediately following `@` / `0xC0`).
pub fn zdle_escape_byte(b: u8, prev: u8, out: &mut Vec<u8>) {
    match b {
        ZDLE | 0x10 | 0x11 | 0x13 | 0x8D | 0x90 | 0x91 | 0x93 => {
            out.push(ZDLE);
            out.push(b ^ 0x40);
        }
        0x0D if (prev & 0x7F) == b'@' => {
            out.push(ZDLE);
            out.push(b ^ 0x40);
        }
        0x7F => {
            out.push(ZDLE);
            out.push(ZRUB0);
        }
        0xFF => {
            out.push(ZDLE);
            out.push(ZRUB1);
        }
        _ => out.push(b),
    }
}

/// Encodes a ZMODEM data subpacket (`payload` + `ZDLE` + `frame_end` + CRC-16 or CRC-32).
#[must_use]
pub fn encode_data_subpacket(payload: &[u8], frame_end: u8, use_crc32: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 16);
    let mut prev = 0u8;
    for &b in payload {
        zdle_escape_byte(b, prev, &mut out);
        prev = b;
    }
    out.push(ZDLE);
    out.push(frame_end);
    prev = frame_end;

    if use_crc32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in payload {
            crc = crc32_ieee_update(crc, b);
        }
        crc = !crc32_ieee_update(crc, frame_end);
        for b in crc.to_le_bytes() {
            zdle_escape_byte(b, prev, &mut out);
            prev = b;
        }
    } else {
        let mut crc = 0u16;
        for &b in payload {
            crc = crc16_xmodem_update(crc, b);
        }
        crc = crc16_xmodem_update(crc, frame_end);
        for b in crc.to_be_bytes() {
            zdle_escape_byte(b, prev, &mut out);
            prev = b;
        }
    }
    out
}

/// Attempts to parse a single complete ZMODEM frame starting at `input[0]` (`ZPAD`).
///
/// Returns:
/// - `Ok(Some((frame, consumed_bytes)))` on a valid, CRC-verified frame,
/// - `Ok(None)` when `input` is a valid prefix that needs more bytes,
/// - `Err(())` when `input` cannot form a valid ZMODEM frame (bad syntax, bad type, or CRC fail).
pub(crate) fn try_parse_complete_zmodem_frame(
    input: &[u8],
) -> Result<Option<(ZmodemFrame, usize)>, ()> {
    if input.is_empty() || input[0] != ZPAD {
        return Err(());
    }
    let mut pos = 1usize;
    if pos >= input.len() {
        return Ok(None);
    }
    if input[pos] == ZPAD {
        pos += 1;
        if pos >= input.len() {
            return Ok(None);
        }
    }
    if input[pos] != ZDLE {
        return Err(());
    }
    pos += 1;
    if pos >= input.len() {
        return Ok(None);
    }

    match input[pos] {
        ZHEX => {
            pos += 1;
            if input.len() < pos + 14 {
                if !input[pos..].iter().all(u8::is_ascii_hexdigit) {
                    return Err(());
                }
                return Ok(None);
            }
            let mut raw = [0u8; 7];
            for (idx, slot) in raw.iter_mut().enumerate() {
                let hi = input[pos + idx * 2];
                let lo = input[pos + idx * 2 + 1];
                *slot = parse_hex_byte(hi, lo).ok_or(())?;
            }
            let header = [raw[0], raw[1], raw[2], raw[3], raw[4]];
            let expected_crc = u16::from_be_bytes([raw[5], raw[6]]);
            if crc16_xmodem(&header) != expected_crc {
                return Err(());
            }
            let frame_type = ZmodemFrameType::from_u8(header[0]).ok_or(())?;
            Ok(Some((
                ZmodemFrame {
                    encoding: ZmodemEncoding::Hex,
                    frame_type,
                    params: [header[1], header[2], header[3], header[4]],
                },
                pos + 14,
            )))
        }
        ZBIN => {
            pos += 1;
            let Some((raw, next_pos)) = unescape_fixed_bytes::<7>(input, pos)? else {
                return Ok(None);
            };
            let header = [raw[0], raw[1], raw[2], raw[3], raw[4]];
            let expected_crc = u16::from_be_bytes([raw[5], raw[6]]);
            if crc16_xmodem(&header) != expected_crc {
                return Err(());
            }
            let frame_type = ZmodemFrameType::from_u8(header[0]).ok_or(())?;
            Ok(Some((
                ZmodemFrame {
                    encoding: ZmodemEncoding::Bin16,
                    frame_type,
                    params: [header[1], header[2], header[3], header[4]],
                },
                next_pos,
            )))
        }
        ZBIN32 => {
            pos += 1;
            let Some((raw, next_pos)) = unescape_fixed_bytes::<9>(input, pos)? else {
                return Ok(None);
            };
            let header = [raw[0], raw[1], raw[2], raw[3], raw[4]];
            let expected_crc = u32::from_le_bytes([raw[5], raw[6], raw[7], raw[8]]);
            if crc32_ieee(&header) != expected_crc {
                return Err(());
            }
            let frame_type = ZmodemFrameType::from_u8(header[0]).ok_or(())?;
            Ok(Some((
                ZmodemFrame {
                    encoding: ZmodemEncoding::Bin32,
                    frame_type,
                    params: [header[1], header[2], header[3], header[4]],
                },
                next_pos,
            )))
        }
        _ => Err(()),
    }
}

fn unescape_fixed_bytes<const N: usize>(
    input: &[u8],
    mut pos: usize,
) -> Result<Option<([u8; N], usize)>, ()> {
    let mut out = [0u8; N];
    let mut count = 0usize;
    while count < N {
        if pos >= input.len() {
            return Ok(None);
        }
        let b = input[pos];
        pos += 1;
        // Per ZMODEM spec, bare XON/XOFF (0x11, 0x13, 0x91, 0x93) in binary headers are ignored.
        if matches!(b, XON | XOFF | 0x91 | 0x93) {
            continue;
        }
        out[count] = if b == ZDLE {
            if pos >= input.len() {
                return Ok(None);
            }
            let esc = input[pos];
            pos += 1;
            if esc == ZDLE {
                return Err(());
            }
            decode_zdle_escaped(esc)?
        } else {
            b
        };
        count += 1;
    }
    Ok(Some((out, pos)))
}

#[inline]
fn decode_zdle_escaped(esc: u8) -> Result<u8, ()> {
    match esc {
        ZRUB0 => Ok(0x7F),
        ZRUB1 => Ok(0xFF),
        ZCRCE | ZCRCG | ZCRCQ | ZCRCW => Err(()),
        other => Ok(other ^ 0x40),
    }
}

/// Fuzz-ready pure decoder for a single ZMODEM frame header (`ZHEX`, `ZBIN`, `ZBIN32`).
///
/// Guarantees zero panics and bounded work on arbitrary untrusted wire bytes.
#[must_use]
pub fn fuzz_decode_zmodem_frame(input: &[u8]) -> Option<ZmodemFrame> {
    let capped = &input[..input.len().min(MAX_HEADER_SCAN_BYTES)];
    for (idx, &b) in capped.iter().enumerate() {
        if b == ZPAD
            && let Ok(Some((frame, _))) = try_parse_complete_zmodem_frame(&capped[idx..])
        {
            return Some(frame);
        }
    }
    None
}

/// Fuzz-ready pure decoder for a single ZMODEM data subpacket (`payload` + `frame_end`),
/// validating CRC-16 or CRC-32 and enforcing [`MAX_ZMODEM_SUBPACKET_LEN`].
#[must_use]
pub fn fuzz_decode_zmodem_subpacket(input: &[u8], use_crc32: bool) -> Option<(Vec<u8>, u8)> {
    let mut payload = Vec::new();
    let mut pos = 0usize;
    let mut frame_end = None;

    while pos < input.len() {
        let b = input[pos];
        pos += 1;
        if matches!(b, XON | XOFF | 0x91 | 0x93) {
            continue;
        }
        if b == ZDLE {
            if pos >= input.len() {
                return None;
            }
            let esc = input[pos];
            pos += 1;
            match esc {
                ZCRCE | ZCRCG | ZCRCQ | ZCRCW => {
                    frame_end = Some(esc);
                    break;
                }
                ZRUB0 => {
                    if payload.len() >= MAX_ZMODEM_SUBPACKET_LEN {
                        return None;
                    }
                    payload.push(0x7F);
                }
                ZRUB1 => {
                    if payload.len() >= MAX_ZMODEM_SUBPACKET_LEN {
                        return None;
                    }
                    payload.push(0xFF);
                }
                ZDLE => return None,
                other => {
                    if payload.len() >= MAX_ZMODEM_SUBPACKET_LEN {
                        return None;
                    }
                    payload.push(other ^ 0x40);
                }
            }
        } else {
            if payload.len() >= MAX_ZMODEM_SUBPACKET_LEN {
                return None;
            }
            payload.push(b);
        }
    }

    let end_marker = frame_end?;
    if use_crc32 {
        let (crc_bytes, _) = unescape_fixed_bytes::<4>(input, pos).ok()??;
        let expected = u32::from_le_bytes(crc_bytes);
        let mut calc = 0xFFFF_FFFFu32;
        for &b in &payload {
            calc = crc32_ieee_update(calc, b);
        }
        calc = !crc32_ieee_update(calc, end_marker);
        if calc == expected {
            Some((payload, end_marker))
        } else {
            None
        }
    } else {
        let (crc_bytes, _) = unescape_fixed_bytes::<2>(input, pos).ok()??;
        let expected = u16::from_be_bytes(crc_bytes);
        let mut calc = 0u16;
        for &b in &payload {
            calc = crc16_xmodem_update(calc, b);
        }
        calc = crc16_xmodem_update(calc, end_marker);
        if calc == expected {
            Some((payload, end_marker))
        } else {
            None
        }
    }
}

/// Parsed file metadata carried in a `ZFILE` data subpacket (`name\0size mtime mode ...`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZFileMetadata {
    pub raw_name: String,
    pub size: Option<u64>,
    pub mtime: Option<u64>,
}

/// Parses a `ZFILE` payload subpacket into [`ZFileMetadata`].
pub fn parse_zfile_metadata(payload: &[u8]) -> Result<ZFileMetadata, TransferError> {
    let nul_idx = payload
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(payload.len());
    let name_bytes = &payload[..nul_idx];
    let raw_name = std::str::from_utf8(name_bytes)
        .map_err(|_| TransferError::UnsafeFilename("non-UTF-8 ZFILE filename".to_string()))?
        .to_string();

    let mut size = None;
    let mut mtime = None;
    if nul_idx + 1 < payload.len() {
        let rest_end = payload[nul_idx + 1..]
            .iter()
            .position(|&b| b == 0)
            .map_or(payload.len(), |off| nul_idx + 1 + off);
        if let Ok(meta_str) = std::str::from_utf8(&payload[nul_idx + 1..rest_end]) {
            let mut fields = meta_str.split_whitespace();
            if let Some(size_s) = fields.next() {
                size = size_s.parse::<u64>().ok();
            }
            if let Some(mtime_s) = fields.next() {
                mtime = u64::from_str_radix(mtime_s, 8).ok();
            }
        }
    }

    Ok(ZFileMetadata {
        raw_name,
        size,
        mtime,
    })
}

/// Builds a standard `lrzsz`-compatible `ZFILE` metadata subpacket payload.
#[must_use]
pub fn format_zfile_metadata(
    file_name: &str,
    size: u64,
    mtime_secs: u64,
    files_remaining: usize,
    bytes_remaining: u64,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(file_name.len() + 48);
    out.extend_from_slice(file_name.as_bytes());
    out.push(0);
    let meta = format!("{size} {mtime_secs:o} 100644 0 {files_remaining} {bytes_remaining}");
    out.extend_from_slice(meta.as_bytes());
    out.push(0);
    out
}
