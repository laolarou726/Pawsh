//! Minimal, strictly bounded pure-Rust canonical CTAP2 CBOR encoder and decoder (RFC 8949 /
//! FIDO CTAP2 Section 6 canonical ordering).
//!
//! Why a dedicated ~250-line encoder/decoder instead of a generic serde CBOR crate:
//! - FIDO2 hardware keys strictly require CTAP2 canonical map key ordering (major type first,
//!   then encoded byte length, then lexicographic order — i.e. unsigned integers ascending,
//!   negative integers descending by value / ascending by CBOR encoded byte, then byte/text
//!   strings by length then bytes). Generic CBOR serializers frequently fail this requirement
//!   and trigger `CTAP2_ERR_INVALID_CBOR (0x12)` on YubiKey/SoloKey firmware.
//! - Zero external CBOR dependencies and strict recursion-depth & allocation bounds against
//!   malformed or malicious HID responses.

use std::cmp::Ordering;

/// Maximum CBOR container nesting depth accepted while decoding authenticator responses.
const MAX_CBOR_DEPTH: usize = 16;

/// Maximum number of elements allowed in a single CBOR array or map.
const MAX_CBOR_ITEMS: usize = 256;

/// Minimal CBOR value tree covering every type used by CTAP2 `GetInfo`, `ClientPin`, and `GetAssertion`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CborValue {
    Unsigned(u64),
    Negative(i64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<CborValue>),
    Map(Vec<(CborValue, CborValue)>),
    Bool(bool),
    Null,
}

