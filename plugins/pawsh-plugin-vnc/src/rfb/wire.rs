//! Zero-panic async RFB 3.8 wire readers and zero-allocation `BytesMut` message encoders.

use crate::rfb::pixel::RfbPixelFormat;
use crate::rfb::{MAX_WIRE_PAYLOAD_BYTES, RfbError, RfbScreen, client_msg, ext_clipboard};
use bytes::{BufMut, BytesMut};
use flate2::Compression;
use flate2::write::ZlibEncoder;
use std::io::Write;
use tokio::io::{AsyncRead, AsyncReadExt};

/// Reads a single byte from `reader`.
#[inline]
pub async fn read_u8<R: AsyncRead + Unpin>(reader: &mut R) -> Result<u8, RfbError> {
    let mut b = [0u8; 1];
    reader.read_exact(&mut b).await?;
    Ok(b[0])
}

/// Reads a big-endian `u16` from `reader`.
#[inline]
pub async fn read_u16_be<R: AsyncRead + Unpin>(reader: &mut R) -> Result<u16, RfbError> {
    let mut b = [0u8; 2];
    reader.read_exact(&mut b).await?;
    Ok(u16::from_be_bytes(b))
}

/// Reads a big-endian `u32` from `reader`.
#[inline]
pub async fn read_u32_be<R: AsyncRead + Unpin>(reader: &mut R) -> Result<u32, RfbError> {
    let mut b = [0u8; 4];
    reader.read_exact(&mut b).await?;
    Ok(u32::from_be_bytes(b))
}

/// Reads a big-endian `i32` from `reader`.
#[inline]
pub async fn read_i32_be<R: AsyncRead + Unpin>(reader: &mut R) -> Result<i32, RfbError> {
    let mut b = [0u8; 4];
    reader.read_exact(&mut b).await?;
    Ok(i32::from_be_bytes(b))
}

/// Reads `len` bytes into reusable `buf` (resizing without reallocating if capacity permits),
/// rejecting lengths exceeding `limit`.
pub async fn read_exact_reusable<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    len: usize,
    limit: usize,
) -> Result<(), RfbError> {
    if len > limit {
        return Err(RfbError::PayloadLimitExceeded { size: len, limit });
    }
    buf.clear();
    buf.resize(len, 0);
    if len > 0 {
        reader.read_exact(buf).await?;
    }
    Ok(())
}

/// Reads a `u32`-length-prefixed UTF-8/lossy string bounded by `limit`.
pub async fn read_bounded_string<R: AsyncRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> Result<String, RfbError> {
    let len = read_u32_be(reader).await? as usize;
    if len > limit {
        return Err(RfbError::PayloadLimitExceeded { size: len, limit });
    }
    let mut raw = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut raw).await?;
    }
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

/// Reads a Tight compact length (1..=3 bytes, 7 bits per byte, MSB continuation flag).
pub async fn read_compact_len<R: AsyncRead + Unpin>(reader: &mut R) -> Result<usize, RfbError> {
    let b0 = read_u8(reader).await?;
    let mut len = usize::from(b0 & 0x7F);
    if (b0 & 0x80) != 0 {
        let b1 = read_u8(reader).await?;
        len |= usize::from(b1 & 0x7F) << 7;
        if (b1 & 0x80) != 0 {
            let b2 = read_u8(reader).await?;
            len |= usize::from(b2) << 14;
        }
    }
    if len > MAX_WIRE_PAYLOAD_BYTES {
        return Err(RfbError::PayloadLimitExceeded {
            size: len,
            limit: MAX_WIRE_PAYLOAD_BYTES,
        });
    }
    Ok(len)
}

/// Skips `count` bytes cleanly without unbounded allocation.
pub async fn skip_bytes<R: AsyncRead + Unpin>(
    reader: &mut R,
    mut count: usize,
) -> Result<(), RfbError> {
    let mut sink = [0u8; 256];
    while count > 0 {
        let chunk = count.min(sink.len());
        reader.read_exact(&mut sink[..chunk]).await?;
        count -= chunk;
    }
    Ok(())
}

