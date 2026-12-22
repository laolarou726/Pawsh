//! Canonical Hex View dump formatter and Hex Send byte parser for embedded/protocol debugging.

use crate::i18n::SerialKey;
use std::fmt::Write as _;
use thiserror::Error;

/// Number of bytes rendered per canonical hex+ASCII dump row.
pub const HEX_DUMP_ROW_BYTES: usize = 16;

/// Errors produced when parsing a user-entered Hex Send byte string.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum HexParseError {
    #[error("enter at least one hex byte (e.g. AA 55 01 0D 0A)")]
    EmptyInput,
    #[error("odd number of hex digits in token '{0}'")]
    OddNibbleCount(String),
    #[error("invalid hex digit '{ch}' in token '{token}'")]
    InvalidHexChar { token: String, ch: char },
    #[error("hex token '{0}' exceeds 1 byte (use space between bytes or even-length hex pairs)")]
    TokenTooShortOrInvalid(String),
}

impl HexParseError {
    /// Returns the compile-time typed translation key for this parse error.
    #[inline]
    pub const fn message_key(&self) -> SerialKey {
        match self {
            Self::EmptyInput => SerialKey::HexErrEmpty,
            Self::OddNibbleCount(_) => SerialKey::HexErrOdd,
            Self::InvalidHexChar { .. } => SerialKey::HexErrChar,
            Self::TokenTooShortOrInvalid(_) => SerialKey::HexErrToken,
        }
    }

    /// Returns the translation key under `serial.hex_err_*`.
    #[inline]
    pub const fn i18n_key(&self) -> &'static str {
        self.message_key().key()
    }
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

    // Normalize `\x` escapes into whitespace-separated `0x` tokens first so `\xAA\x55` parses cleanly.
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
            return Err(HexParseError::TokenTooShortOrInvalid(raw_token.to_string()));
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
            let hi = nibble(raw_bytes[i]).unwrap_or(0);
            let lo = nibble(raw_bytes[i + 1]).unwrap_or(0);
            bytes.push((hi << 4) | lo);
            i += 2;
        }
    }

    if bytes.is_empty() {
        return Err(HexParseError::EmptyInput);
    }
    Ok(bytes)
}

#[inline]
const fn nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Formats a single canonical hex+ASCII dump row (`<= 16` bytes) without trailing newline.
///
/// Format:
/// `00000000  48 65 6c 6c 6f 20 57 6f  72 6c 64 21 0d 0a        |Hello World!..|`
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
            out.push(b as char);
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
                    out.push(b as char);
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
        let mut fmt = HexDumpFormatter::new();
        let row = fmt.format_chunk_plain(b"Hello World!\r\n");
        assert_eq!(
            row,
            "00000000  48 65 6c 6c 6f 20 57 6f  72 6c 64 21 0d 0a        |Hello World!..|\r\n"
        );
        assert_eq!(fmt.offset(), 14);

        let second = fmt.format_chunk_plain(&[0x00, 0xFF, 0x41]);
        assert_eq!(
            second,
            "0000000e  00 ff 41                                          |..A|\r\n"
        );
        assert_eq!(fmt.offset(), 17);
    }

    #[test]
    fn hex_dump_splits_multi_row_chunks_on_16_byte_boundaries() {
        let mut fmt = HexDumpFormatter::new();
        let data: Vec<u8> = (0u8..20).collect();
        let out = fmt.format_chunk_plain(&data);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("00000000  00 01 02 03 04 05 06 07  08 09 0a 0b 0c 0d 0e 0f"));
        assert!(lines[1].starts_with("00000010  10 11 12 13"));
        assert_eq!(fmt.offset(), 20);
    }

    #[test]
    fn hex_send_parser_accepts_all_common_notations() {
        assert_eq!(
            parse_hex_send("AA 55 01 0D 0A").unwrap(),
            vec![0xAA, 0x55, 0x01, 0x0D, 0x0A]
        );
        assert_eq!(
            parse_hex_send("0xAA:0x55:0x01").unwrap(),
            vec![0xAA, 0x55, 0x01]
        );
        assert_eq!(parse_hex_send("\\x48\\x65\\x6C").unwrap(), b"Hel".to_vec());
        assert_eq!(
            parse_hex_send("deadbeef").unwrap(),
            vec![0xDE, 0xAD, 0xBE, 0xEF]
        );
        assert_eq!(
            parse_hex_send("01, 02; 03-04").unwrap(),
            vec![0x01, 0x02, 0x03, 0x04]
        );
    }

    #[test]
    fn hex_send_parser_rejects_malformed_inputs() {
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
            Err(HexParseError::TokenTooShortOrInvalid("0x".to_string()))
        );
    }

    #[test]
    fn ansi_hex_dump_formats_non_empty_rows_and_advances_offset() {
        let mut fmt = HexDumpFormatter::new();
        let ansi = String::from_utf8(fmt.format_chunk_ansi(b"OK\r\n")).unwrap();
        assert!(ansi.contains("00000000"));
        assert!(ansi.contains("4f 4b 0d 0a"));
        assert!(ansi.contains("OK"));
        assert!(ansi.ends_with("\r\n"));
        assert_eq!(fmt.offset(), 4);
    }
}
