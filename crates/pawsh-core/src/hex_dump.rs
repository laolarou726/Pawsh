//! Canonical Hex+ASCII dump formatter and Hex Send byte parser shared by raw protocol
//! debugging plugins (e.g. `pawsh.serial`, `pawsh.telnet`).

use std::fmt::Write as _;
use thiserror::Error;

/// Number of bytes rendered per canonical hex+ASCII dump row.
pub const HEX_DUMP_ROW_BYTES: usize = 16;

/// Errors produced when parsing a user-entered Hex Send byte sequence.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum HexParseError {
    #[error("enter at least one hex byte (e.g. AA 55 01 0D 0A)")]
    EmptyInput,
    #[error("odd number of hex digits in token '{0}'")]
    OddNibbleCount(String),
    #[error("invalid hex digit '{ch}' in token '{token}'")]
    InvalidHexChar { token: String, ch: char },
    #[error("invalid hex byte token '{0}'")]
    InvalidToken(String),
}

/// Decodes a single ASCII hexadecimal byte (`0-9`, `a-f`, `A-F`) into its 4-bit nibble value.
#[inline]
#[must_use]
pub const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Encodes `bytes` as a lowercase hexadecimal string without external crate dependencies.
#[must_use]
pub fn encode_hex_lower(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(LUT[(b >> 4) as usize]));
        out.push(char::from(LUT[(b & 0x0F) as usize]));
    }
    out
}

/// Parses space/colon/comma/dash/`0x`/`\x`-separated or contiguous hex bytes into raw `Vec<u8>`.
///
/// Examples:
/// - `"AA 55 01 0D 0A"` -> `[0xAA, 0x55, 0x01, 0x0D, 0x0A]`
/// - `"0xAA:0x55:0x01"` -> `[0xAA, 0x55, 0x01]`
/// - `"\x48\x69"` -> `[0x48, 0x69]`
/// - `"DEADBEEF"` -> `[0xDE, 0xAD, 0xBE, 0xEF]`
pub fn parse_hex_send(input: &str) -> Result<Vec<u8>, HexParseError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(HexParseError::EmptyInput);
    }

    // Normalize `\x` escapes into whitespace-separated `0x` tokens so `\xAA\x55` parses cleanly.
    let normalized = trimmed.replace("\\x", " 0x").replace("\\X", " 0x");

    let mut bytes = Vec::new();
    for raw_token in normalized
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, ':' | ',' | ';' | '-' | '_'))
    {
        if raw_token.is_empty() {
            continue;
        }
        let hex_digits = raw_token
            .strip_prefix("0x")
            .or_else(|| raw_token.strip_prefix("0X"))
            .unwrap_or(raw_token);
        if hex_digits.is_empty() {
            return Err(HexParseError::InvalidToken(raw_token.to_string()));
        }
        for ch in hex_digits.chars() {
            if !ch.is_ascii_hexdigit() {
                return Err(HexParseError::InvalidHexChar {
                    token: raw_token.to_string(),
                    ch,
                });
            }
        }
        if hex_digits.len() % 2 != 0 {
            return Err(HexParseError::OddNibbleCount(raw_token.to_string()));
        }

        let raw_bytes = hex_digits.as_bytes();
        let mut i = 0;
        while i < raw_bytes.len() {
            let hi = hex_nibble(raw_bytes[i]).unwrap_or(0);
            let lo = hex_nibble(raw_bytes[i + 1]).unwrap_or(0);
            bytes.push((hi << 4) | lo);
            i += 2;
        }
    }

    if bytes.is_empty() {
        return Err(HexParseError::EmptyInput);
    }
    Ok(bytes)
}

/// Formats a single canonical hex+ASCII dump row (`<= 16` bytes) without trailing newline.
///
/// Format:
/// `00000000  48 65 6c 6c 6f 20 57 6f  72 6c 64 21 0d 0a        |Hello World!..|`
#[must_use]
pub fn format_hex_row(offset: u64, row: &[u8]) -> String {
    let mut out = String::with_capacity(80);
    let _ = write!(out, "{offset:08x}  ");

    for i in 0..HEX_DUMP_ROW_BYTES {
        if i == 8 {
            out.push(' ');
        }
        if let Some(&b) = row.get(i) {
            let _ = write!(out, "{b:02x}");
        } else {
            out.push_str("  ");
        }
        if i + 1 < HEX_DUMP_ROW_BYTES {
            out.push(' ');
        }
    }

    out.push_str("  |");
    for &b in row {
        if (0x20..=0x7e).contains(&b) {
            out.push(char::from(b));
        } else {
            out.push('.');
        }
    }
    out.push('|');
    out
}

/// Stateful streaming hex dump formatter maintaining a monotonic byte offset across chunks.
#[derive(Clone, Debug, Default)]
pub struct HexDumpFormatter {
    offset: u64,
}

impl HexDumpFormatter {
    pub const fn new() -> Self {
        Self { offset: 0 }
    }