/// Encodes `SetPixelFormat` (client message 0, 20 bytes).
pub fn encode_set_pixel_format(out: &mut BytesMut, pf: &RfbPixelFormat) {
    out.reserve(20);
    out.put_u8(client_msg::SET_PIXEL_FORMAT);
    out.put_slice(&[0u8; 3]);
    out.put_slice(&pf.to_wire_bytes());
}

/// Encodes `SetEncodings` (client message 2).
pub fn encode_set_encodings(out: &mut BytesMut, encodings: &[i32]) {
    let count = encodings.len().min(usize::from(u16::MAX));
    let count_u16 = u16::try_from(count).unwrap_or(u16::MAX);
    out.reserve(4 + count * 4);
    out.put_u8(client_msg::SET_ENCODINGS);
    out.put_u8(0);
    out.put_u16(count_u16);
    for &enc in &encodings[..count] {
        out.put_i32(enc);
    }
}

/// Encodes `FramebufferUpdateRequest` (client message 3, 10 bytes).
pub fn encode_fbu_request(
    out: &mut BytesMut,
    incremental: bool,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
) {
    out.reserve(10);
    out.put_u8(client_msg::FRAMEBUFFER_UPDATE_REQUEST);
    out.put_u8(u8::from(incremental));
    out.put_u16(x);
    out.put_u16(y);
    out.put_u16(width);
    out.put_u16(height);
}

/// Encodes RFC 6143 `KeyEvent` (client message 4, 8 bytes).
pub fn encode_key_event(out: &mut BytesMut, down: bool, keysym: u32) {
    out.reserve(8);
    out.put_u8(client_msg::KEY_EVENT);
    out.put_u8(u8::from(down));
    out.put_u16(0);
    out.put_u32(keysym);
}

/// Encodes QEMU Extended Key Event (client message 255, submessage 0, 12 bytes).
///
/// `rfb_keycode` is the XT/AT scancode encoded in RFB/QEMU convention:
/// standard scancode `0x01..=0x7F`, or extended (`E0 xx`) mapped to `0x80 | xx` (e.g. `E0 48` -> `0xC8`).
pub fn encode_qemu_extended_key_event(
    out: &mut BytesMut,
    down: bool,
    keysym: u32,
    rfb_keycode: u32,
) {
    out.reserve(12);
    out.put_u8(client_msg::QEMU_CLIENT_MESSAGE);
    out.put_u8(0); // submessage 0 = extended key event
    out.put_u16(u16::from(down));
    out.put_u32(keysym);
    out.put_u32(rfb_keycode);
}

/// Converts a `DesktopScancode { code, extended }` into the QEMU RFB keycode (`u32`).
#[inline]
pub const fn xt_scancode_to_qemu_rfb_keycode(code: u8, extended: bool) -> u32 {
    if extended {
        0x80 | (code as u32)
    } else {
        code as u32
    }
}

/// Encodes `PointerEvent` (client message 5, 6 bytes).
pub fn encode_pointer_event(out: &mut BytesMut, button_mask: u8, x: u16, y: u16) {
    out.reserve(6);
    out.put_u8(client_msg::POINTER_EVENT);
    out.put_u8(button_mask);
    out.put_u16(x);
    out.put_u16(y);
}

