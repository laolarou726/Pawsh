//! Canonical Hex View dump formatter and Hex Send byte parser for embedded/protocol debugging.
//!
//! Delegates core parsing and formatting to [`pawsh_core::hex_dump`] while mapping parse errors
//! to typed [`SerialKey`] translation keys.

use crate::i18n::SerialKey;
use thiserror::Error;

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

impl From<pawsh_core::HexParseError> for HexParseError {
    fn from(err: pawsh_core::HexParseError) -> Self {
        match err {
            pawsh_core::HexParseError::EmptyInput => Self::EmptyInput,
            pawsh_core::HexParseError::OddNibbleCount(t) => Self::OddNibbleCount(t),
            pawsh_core::HexParseError::InvalidHexChar { token, ch } => {
                Self::InvalidHexChar { token, ch }
            }
            pawsh_core::HexParseError::InvalidToken(t) => Self::TokenTooShortOrInvalid(t),
        }
    }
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
pub fn parse_hex_send(input: &str) -> Result<Vec<u8>, HexParseError> {
    pawsh_core::hex_dump::parse_hex_send(input).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::hex_dump::HexDumpFormatter;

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