impl CborValue {
    /// Constructs a CBOR integer (`Unsigned` for `>= 0`, `Negative` for `< 0`).
    #[inline]
    pub const fn int(v: i64) -> Self {
        if v >= 0 {
            Self::Unsigned(v.cast_unsigned())
        } else {
            Self::Negative(v)
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::Unsigned(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::Unsigned(v) => i64::try_from(v).ok(),
            Self::Negative(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(b) => Some(b.as_slice()),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[CborValue]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&[(CborValue, CborValue)]> {
        match self {
            Self::Map(entries) => Some(entries.as_slice()),
            _ => None,
        }
    }

    /// Looks up an integer-keyed entry in a CBOR map.
    pub fn map_get_int(&self, key: i64) -> Option<&CborValue> {
        let needle = Self::int(key);
        self.as_map()?
            .iter()
            .find(|(k, _)| *k == needle)
            .map(|(_, v)| v)
    }

    /// Looks up a text-keyed entry in a CBOR map.
    pub fn map_get_text(&self, key: &str) -> Option<&CborValue> {
        self.as_map()?
            .iter()
            .find(|(k, _)| k.as_text() == Some(key))
            .map(|(_, v)| v)
    }
}

/// Errors returned while decoding CBOR responses from a FIDO2 authenticator.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CborError {
    #[error("unexpected end of CBOR payload")]
    UnexpectedEof,
    #[error("unsupported CBOR additional info {0}")]
    UnsupportedAdditionalInfo(u8),
    #[error("unsupported CBOR simple value {0}")]
    UnsupportedSimpleValue(u8),
    #[error("CBOR nesting depth exceeded limit")]
    DepthLimitExceeded,
    #[error("CBOR collection length {0} exceeded safety limit")]
    CollectionTooLarge(u64),
    #[error("CBOR text string is not valid UTF-8")]
    InvalidUtf8,
    #[error("CBOR negative integer overflow")]
    IntegerOverflow,
    #[error("trailing bytes after CBOR root value")]
    TrailingBytes,
}

/// Encodes `value` in strict CTAP2 canonical CBOR wire format.
pub fn encode_canonical(value: &CborValue) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    encode_value(value, &mut out);
    out
}

fn encode_value(value: &CborValue, out: &mut Vec<u8>) {
    match value {
        CborValue::Unsigned(v) => encode_head(0, *v, out),
        CborValue::Negative(v) => {
            // CBOR major type 1 encodes `-1 - n`, so `n = (-1 - v) as u64`.
            let n = if *v < 0 {
                u64::try_from(-1i128 - i128::from(*v)).unwrap_or(0)
            } else {
                0
            };
            encode_head(1, n, out);
        }
        CborValue::Bytes(bytes) => {
            encode_head(2, bytes.len() as u64, out);
            out.extend_from_slice(bytes);
        }
        CborValue::Text(text) => {
            encode_head(3, text.len() as u64, out);
            out.extend_from_slice(text.as_bytes());
        }
        CborValue::Array(items) => {
            encode_head(4, items.len() as u64, out);
            for item in items {
                encode_value(item, out);
            }
        }
        CborValue::Map(entries) => {
            // CTAP2 canonical map ordering: sort by encoded key bytes (major type, then length,
            // then lexicographic bytes — RFC 7049 §3.9 / CTAP2 §6).
            let mut encoded_entries: Vec<(Vec<u8>, &CborValue)> = entries
                .iter()
                .map(|(k, v)| (encode_canonical(k), v))
                .collect();
            encoded_entries.sort_by(|(ka, _), (kb, _)| compare_ctap2_keys(ka, kb));
            encode_head(5, encoded_entries.len() as u64, out);
            for (k_bytes, v) in encoded_entries {
                out.extend_from_slice(&k_bytes);
                encode_value(v, out);
            }
        }
        CborValue::Bool(false) => out.push(0xF4),
        CborValue::Bool(true) => out.push(0xF5),
        CborValue::Null => out.push(0xF6),
    }
}

/// CTAP2 Section 6 canonical key ordering:
/// 1. Lower major type first (`(a[0] >> 5)`).
/// 2. Shorter encoded byte length first.
/// 3. Byte-wise lexicographic order.
fn compare_ctap2_keys(a: &[u8], b: &[u8]) -> Ordering {
    let maj_a = a.first().map_or(0, |byte| byte >> 5);
    let maj_b = b.first().map_or(0, |byte| byte >> 5);
    maj_a
        .cmp(&maj_b)
        .then_with(|| a.len().cmp(&b.len()))
        .then_with(|| a.cmp(b))
}

fn encode_head(major: u8, val: u64, out: &mut Vec<u8>) {
    let prefix = major << 5;
    if let Ok(v8) = u8::try_from(val) {
        if v8 < 24 {
            out.push(prefix | v8);
        } else {
            out.push(prefix | 0x18);
            out.push(v8);
        }
    } else if let Ok(v16) = u16::try_from(val) {
        out.push(prefix | 0x19);
        out.extend_from_slice(&v16.to_be_bytes());
    } else if let Ok(v32) = u32::try_from(val) {
        out.push(prefix | 0x1A);
        out.extend_from_slice(&v32.to_be_bytes());
    } else {
        out.push(prefix | 0x1B);
        out.extend_from_slice(&val.to_be_bytes());
    }
}

/// Decodes a single CBOR value from `data`, rejecting trailing bytes and enforcing depth/size limits.
pub fn decode(data: &[u8]) -> Result<CborValue, CborError> {
    let mut cursor = Cursor::new(data);
    let value = decode_value(&mut cursor, 0)?;
    if cursor.remaining() != 0 {
        return Err(CborError::TrailingBytes);
    }
    Ok(value)
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    const fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    const fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn read_u8(&mut self) -> Result<u8, CborError> {
        let byte = *self.buf.get(self.pos).ok_or(CborError::UnexpectedEof)?;
        self.pos += 1;
        Ok(byte)
    }

    fn read_slice(&mut self, len: usize) -> Result<&'a [u8], CborError> {
        let end = self.pos.checked_add(len).ok_or(CborError::UnexpectedEof)?;
        let slice = self
            .buf
            .get(self.pos..end)
            .ok_or(CborError::UnexpectedEof)?;
        self.pos = end;
        Ok(slice)
    }
}

fn read_arg(cursor: &mut Cursor<'_>, info: u8) -> Result<u64, CborError> {
    match info {
        0..=23 => Ok(u64::from(info)),
        24 => Ok(u64::from(cursor.read_u8()?)),
        25 => {
            let b = cursor.read_slice(2)?;
            Ok(u64::from(u16::from_be_bytes([b[0], b[1]])))
        }
        26 => {
            let b = cursor.read_slice(4)?;
            Ok(u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])))
        }
        27 => {
            let b = cursor.read_slice(8)?;
            Ok(u64::from_be_bytes([
                b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
            ]))
        }
        other => Err(CborError::UnsupportedAdditionalInfo(other)),
    }
}

