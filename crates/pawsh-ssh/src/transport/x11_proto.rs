//! Pure-Rust X11 connection-setup wire packet parser, constant-time `MIT-MAGIC-COOKIE-1`
//! validator, and byte-order/padding-preserving setup packet rebuilder.

use sha2::{Digest as _, Sha256};
use std::fmt::{self, Write as _};
use std::io;
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt as _};
use zeroize::Zeroizing;

/// Canonical X11 authorization protocol supported by SSH X11 forwarding.
pub const X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE: &str = "MIT-MAGIC-COOKIE-1";

/// Fixed X11 connection-setup client request header length in bytes.
pub const X11_SETUP_HEADER_LEN: usize = 12;

/// Maximum accepted length in bytes of an X11 authorization protocol name in a setup packet.
pub const MAX_X11_AUTH_NAME_LEN: usize = 256;

/// Maximum accepted length in bytes of X11 authorization data in a setup packet.
pub const MAX_X11_AUTH_DATA_LEN: usize = 1024;

/// Errors produced during X11 connection-setup parsing, validation, cookie substitution,
/// `.Xauthority` decoding, or local X11 forwarding.
#[derive(Debug, Error)]
pub enum X11Error {
    #[error("X11 forwarding timed out (ForwardX11Timeout expired)")]
    Expired,
    #[error("timed out reading X11 connection setup packet")]
    SetupReadTimeout,
    #[error("invalid X11 byte order marker: 0x{0:02x}")]
    InvalidByteOrder(u8),
    #[error("X11 auth protocol name length {len} exceeds maximum {max}")]
    AuthNameTooLarge { len: usize, max: usize },
    #[error("X11 auth data length {len} exceeds maximum {max}")]
    AuthDataTooLarge { len: usize, max: usize },
    #[error("unsupported X11 auth protocol (expected MIT-MAGIC-COOKIE-1)")]
    UnsupportedAuthProtocol,
    #[error("X11 authentication cookie mismatch")]
    CookieMismatch,
    #[error("X11 setup packet truncated: {0}")]
    TruncatedPacket(&'static str),
    #[error("X11 replacement cookie length {len} exceeds maximum {max}")]
    ReplacementCookieTooLarge { len: usize, max: usize },
    #[error("malformed .Xauthority file: {0}")]
    MalformedXauthority(String),
    #[error("X11 I/O error: {0}")]
    Io(#[from] io::Error),
}

/// X11 connection-setup wire byte-order indicator (`'B'` 0x42 big-endian or `'l'` 0x6c little-endian).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum X11ByteOrder {
    /// Big-endian (`'B'` / `0x42`).
    BigEndian,
    /// Little-endian (`'l'` / `0x6c`).
    LittleEndian,
}

impl X11ByteOrder {
    /// Parses the leading X11 connection-setup byte-order marker.
    pub fn from_byte(byte: u8) -> Result<Self, X11Error> {
        match byte {
            b'B' => Ok(Self::BigEndian),
            b'l' => Ok(Self::LittleEndian),
            other => Err(X11Error::InvalidByteOrder(other)),
        }
    }

    /// Returns the wire byte marker (`0x42` or `0x6c`).
    #[inline]
    pub const fn to_byte(self) -> u8 {
        match self {
            Self::BigEndian => b'B',
            Self::LittleEndian => b'l',
        }
    }

    /// Decodes a `CARD16` field in this byte order.
    #[inline]
    pub const fn read_u16(self, bytes: [u8; 2]) -> u16 {
        match self {
            Self::BigEndian => u16::from_be_bytes(bytes),
            Self::LittleEndian => u16::from_le_bytes(bytes),
        }
    }

    /// Encodes a `CARD16` field in this byte order.
    #[inline]
    pub const fn write_u16(self, value: u16) -> [u8; 2] {
        match self {
            Self::BigEndian => value.to_be_bytes(),
            Self::LittleEndian => value.to_le_bytes(),
        }
    }
}

/// Computes the X11 4-byte alignment padding (`0..=3`) for a field of length `len`.
#[inline]
pub const fn x11_pad4(len: usize) -> usize {
    (4 - (len & 3)) & 3
}

/// Compares two X11 authentication cookie byte slices in constant time by folding
/// SHA-256 digests with `std::hint::black_box` (avoiding both byte-value and length
/// timing side channels, and zeroizing intermediate digests on drop).
pub fn constant_time_cookie_eq(provided: &[u8], expected: &[u8]) -> bool {
    let a = Zeroizing::new(Sha256::digest(provided));
    let b = Zeroizing::new(Sha256::digest(expected));
    let mut diff = u8::from(provided.len() != expected.len());
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= std::hint::black_box(x ^ y);
    }
    std::hint::black_box(diff) == 0
}

