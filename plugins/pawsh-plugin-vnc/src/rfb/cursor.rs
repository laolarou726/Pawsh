//! RFB cursor pseudo-encoding decoders (`RichCursor` -239, `XCursor` -240, `AlphaCursor` -314)
//! producing straight-alpha BGRA8 [`DesktopCursorState`] sprites.

use crate::rfb::pixel::PixelConverter;
use crate::rfb::wire::{read_exact_reusable, read_i32_be};
use crate::rfb::{MAX_CURSOR_DIM, RfbError, encoding_id};
use pawsh_core::{DesktopCursorShape, DesktopCursorState};
use std::sync::Arc;
use tokio::io::AsyncRead;

/// Decodes RFC 6143 `Cursor` / `RichCursor` (`-239`) pseudo-rectangle into [`DesktopCursorState`].
pub async fn decode_rich_cursor<R: AsyncRead + Unpin>(
    reader: &mut R,
    hotspot_x: u16,
    hotspot_y: u16,
    w: u16,
    h: u16,
    conv: &PixelConverter,
    scratch: &mut Vec<u8>,
) -> Result<(DesktopCursorState, usize), RfbError> {
    if w == 0 || h == 0 {
        return Ok((DesktopCursorState::Hidden, 0));
    }
    let bpp = conv.format().bytes_per_pixel();
    let pixel_bytes = usize::from(w) * usize::from(h) * bpp;
    let mask_row_bytes = usize::from(w).div_ceil(8);
    let mask_bytes = mask_row_bytes * usize::from(h);
    let total = pixel_bytes + mask_bytes;

    // Still drain stream safely even if cursor exceeds display cap.
    read_exact_reusable(reader, scratch, total, 1024 * 1024).await?;

    if w > MAX_CURSOR_DIM || h > MAX_CURSOR_DIM {
        return Ok((DesktopCursorState::SystemDefault, total));
    }

    let pixels = &scratch[..pixel_bytes];
    let mask = &scratch[pixel_bytes..total];
    let mut bgra = vec![0u8; usize::from(w) * usize::from(h) * 4];
    conv.convert_pixels_to_bgra(pixels, &mut bgra);

    let mut any_visible = false;
    for row in 0..usize::from(h) {
        let mask_row = &mask[row * mask_row_bytes..(row + 1) * mask_row_bytes];
        for col in 0..usize::from(w) {
            let bit = (mask_row[col / 8] >> (7 - (col % 8))) & 1;
            let dst = (row * usize::from(w) + col) * 4;
            if bit == 0 {
                bgra[dst] = 0;
                bgra[dst + 1] = 0;
                bgra[dst + 2] = 0;
                bgra[dst + 3] = 0;
            } else {
                any_visible = true;
            }
        }
    }

    if !any_visible {
        return Ok((DesktopCursorState::Hidden, total));
    }

    Ok((
        DesktopCursorState::Custom(Arc::new(DesktopCursorShape {
            width: u32::from(w),
            height: u32::from(h),
            hotspot_x: u32::from(hotspot_x.min(w.saturating_sub(1))),
            hotspot_y: u32::from(hotspot_y.min(h.saturating_sub(1))),
            bgra: Arc::from(bgra),
        })),
        total,
    ))
}

/// Decodes `XCursor` (`-240`) 2-color bitmap cursor into [`DesktopCursorState`].
pub async fn decode_x_cursor<R: AsyncRead + Unpin>(
    reader: &mut R,
    hotspot_x: u16,
    hotspot_y: u16,
    w: u16,
    h: u16,
    scratch: &mut Vec<u8>,
) -> Result<(DesktopCursorState, usize), RfbError> {
    if w == 0 || h == 0 {
        return Ok((DesktopCursorState::Hidden, 0));
    }
    let row_bytes = usize::from(w).div_ceil(8);
    let plane_bytes = row_bytes * usize::from(h);
    let total = 6 + plane_bytes * 2;
    read_exact_reusable(reader, scratch, total, 256 * 1024).await?;

    if w > MAX_CURSOR_DIM || h > MAX_CURSOR_DIM {
        return Ok((DesktopCursorState::SystemDefault, total));
    }

    let fg = [scratch[2], scratch[1], scratch[0], 0xFF]; // RGB -> BGRA
    let bg = [scratch[5], scratch[4], scratch[3], 0xFF];
    let bits = &scratch[6..6 + plane_bytes];
    let mask = &scratch[6 + plane_bytes..total];

    let mut bgra = vec![0u8; usize::from(w) * usize::from(h) * 4];
    let mut any_visible = false;
    for row in 0..usize::from(h) {
        for col in 0..usize::from(w) {
            let byte_idx = row * row_bytes + (col / 8);
            let shift = 7 - (col % 8);
            let visible = ((mask[byte_idx] >> shift) & 1) != 0;
            if visible {
                any_visible = true;
                let is_fg = ((bits[byte_idx] >> shift) & 1) != 0;
                let dst = (row * usize::from(w) + col) * 4;
                bgra[dst..dst + 4].copy_from_slice(if is_fg { &fg } else { &bg });
            }
        }
    }

    if !any_visible {
        return Ok((DesktopCursorState::Hidden, total));
    }
    Ok((
        DesktopCursorState::Custom(Arc::new(DesktopCursorShape {
            width: u32::from(w),
            height: u32::from(h),
            hotspot_x: u32::from(hotspot_x.min(w.saturating_sub(1))),
            hotspot_y: u32::from(hotspot_y.min(h.saturating_sub(1))),
            bgra: Arc::from(bgra),
        })),
        total,
    ))
}