fn decode_value(cursor: &mut Cursor<'_>, depth: usize) -> Result<CborValue, CborError> {
    if depth >= MAX_CBOR_DEPTH {
        return Err(CborError::DepthLimitExceeded);
    }
    let head = cursor.read_u8()?;
    let major = head >> 5;
    let info = head & 0x1F;

    match major {
        0 => Ok(CborValue::Unsigned(read_arg(cursor, info)?)),
        1 => {
            let n = read_arg(cursor, info)?;
            let signed =
                i64::try_from(-1i128 - i128::from(n)).map_err(|_| CborError::IntegerOverflow)?;
            Ok(CborValue::Negative(signed))
        }
        2 => {
            let len_u64 = read_arg(cursor, info)?;
            let len =
                usize::try_from(len_u64).map_err(|_| CborError::CollectionTooLarge(len_u64))?;
            if len > cursor.remaining() {
                return Err(CborError::UnexpectedEof);
            }
            Ok(CborValue::Bytes(cursor.read_slice(len)?.to_vec()))
        }
        3 => {
            let len_u64 = read_arg(cursor, info)?;
            let len =
                usize::try_from(len_u64).map_err(|_| CborError::CollectionTooLarge(len_u64))?;
            if len > cursor.remaining() {
                return Err(CborError::UnexpectedEof);
            }
            let text = std::str::from_utf8(cursor.read_slice(len)?)
                .map_err(|_| CborError::InvalidUtf8)?
                .to_string();
            Ok(CborValue::Text(text))
        }
        4 => {
            let count_u64 = read_arg(cursor, info)?;
            let count =
                usize::try_from(count_u64).map_err(|_| CborError::CollectionTooLarge(count_u64))?;
            if count > MAX_CBOR_ITEMS {
                return Err(CborError::CollectionTooLarge(count_u64));
            }
            let mut items = Vec::with_capacity(count);
            for _ in 0..count {
                items.push(decode_value(cursor, depth + 1)?);
            }
            Ok(CborValue::Array(items))
        }
        5 => {
            let count_u64 = read_arg(cursor, info)?;
            let count =
                usize::try_from(count_u64).map_err(|_| CborError::CollectionTooLarge(count_u64))?;
            if count > MAX_CBOR_ITEMS {
                return Err(CborError::CollectionTooLarge(count_u64));
            }
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                let k = decode_value(cursor, depth + 1)?;
                let v = decode_value(cursor, depth + 1)?;
                entries.push((k, v));
            }
            Ok(CborValue::Map(entries))
        }
        6 => {
            // Semantic tag (rare in CTAP2): discard tag number and decode tagged item.
            let _tag = read_arg(cursor, info)?;
            decode_value(cursor, depth + 1)
        }
        7 => match info {
            20 => Ok(CborValue::Bool(false)),
            21 => Ok(CborValue::Bool(true)),
            22 | 23 => Ok(CborValue::Null),
            other => Err(CborError::UnsupportedSimpleValue(other)),
        },
        _ => Err(CborError::UnsupportedSimpleValue(head)),
    }
}

/// Decodes a COSE EC2 P-256 public key CBOR map into an uncompressed 65-byte SEC1 point.
pub fn parse_cose_p256_key(cose: &CborValue) -> Result<[u8; 65], &'static str> {
    let kty = cose.map_get_int(1).and_then(CborValue::as_i64);
    let crv = cose.map_get_int(-1).and_then(CborValue::as_i64);
    if kty != Some(2) || crv != Some(1) {
        return Err("expected COSE EC2 P-256 keyAgreement public key");
    }
    let x = cose
        .map_get_int(-2)
        .and_then(CborValue::as_bytes)
        .ok_or("COSE P-256 key missing X")?;
    let y = cose
        .map_get_int(-3)
        .and_then(CborValue::as_bytes)
        .ok_or("COSE P-256 key missing Y")?;
    if x.len() != 32 || y.len() != 32 {
        return Err("COSE P-256 coordinates must be 32 bytes each");
    }
    let mut sec1 = [0u8; 65];
    sec1[0] = 0x04;
    sec1[1..33].copy_from_slice(x);
    sec1[33..65].copy_from_slice(y);
    Ok(sec1)
}