/// Encodes raw cookie bytes as lowercase hex inside a [`Zeroizing`] string buffer.
pub(crate) fn encode_hex_zeroizing(bytes: &[u8]) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(bytes.len() * 2));
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Decodes an even-length ASCII hexadecimal string into raw bytes inside a [`Zeroizing`] buffer.
pub(crate) fn decode_hex_zeroizing(hex: &str) -> Option<Zeroizing<Vec<u8>>> {
    let trimmed = hex.trim();
    let (pairs, remainder) = trimmed.as_bytes().as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let mut out = Zeroizing::new(Vec::with_capacity(pairs.len()));
    for &[hi_byte, lo_byte] in pairs {
        let hi = hex_nibble(hi_byte)?;
        let lo = hex_nibble(lo_byte)?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

#[inline]
const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Parsed X11 connection-setup client request packet.
///
/// The raw authorization cookie data is held in [`Zeroizing`] and redacted from [`fmt::Debug`].
#[derive(Clone, PartialEq, Eq)]
pub struct X11SetupPacket {
    pub byte_order: X11ByteOrder,
    pub unused_byte1: u8,
    pub protocol_major: u16,
    pub protocol_minor: u16,
    pub unused_tail: [u8; 2],
    pub auth_protocol_name: Vec<u8>,
    pub auth_protocol_data: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for X11SetupPacket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("X11SetupPacket")
            .field("byte_order", &self.byte_order)
            .field("protocol_major", &self.protocol_major)
            .field("protocol_minor", &self.protocol_minor)
            .field(
                "auth_protocol_name",
                &String::from_utf8_lossy(&self.auth_protocol_name),
            )
            .field("auth_protocol_data_len", &self.auth_protocol_data.len())
            .finish_non_exhaustive()
    }
}

struct ParsedHeader {
    byte_order: X11ByteOrder,
    unused_byte1: u8,
    protocol_major: u16,
    protocol_minor: u16,
    auth_name_len: usize,
    auth_data_len: usize,
    unused_tail: [u8; 2],
}

impl ParsedHeader {
    fn parse(header: [u8; X11_SETUP_HEADER_LEN]) -> Result<Self, X11Error> {
        let byte_order = X11ByteOrder::from_byte(header[0])?;
        let unused_byte1 = header[1];
        let protocol_major = byte_order.read_u16([header[2], header[3]]);
        let protocol_minor = byte_order.read_u16([header[4], header[5]]);
        let auth_name_len = usize::from(byte_order.read_u16([header[6], header[7]]));
        let auth_data_len = usize::from(byte_order.read_u16([header[8], header[9]]));
        let unused_tail = [header[10], header[11]];

        if auth_name_len > MAX_X11_AUTH_NAME_LEN {
            return Err(X11Error::AuthNameTooLarge {
                len: auth_name_len,
                max: MAX_X11_AUTH_NAME_LEN,
            });
        }
        if auth_data_len > MAX_X11_AUTH_DATA_LEN {
            return Err(X11Error::AuthDataTooLarge {
                len: auth_data_len,
                max: MAX_X11_AUTH_DATA_LEN,
            });
        }

        Ok(Self {
            byte_order,
            unused_byte1,
            protocol_major,
            protocol_minor,
            auth_name_len,
            auth_data_len,
            unused_tail,
        })
    }

    #[inline]
    fn padded_name_len(&self) -> usize {
        self.auth_name_len + x11_pad4(self.auth_name_len)
    }

    #[inline]
    fn padded_data_len(&self) -> usize {
        self.auth_data_len + x11_pad4(self.auth_data_len)
    }
}

impl X11SetupPacket {
    /// Parses an X11 connection-setup packet from `buf`, returning the packet and total
    /// wire bytes consumed (`12 + padded_name_len + padded_data_len`).
    pub fn parse_from_slice(buf: &[u8]) -> Result<(Self, usize), X11Error> {
        if buf.len() < X11_SETUP_HEADER_LEN {
            return Err(X11Error::TruncatedPacket("incomplete 12-byte header"));
        }
        let mut header_bytes = [0u8; X11_SETUP_HEADER_LEN];
        header_bytes.copy_from_slice(&buf[..X11_SETUP_HEADER_LEN]);
        let hdr = ParsedHeader::parse(header_bytes)?;

        let padded_name = hdr.padded_name_len();
        let padded_data = hdr.padded_data_len();
        let total_len = X11_SETUP_HEADER_LEN
            .checked_add(padded_name)
            .and_then(|v| v.checked_add(padded_data))
            .ok_or(X11Error::TruncatedPacket("length overflow"))?;

        if buf.len() < total_len {
            return Err(X11Error::TruncatedPacket("incomplete auth payload"));
        }

        let name_start = X11_SETUP_HEADER_LEN;
        let data_start = name_start + padded_name;
        let auth_protocol_name = buf[name_start..name_start + hdr.auth_name_len].to_vec();
        let auth_protocol_data =
            Zeroizing::new(buf[data_start..data_start + hdr.auth_data_len].to_vec());

        Ok((
            Self {
                byte_order: hdr.byte_order,
                unused_byte1: hdr.unused_byte1,
                protocol_major: hdr.protocol_major,
                protocol_minor: hdr.protocol_minor,
                unused_tail: hdr.unused_tail,
                auth_protocol_name,
                auth_protocol_data,
            },
            total_len,
        ))
    }

    /// Reads and parses exactly one X11 connection-setup packet from `reader` within `timeout`,
    /// enforcing strict header and field length limits before allocating and leaving all
    /// subsequent X11 protocol bytes untouched in `reader`.
    pub async fn read_from_async<R>(reader: &mut R, timeout: Duration) -> Result<Self, X11Error>
    where
        R: AsyncRead + Unpin,
    {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut header_bytes = [0u8; X11_SETUP_HEADER_LEN];

        match tokio::time::timeout_at(deadline, reader.read_exact(&mut header_bytes)).await {
            Ok(Ok(_)) => {}
            Ok(Err(err)) if err.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(X11Error::TruncatedPacket("incomplete 12-byte header"));
            }
            Ok(Err(err)) => return Err(X11Error::Io(err)),
            Err(_) => return Err(X11Error::SetupReadTimeout),
        }

        let hdr = ParsedHeader::parse(header_bytes)?;
        let padded_name = hdr.padded_name_len();
        let padded_data = hdr.padded_data_len();
        let body_len = padded_name + padded_data;

        let mut body = Zeroizing::new(vec![0u8; body_len]);
        if body_len > 0 {
            match tokio::time::timeout_at(deadline, reader.read_exact(&mut body)).await {
                Ok(Ok(_)) => {}
                Ok(Err(err)) if err.kind() == io::ErrorKind::UnexpectedEof => {
                    return Err(X11Error::TruncatedPacket("incomplete auth payload"));
                }
                Ok(Err(err)) => return Err(X11Error::Io(err)),
                Err(_) => return Err(X11Error::SetupReadTimeout),
            }
        }

        let auth_protocol_name = body[..hdr.auth_name_len].to_vec();
        let auth_protocol_data =
            Zeroizing::new(body[padded_name..padded_name + hdr.auth_data_len].to_vec());

        Ok(Self {
            byte_order: hdr.byte_order,
            unused_byte1: hdr.unused_byte1,
            protocol_major: hdr.protocol_major,
            protocol_minor: hdr.protocol_minor,
            unused_tail: hdr.unused_tail,
            auth_protocol_name,
            auth_protocol_data,
        })
    }

    /// Verifies that the packet uses `MIT-MAGIC-COOKIE-1` and that its authorization data
    /// matches `expected_fake_cookie` using constant-time comparison.
    pub fn verify_mit_magic_cookie(&self, expected_fake_cookie: &[u8]) -> Result<(), X11Error> {
        if self.auth_protocol_name.as_slice() != X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE.as_bytes() {
            return Err(X11Error::UnsupportedAuthProtocol);
        }
        if expected_fake_cookie.is_empty()
            || !constant_time_cookie_eq(&self.auth_protocol_data, expected_fake_cookie)
        {
            return Err(X11Error::CookieMismatch);
        }
        Ok(())
    }

    /// Rebuilds the X11 connection-setup packet with replacement `auth_protocol_name` and
    /// `auth_protocol_data`, preserving the client's byte order, protocol version, and 4-byte
    /// alignment padding inside a zeroizing buffer.
    pub fn encode_with_auth(
        &self,
        auth_protocol_name: &[u8],
        auth_protocol_data: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, X11Error> {
        if auth_protocol_name.len() > MAX_X11_AUTH_NAME_LEN {
            return Err(X11Error::AuthNameTooLarge {
                len: auth_protocol_name.len(),
                max: MAX_X11_AUTH_NAME_LEN,
            });
        }
        if auth_protocol_data.len() > MAX_X11_AUTH_DATA_LEN {
            return Err(X11Error::ReplacementCookieTooLarge {
                len: auth_protocol_data.len(),
                max: MAX_X11_AUTH_DATA_LEN,
            });
        }

        let name_len =
            u16::try_from(auth_protocol_name.len()).map_err(|_| X11Error::AuthNameTooLarge {
                len: auth_protocol_name.len(),
                max: MAX_X11_AUTH_NAME_LEN,
            })?;
        let data_len = u16::try_from(auth_protocol_data.len()).map_err(|_| {
            X11Error::ReplacementCookieTooLarge {
                len: auth_protocol_data.len(),
                max: MAX_X11_AUTH_DATA_LEN,
            }
        })?;

        let name_pad = x11_pad4(auth_protocol_name.len());
        let data_pad = x11_pad4(auth_protocol_data.len());
        let total = X11_SETUP_HEADER_LEN
            + auth_protocol_name.len()
            + name_pad
            + auth_protocol_data.len()
            + data_pad;

        let mut out = Zeroizing::new(Vec::with_capacity(total));
        out.push(self.byte_order.to_byte());
        out.push(self.unused_byte1);
        out.extend_from_slice(&self.byte_order.write_u16(self.protocol_major));
        out.extend_from_slice(&self.byte_order.write_u16(self.protocol_minor));
        out.extend_from_slice(&self.byte_order.write_u16(name_len));
        out.extend_from_slice(&self.byte_order.write_u16(data_len));
        out.extend_from_slice(&self.unused_tail);

        out.extend_from_slice(auth_protocol_name);
        out.extend(std::iter::repeat_n(0u8, name_pad));
        out.extend_from_slice(auth_protocol_data);
        out.extend(std::iter::repeat_n(0u8, data_pad));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt as _;

    fn build_raw_x11_setup(
        byte_order: X11ByteOrder,
        major: u16,
        minor: u16,
        auth_name: &[u8],
        auth_data: &[u8],
        pad_fill: u8,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(byte_order.to_byte());
        out.push(0x00);
        out.extend_from_slice(&byte_order.write_u16(major));
        out.extend_from_slice(&byte_order.write_u16(minor));
        out.extend_from_slice(&byte_order.write_u16(u16::try_from(auth_name.len()).unwrap()));
        out.extend_from_slice(&byte_order.write_u16(u16::try_from(auth_data.len()).unwrap()));
        out.extend_from_slice(&[0x00, 0x00]);
        out.extend_from_slice(auth_name);
        out.resize(out.len() + x11_pad4(auth_name.len()), pad_fill);
        out.extend_from_slice(auth_data);
        out.resize(out.len() + x11_pad4(auth_data.len()), pad_fill);
        out
    }

    #[test]
    fn parses_x11_setup_packet_in_big_and_little_endian_with_padding() {
        let fake_cookie = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0xfe, 0xdc, 0xba, 0x98, 0x76, 0x54,
            0x32, 0x10,
        ];

        for order in [X11ByteOrder::BigEndian, X11ByteOrder::LittleEndian] {
            let mut raw =
                build_raw_x11_setup(order, 11, 0, b"MIT-MAGIC-COOKIE-1", &fake_cookie, 0xee);
            raw.extend_from_slice(b"TRAILING");

            let (pkt, consumed) = X11SetupPacket::parse_from_slice(&raw).expect("valid setup");
            assert_eq!(pkt.byte_order, order);
            assert_eq!(pkt.protocol_major, 11);
            assert_eq!(pkt.protocol_minor, 0);
            assert_eq!(pkt.auth_protocol_name, b"MIT-MAGIC-COOKIE-1");
            assert_eq!(pkt.auth_protocol_data.as_slice(), &fake_cookie);
            assert_eq!(consumed, 48);
            assert_eq!(&raw[consumed..], b"TRAILING");
            pkt.verify_mit_magic_cookie(&fake_cookie)
                .expect("valid fake cookie");

            let dbg = format!("{pkt:?}");
            assert!(!dbg.contains("0x23") && !dbg.contains("35, 69"));
        }
    }

    #[test]
    fn rejects_invalid_truncated_and_oversized_x11_setup_packets() {
        assert!(matches!(
            X11SetupPacket::parse_from_slice(&[b'l', 0, 11, 0]),
            Err(X11Error::TruncatedPacket(_))
        ));

        let mut bad_order = [0u8; 12];
        bad_order[0] = b'X';
        assert!(matches!(
            X11SetupPacket::parse_from_slice(&bad_order),
            Err(X11Error::InvalidByteOrder(b'X'))
        ));

        let too_big_name = u16::try_from(MAX_X11_AUTH_NAME_LEN + 1).unwrap();
        for order in [X11ByteOrder::BigEndian, X11ByteOrder::LittleEndian] {
            let mut hdr = [0u8; 12];
            hdr[0] = order.to_byte();
            hdr[6..8].copy_from_slice(&order.write_u16(too_big_name));
            assert!(matches!(
                X11SetupPacket::parse_from_slice(&hdr),
                Err(X11Error::AuthNameTooLarge { .. })
            ));
        }

        let too_big_data = u16::try_from(MAX_X11_AUTH_DATA_LEN + 1).unwrap();
        for order in [X11ByteOrder::BigEndian, X11ByteOrder::LittleEndian] {
            let mut hdr = [0u8; 12];
            hdr[0] = order.to_byte();
            hdr[8..10].copy_from_slice(&order.write_u16(too_big_data));
            assert!(matches!(
                X11SetupPacket::parse_from_slice(&hdr),
                Err(X11Error::AuthDataTooLarge { .. })
            ));
        }

        let full = build_raw_x11_setup(
            X11ByteOrder::LittleEndian,
            11,
            0,
            b"MIT-MAGIC-COOKIE-1",
            &[0xaa; 16],
            0,
        );
        assert!(matches!(
            X11SetupPacket::parse_from_slice(&full[..full.len() - 1]),
            Err(X11Error::TruncatedPacket(_))
        ));
    }

    #[test]
    fn rejects_wrong_auth_protocol_and_wrong_cookie_in_constant_time() {
        let expected = [0x42u8; 16];
        let mut flipped = expected;
        flipped[15] ^= 0x01;

        assert!(constant_time_cookie_eq(&expected, &expected));
        assert!(!constant_time_cookie_eq(&flipped, &expected));
        assert!(!constant_time_cookie_eq(&expected[..15], &expected));

        let wrong_proto = build_raw_x11_setup(
            X11ByteOrder::LittleEndian,
            11,
            0,
            b"XDM-AUTHORIZATION-1",
            &expected,
            0,
        );
        let (pkt_proto, _) = X11SetupPacket::parse_from_slice(&wrong_proto).unwrap();
        assert!(matches!(
            pkt_proto.verify_mit_magic_cookie(&expected),
            Err(X11Error::UnsupportedAuthProtocol)
        ));

        let wrong_cookie = build_raw_x11_setup(
            X11ByteOrder::BigEndian,
            11,
            0,
            b"MIT-MAGIC-COOKIE-1",
            &flipped,
            0,
        );
        let (pkt_cookie, _) = X11SetupPacket::parse_from_slice(&wrong_cookie).unwrap();
        assert!(matches!(
            pkt_cookie.verify_mit_magic_cookie(&expected),
            Err(X11Error::CookieMismatch)
        ));
    }

    #[tokio::test]
    async fn async_setup_reader_rejects_oversized_and_truncated_streams() {
        // Oversized header over async stream is rejected immediately without reading body.
        let (mut client_big, mut proxy_big) = tokio::io::duplex(64);
        let mut big_hdr = [0u8; 12];
        big_hdr[0] = b'B';
        big_hdr[8..10].copy_from_slice(
            &u16::try_from(MAX_X11_AUTH_DATA_LEN + 1)
                .unwrap()
                .to_be_bytes(),
        );
        client_big.write_all(&big_hdr).await.unwrap();
        let big_err = X11SetupPacket::read_from_async(&mut proxy_big, Duration::from_secs(1))
            .await
            .expect_err("oversized async header must be rejected");
        assert!(matches!(big_err, X11Error::AuthDataTooLarge { .. }));

        // Truncated body (EOF mid-packet) is rejected as TruncatedPacket.
        let (mut client_trunc, mut proxy_trunc) = tokio::io::duplex(64);
        let partial = build_raw_x11_setup(
            X11ByteOrder::LittleEndian,
            11,
            0,
            b"MIT-MAGIC-COOKIE-1",
            &[0xaa; 16],
            0,
        );
        client_trunc
            .write_all(&partial[..partial.len() - 4])
            .await
            .unwrap();
        client_trunc.shutdown().await.unwrap();
        let trunc_err = X11SetupPacket::read_from_async(&mut proxy_trunc, Duration::from_secs(1))
            .await
            .expect_err("truncated async body must be rejected");
        assert!(matches!(trunc_err, X11Error::TruncatedPacket(_)));
    }
}