/// Decodes `AlphaCursor` (`-314`, encoding=Raw ARGB/RGBA premultiplied or straight) into [`DesktopCursorState`].
pub async fn decode_alpha_cursor<R: AsyncRead + Unpin>(
    reader: &mut R,
    hotspot_x: u16,
    hotspot_y: u16,
    w: u16,
    h: u16,
    scratch: &mut Vec<u8>,
) -> Result<(DesktopCursorState, usize), RfbError> {
    if w == 0 || h == 0 {
        return Ok((DesktopCursorState::Hidden, 0));
    }
    let encoding = read_i32_be(reader).await?;
    if encoding != encoding_id::RAW {
        return Err(RfbError::Protocol(format!(
            "unsupported AlphaCursor inner encoding {encoding}"
        )));
    }
    let pixel_bytes = usize::from(w) * usize::from(h) * 4;
    read_exact_reusable(reader, scratch, pixel_bytes, 1024 * 1024).await?;
    if w > MAX_CURSOR_DIM || h > MAX_CURSOR_DIM {
        return Ok((DesktopCursorState::SystemDefault, 4 + pixel_bytes));
    }

    // Wire format for RFB AlphaCursor is 32-bit big-endian [A, R, G, B] (premultiplied or straight)
    // or server pixel format — convert [A, R, G, B] -> GPUI BGRA8 [B, G, R, A].
    let mut bgra = vec![0u8; pixel_bytes];
    let mut any_visible = false;
    for (src, dst) in scratch[..pixel_bytes]
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bgra.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = src[0];
        if a > 0 {
            any_visible = true;
        }
        dst[0] = src[3];
        dst[1] = src[2];
        dst[2] = src[1];
        dst[3] = a;
    }

    if !any_visible {
        return Ok((DesktopCursorState::Hidden, 4 + pixel_bytes));
    }
    Ok((
        DesktopCursorState::Custom(Arc::new(DesktopCursorShape {
            width: u32::from(w),
            height: u32::from(h),
            hotspot_x: u32::from(hotspot_x.min(w.saturating_sub(1))),
            hotspot_y: u32::from(hotspot_y.min(h.saturating_sub(1))),
            bgra: Arc::from(bgra),
        })),
        4 + pixel_bytes,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rfb::pixel::RfbPixelFormat;

    #[tokio::test]
    async fn decodes_rich_cursor_mask_and_hotspot() {
        let conv = PixelConverter::new(RfbPixelFormat::bgra32_le());
        let mut scratch = Vec::new();
        // 2x2 cursor: 4 BGRA pixels + 2-byte mask (row 0 = 0b1000_0000, row 1 = 0b0100_0000)
        let wire: Vec<u8> = vec![
            10,
            20,
            30,
            0, // (0,0) visible
            40,
            50,
            60,
            0, // (1,0) masked out
            70,
            80,
            90,
            0, // (0,1) masked out
            100,
            110,
            120,
            0, // (1,1) visible
            0b1000_0000,
            0b0100_0000,
        ];
        let mut c = wire.as_slice();
        let (state, read) = decode_rich_cursor(&mut c, 1, 1, 2, 2, &conv, &mut scratch)
            .await
            .unwrap();
        assert_eq!(read, wire.len());
        match state {
            DesktopCursorState::Custom(shape) => {
                assert_eq!((shape.width, shape.height), (2, 2));
                assert_eq!((shape.hotspot_x, shape.hotspot_y), (1, 1));
                assert_eq!(&shape.bgra[0..4], &[10, 20, 30, 0xFF]);
                assert_eq!(&shape.bgra[4..8], &[0, 0, 0, 0]);
                assert_eq!(&shape.bgra[8..12], &[0, 0, 0, 0]);
                assert_eq!(&shape.bgra[12..16], &[100, 110, 120, 0xFF]);
            }
            other => panic!("expected custom cursor, got {other:?}"),
        }
    }
}