/// Encodes an uncompressed 65-byte SEC1 P-256 public key as a COSE EC2 ECDH-ES+HKDF-256 CBOR map.
pub fn encode_cose_p256_key(sec1: &[u8]) -> Result<CborValue, &'static str> {
    if sec1.len() != 65 || sec1[0] != 0x04 {
        return Err("expected 65-byte uncompressed SEC1 P-256 public key");
    }
    Ok(CborValue::Map(vec![
        (CborValue::int(1), CborValue::int(2)),   // kty: EC2
        (CborValue::int(3), CborValue::int(-25)), // alg: ECDH-ES+HKDF-256
        (CborValue::int(-1), CborValue::int(1)),  // crv: P-256
        (CborValue::int(-2), CborValue::Bytes(sec1[1..33].to_vec())),
        (CborValue::int(-3), CborValue::Bytes(sec1[33..65].to_vec())),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_cbor_roundtrip_orders_cose_and_ctap2_map_keys_correctly() {
        // COSE EC2 P-256 key map: keys 1, 3, -1, -2, -3 must sort as:
        // major 0: 1, 3; then major 1: -1 (0x20), -2 (0x21), -3 (0x22).
        let cose_key = CborValue::Map(vec![
            (CborValue::int(-3), CborValue::Bytes(vec![0xBB; 32])),
            (CborValue::int(3), CborValue::int(-25)),
            (CborValue::int(-1), CborValue::int(1)),
            (CborValue::int(1), CborValue::int(2)),
            (CborValue::int(-2), CborValue::Bytes(vec![0xAA; 32])),
        ]);
        let encoded = encode_canonical(&cose_key);
        let decoded = decode(&encoded).unwrap();
        let entries = decoded.as_map().unwrap();
        let keys: Vec<i64> = entries.iter().map(|(k, _)| k.as_i64().unwrap()).collect();
        assert_eq!(keys, vec![1, 3, -1, -2, -3]);
        assert_eq!(decoded.map_get_int(3).unwrap().as_i64(), Some(-25));
        assert_eq!(
            decoded.map_get_int(-2).unwrap().as_bytes(),
            Some([0xAA; 32].as_slice())
        );
    }

    #[test]
    fn canonical_cbor_orders_text_keys_by_length_then_lexicographically() {
        let map = CborValue::Map(vec![
            (
                CborValue::Text("type".into()),
                CborValue::Text("public-key".into()),
            ),
            (
                CborValue::Text("id".into()),
                CborValue::Bytes(vec![1, 2, 3]),
            ),
            (CborValue::Text("up".into()), CborValue::Bool(true)),
        ]);
        let encoded = encode_canonical(&map);
        let decoded = decode(&encoded).unwrap();
        let keys: Vec<&str> = decoded
            .as_map()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_text().unwrap())
            .collect();
        assert_eq!(keys, vec!["id", "up", "type"]);
    }

    #[test]
    fn cbor_decoder_rejects_excessive_depth_and_truncated_or_trailing_bytes() {
        // 20 nested empty arrays exceeds MAX_CBOR_DEPTH (16)
        let deep = vec![0x81; 20];
        assert_eq!(decode(&deep), Err(CborError::DepthLimitExceeded));

        // Truncated byte string claiming 100 bytes
        let trunc = [0x58, 100, 0x01, 0x02];
        assert_eq!(decode(&trunc), Err(CborError::UnexpectedEof));

        // Trailing bytes rejected
        let trailing = [0x01, 0x02];
        assert_eq!(decode(&trailing), Err(CborError::TrailingBytes));
    }
}
