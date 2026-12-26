//! Canonical Hex+ASCII dump formatter and Hex Send byte parser for Raw TCP & Telnet debugging.
//!
//! Delegates core parsing and formatting to [`pawsh_core::hex_dump`] while mapping parse errors
//! to typed [`TelnetKey`] translation keys.

use crate::i18n::TelnetKey;
use thiserror::Error;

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

impl From<pawsh_core::HexParseError> for HexParseError {
    fn from(err: pawsh_core::HexParseError) -> Self {
        match err {
            pawsh_core::HexParseError::EmptyInput => Self::EmptyInput,
            pawsh_core::HexParseError::OddNibbleCount(t) => Self::OddNibbleCount(t),
            pawsh_core::HexParseError::InvalidHexChar { token, ch } => {
                Self::InvalidHexChar { token, ch }
            }
            pawsh_core::HexParseError::InvalidToken(t) => Self::InvalidToken(t),
        }
    }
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
    pawsh_core::hex_dump::parse_hex_send(input).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::hex_dump::HexDumpFormatter;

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
