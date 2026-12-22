//! Canonical Hex+ASCII dump formatter and Hex Send byte parser for Raw TCP & Telnet debugging.

use crate::i18n::TelnetKey;
use std::fmt::Write as _;
use thiserror::Error;

pub const HEX_DUMP_ROW_BYTES: usize = 16;

/// Errors produced when parsing a user-entered Hex Send byte sequence.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum HexParseError {
    #[error("enter at least one hex byte (e.g. 50 49 4E 47 0D 0A)")]
    EmptyInput,
    #[error("odd number of hex digits in token '{0}'")]
    OddNibbleCount(String),
    #[error("invalid hex digit '{ch}' in token '{token}'")]
    InvalidHexChar { token: String, ch: char },
    #[error("invalid hex byte token '{0}'")]
    InvalidToken(String),
}

impl HexParseError {
    #[inline]
    pub const fn message_key(&self) -> TelnetKey {
        match self {
            Self::EmptyInput => TelnetKey::HexErrEmpty,
            Self::OddNibbleCount(_) => TelnetKey::HexErrOdd,
            Self::InvalidHexChar { .. } => TelnetKey::HexErrChar,
            Self::InvalidToken(_) => TelnetKey::HexErrToken,
        }
    }

    #[inline]
    pub const fn i18n_key(&self) -> &'static str {
        self.message_key().key()
    }
}

/// Parses space/colon/comma/dash/`0x`/`\x`-separated or contiguous hex bytes into raw `Vec<u8>`.
pub fn parse_hex_send(input: &str) -> Result<Vec<u8>, HexParseError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(HexParseError::EmptyInput);
    }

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

/// Formats a single canonical hex+ASCII dump row (`<= 16` bytes).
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

/// Stateful streaming hex dump formatter tracking monotonic offset across TCP packets.
#[derive(Clone, Debug, Default)]
pub struct HexDumpFormatter {
    offset: u64,
}

impl HexDumpFormatter {
    pub const fn new() -> Self {
        Self { offset: 0 }
    }

    pub fn reset(&mut self) {
        self.offset = 0;
    }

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
    fn hex_dump_and_hex_send_roundtrip_cleanly() {
        let parsed = parse_hex_send("50 49 4E 47 0D 0A").unwrap();
        assert_eq!(parsed, b"PING\r\n");
        let mut fmt = HexDumpFormatter::new();
        assert_eq!(
            fmt.format_chunk_plain(&parsed),
            "00000000  50 49 4e 47 0d 0a                                 |PING..|\r\n"
        );
    }
}