/// Encodes RFC 6143 Latin-1 `ClientCutText` (client message 6).
///
/// Non-Latin-1 codepoints are transliterated safely to `?` to conform to ISO-8859-1 wire format
/// when `ExtendedClipboard` is unavailable.
pub fn encode_client_cut_text_latin1(out: &mut BytesMut, text: &str, max_bytes: usize) {
    let mut latin1 = Vec::with_capacity(text.len().min(max_bytes));
    for ch in text.chars() {
        if latin1.len() >= max_bytes {
            break;
        }
        let code = ch as u32;
        if code <= 0xFF {
            // Safe truncation: `code <= 0xFF`.
            latin1.push(u8::try_from(code).unwrap_or(b'?'));
        } else {
            latin1.push(b'?');
        }
    }
    let len_u32 = u32::try_from(latin1.len()).unwrap_or(u32::MAX);
    out.reserve(8 + latin1.len());
    out.put_u8(client_msg::CLIENT_CUT_TEXT);
    out.put_slice(&[0u8; 3]);
    out.put_u32(len_u32);
    out.put_slice(&latin1);
}

/// Decodes RFC 6143 ISO-8859-1 bytes to UTF-8 `String` (also accepts valid UTF-8 cleanly when
/// servers violate RFC 6143 and send raw UTF-8).
pub fn decode_server_cut_text(raw: &[u8]) -> String {
    if let Ok(utf8) = std::str::from_utf8(raw) {
        return utf8.to_string();
    }
    raw.iter().map(|&b| char::from(b)).collect()
}

/// Encodes ExtendedClipboard `Caps` advertisement supporting UTF-8 text (`FORMAT_TEXT`).
pub fn encode_extended_clipboard_caps(out: &mut BytesMut, max_text_bytes: u32) {
    let flags = ext_clipboard::ACTION_CAPS
        | ext_clipboard::ACTION_NOTIFY
        | ext_clipboard::ACTION_REQUEST
        | ext_clipboard::ACTION_PEEK
        | ext_clipboard::ACTION_PROVIDE
        | ext_clipboard::FORMAT_TEXT;
    // ExtendedClipboard uses a negative signed i32 length in ClientCutText header.
    let payload_len: i32 = 8; // flags (4) + max_size for FORMAT_TEXT (4)
    out.reserve(8 + 8);
    out.put_u8(client_msg::CLIENT_CUT_TEXT);
    out.put_slice(&[0u8; 3]);
    out.put_i32(-payload_len);
    out.put_u32(flags);
    out.put_u32(max_text_bytes);
}

/// Encodes ExtendedClipboard `Provide` carrying zlib-compressed UTF-8 text (NUL-terminated per spec).
pub fn encode_extended_clipboard_utf8(out: &mut BytesMut, text: &str, max_bytes: usize) -> bool {
    let mut clipped = text;
    if clipped.len() > max_bytes {
        let mut end = max_bytes;
        while end > 0 && !clipped.is_char_boundary(end) {
            end -= 1;
        }
        clipped = &clipped[..end];
    }

    // Spec format: u32 text_len_with_nul + UTF-8 bytes + '\0', zlib-compressed.
    let text_with_nul_len = u32::try_from(clipped.len().saturating_add(1)).unwrap_or(u32::MAX);
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    if encoder.write_all(&text_with_nul_len.to_be_bytes()).is_err()
        || encoder.write_all(clipped.as_bytes()).is_err()
        || encoder.write_all(&[0u8]).is_err()
    {
        return false;
    }
    let Ok(compressed) = encoder.finish() else {
        return false;
    };
    let payload_len = compressed.len().saturating_add(4);
    let Ok(payload_i32) = i32::try_from(payload_len) else {
        return false;
    };

    out.reserve(8 + payload_len);
    out.put_u8(client_msg::CLIENT_CUT_TEXT);
    out.put_slice(&[0u8; 3]);
    out.put_i32(-payload_i32);
    out.put_u32(ext_clipboard::ACTION_PROVIDE | ext_clipboard::FORMAT_TEXT);
    out.put_slice(&compressed);
    true
}

/// Encodes `EnableContinuousUpdates` (client message 150, 10 bytes).
pub fn encode_enable_continuous_updates(
    out: &mut BytesMut,
    enable: bool,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
) {
    out.reserve(10);
    out.put_u8(client_msg::ENABLE_CONTINUOUS_UPDATES);
    out.put_u8(u8::from(enable));
    out.put_u16(x);
    out.put_u16(y);
    out.put_u16(width);
    out.put_u16(height);
}