    pub const fn offset(&self) -> u64 {
        self.offset
    }

    pub fn reset(&mut self) {
        self.offset = 0;
    }

    /// Formats `chunk` into canonical plain-text `\r\n`-terminated hex+ASCII dump rows,
    /// advancing the internal byte offset by `chunk.len()`.
    pub fn format_chunk_plain(&mut self, chunk: &[u8]) -> String {
        if chunk.is_empty() {
            return String::new();
        }
        let mut out = String::with_capacity((chunk.len() / HEX_DUMP_ROW_BYTES + 1) * 82);
        for slice in chunk.chunks(HEX_DUMP_ROW_BYTES) {
            out.push_str(&format_hex_row(self.offset, slice));
            out.push_str("\r\n");
            self.offset = self.offset.saturating_add(slice.len() as u64);
        }
        out
    }

    /// Formats `chunk` into ANSI-styled terminal bytes (dim offset & ASCII gutter, crisp hex bytes)
    /// terminated with `\r\n`, suitable for direct injection into `TerminalEngine`.
    pub fn format_chunk_ansi(&mut self, chunk: &[u8]) -> Vec<u8> {
        if chunk.is_empty() {
            return Vec::new();
        }
        let mut out = String::with_capacity((chunk.len() / HEX_DUMP_ROW_BYTES + 1) * 100);
        for slice in chunk.chunks(HEX_DUMP_ROW_BYTES) {
            let _ = write!(out, "\x1b[2m{:08x}\x1b[0m  ", self.offset);
            for i in 0..HEX_DUMP_ROW_BYTES {
                if i == 8 {
                    out.push(' ');
                }
                if let Some(&b) = slice.get(i) {
                    let _ = write!(out, "{b:02x}");
                } else {
                    out.push_str("  ");
                }
                if i + 1 < HEX_DUMP_ROW_BYTES {
                    out.push(' ');
                }
            }
            out.push_str("  \x1b[2m|\x1b[0m");
            for &b in slice {
                if (0x20..=0x7e).contains(&b) {
                    out.push(char::from(b));
                } else {
                    out.push_str("\x1b[2m.\x1b[0m");
                }
            }
            out.push_str("\x1b[2m|\x1b[0m\r\n");
            self.offset = self.offset.saturating_add(slice.len() as u64);
        }
        out.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_hex_dump_formats_exact_offsets_bytes_and_ascii() {
        let row = format_hex_row(0, b"Hello World!\r\n");
        assert_eq!(
            row,
            "00000000  48 65 6c 6c 6f 20 57 6f  72 6c 64 21 0d 0a        |Hello World!..|"
        );

        let mut fmt = HexDumpFormatter::new();
        let plain = fmt.format_chunk_plain(&[0u8; 20]);
        assert_eq!(plain.lines().count(), 2);
        assert_eq!(fmt.offset(), 20);
        fmt.reset();
        assert_eq!(fmt.offset(), 0);
        assert_ne!(fmt.format_chunk_ansi(b"AT\r\n").len(), 0);
        assert_eq!(fmt.offset(), 4);
    }

    #[test]
    fn parse_hex_send_accepts_common_notations_and_rejects_malformed() {
        assert_eq!(
            parse_hex_send("AA 55 01 0D 0A").expect("space-separated"),
            vec![0xAA, 0x55, 0x01, 0x0D, 0x0A]
        );
        assert_eq!(
            parse_hex_send("0xAA:0x55:0x01").expect("0x colon-separated"),
            vec![0xAA, 0x55, 0x01]
        );
        assert_eq!(
            parse_hex_send("\\x48\\x65\\x6C").expect("escaped hex"),
            b"Hel".to_vec()
        );
        assert_eq!(
            parse_hex_send("deadbeef").expect("contiguous hex"),
            vec![0xDE, 0xAD, 0xBE, 0xEF]
        );
        assert_eq!(
            parse_hex_send("01, 02; 03-04").expect("punctuation separators"),
            vec![0x01, 0x02, 0x03, 0x04]
        );

        assert_eq!(parse_hex_send("   "), Err(HexParseError::EmptyInput));
        assert_eq!(
            parse_hex_send("AA 5"),
            Err(HexParseError::OddNibbleCount("5".to_string()))
        );
        assert_eq!(
            parse_hex_send("0xGG"),
            Err(HexParseError::InvalidHexChar {
                token: "0xGG".to_string(),
                ch: 'G',
            })
        );
        assert_eq!(
            parse_hex_send("0x"),
            Err(HexParseError::InvalidToken("0x".to_string()))
        );
    }

    #[test]
    fn encode_hex_lower_and_nibble_roundtrip() {
        assert_eq!(encode_hex_lower(&[0x00, 0xAB, 0xFF]), "00abff");
        assert_eq!(hex_nibble(b'0'), Some(0));
        assert_eq!(hex_nibble(b'a'), Some(10));
        assert_eq!(hex_nibble(b'F'), Some(15));
        assert_eq!(hex_nibble(b'z'), None);
    }
}