/// Encodes `Fence` (client message 248, `9 + payload.len()` bytes; payload <= 64 bytes per spec).
pub fn encode_fence(out: &mut BytesMut, flags: u32, payload: &[u8]) {
    let clamped_len = payload.len().min(64);
    let len_u8 = u8::try_from(clamped_len).unwrap_or(64);
    out.reserve(9 + clamped_len);
    out.put_u8(client_msg::FENCE);
    out.put_slice(&[0u8; 3]);
    out.put_u32(flags);
    out.put_u8(len_u8);
    out.put_slice(&payload[..clamped_len]);
}

/// Encodes `SetDesktopSize` (client message 251, ExtendedDesktopSize).
pub fn encode_set_desktop_size(out: &mut BytesMut, width: u16, height: u16, screens: &[RfbScreen]) {
    let count = screens.len().min(usize::from(u8::MAX));
    let count_u8 = u8::try_from(count).unwrap_or(u8::MAX);
    out.reserve(8 + count * 16);
    out.put_u8(client_msg::SET_DESKTOP_SIZE);
    out.put_u8(0);
    out.put_u16(width);
    out.put_u16(height);
    out.put_u8(count_u8);
    out.put_u8(0);
    for scr in &screens[..count] {
        out.put_u32(scr.id);
        out.put_u16(scr.x);
        out.put_u16(scr.y);
        out.put_u16(scr.width);
        out.put_u16(scr.height);
        out.put_u32(scr.flags);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rfb::encoding_id;

    #[test]
    fn encodes_core_client_messages_to_exact_wire_bytes() {
        let mut buf = BytesMut::new();
        encode_fbu_request(&mut buf, true, 10, 20, 1280, 720);
        assert_eq!(&buf[..], &[3, 1, 0, 10, 0, 20, 5, 0, 2, 208]);

        buf.clear();
        encode_key_event(&mut buf, true, 0xFFE3);
        assert_eq!(&buf[..], &[4, 1, 0, 0, 0, 0, 0xFF, 0xE3]);

        buf.clear();
        encode_qemu_extended_key_event(&mut buf, true, 0x0061, 0x1E);
        assert_eq!(&buf[..], &[255, 0, 0, 1, 0, 0, 0, 0x61, 0, 0, 0, 0x1E]);

        buf.clear();
        encode_pointer_event(&mut buf, 0b0000_0001, 300, 400);
        assert_eq!(&buf[..], &[5, 1, 1, 44, 1, 144]);

        buf.clear();
        encode_set_encodings(&mut buf, &[encoding_id::TIGHT, encoding_id::RAW]);
        assert_eq!(&buf[..], &[2, 0, 0, 2, 0, 0, 0, 7, 0, 0, 0, 0]);
    }

    #[tokio::test]
    async fn reads_tight_compact_lengths_all_three_tiers() {
        let mut s1: &[u8] = &[42];
        assert_eq!(read_compact_len(&mut s1).await.unwrap(), 42);

        let mut s2: &[u8] = &[0x80 | 0x05, 0x02]; // (2 << 7) | 5 = 261
        assert_eq!(read_compact_len(&mut s2).await.unwrap(), 261);

        let mut s3: &[u8] = &[0x80 | 0x01, 0x80 | 0x02, 0x03]; // (3 << 14) | (2 << 7) | 1
        assert_eq!(
            read_compact_len(&mut s3).await.unwrap(),
            (3 << 14) | (2 << 7) | 1
        );
    }

    #[test]
    fn decodes_both_utf8_and_latin1_server_cut_text() {
        assert_eq!(
            decode_server_cut_text("hello 世界".as_bytes()),
            "hello 世界"
        );
        // ISO-8859-1 "café" (`0xE9` is invalid standalone UTF-8)
        assert_eq!(decode_server_cut_text(b"caf\xE9"), "café");
    }
}
