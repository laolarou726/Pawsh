//! RFC 6143 ZRLE (`16`) and TRLE (`15`) tile decoders (64×64 tiles, CPIXEL, zero-alloc steady state).

use crate::rfb::encodings::{DecoderBuffers, FramebufferTarget, inflate_persistent_bounded};
use crate::rfb::pixel::PixelConverter;
use crate::rfb::wire::{read_exact_reusable, read_u32_be};
use crate::rfb::{
    MAX_RECT_DECOMPRESSED_BYTES, MAX_WIRE_PAYLOAD_BYTES, RfbError, validate_rect_bounds,
};
use tokio::io::AsyncRead;

/// Decodes an RFB `ZRLE` (`16`) rectangle via the persistent session zlib stream.
#[allow(
    clippy::too_many_arguments,
    reason = "RFB ZRLE decoder requires reader, geometry, pixel converter, reusable buffers, and framebuffer target"
)]
pub async fn decode_zrle<R: AsyncRead + Unpin>(
    reader: &mut R,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    conv: &PixelConverter,
    bufs: &mut DecoderBuffers,
    fb: &mut FramebufferTarget<'_>,
) -> Result<usize, RfbError> {
    validate_rect_bounds(x, y, w, h, fb.width, fb.height)?;
    let comp_len = read_u32_be(reader).await? as usize;
    read_exact_reusable(
        reader,
        &mut bufs.wire_scratch,
        comp_len,
        MAX_WIRE_PAYLOAD_BYTES,
    )
    .await?;

    // Worst-case uncompressed ZRLE expansion: every 64x64 tile has 1 subencoding byte + raw CPIXELs.
    let tiles_x = usize::from(w).div_ceil(64);
    let tiles_y = usize::from(h).div_ceil(64);
    let max_expanded = usize::from(w)
        .saturating_mul(usize::from(h))
        .saturating_mul(conv.format().cpixel_bytes())
        .saturating_add(tiles_x.saturating_mul(tiles_y).saturating_mul(16))
        .min(MAX_RECT_DECOMPRESSED_BYTES);

    inflate_persistent_bounded(
        &mut bufs.zrle_stream,
        &bufs.wire_scratch,
        &mut bufs.inflate_scratch,
        Some(max_expanded),
        max_expanded,
    )?;

    decode_trle_tiles(&bufs.inflate_scratch, x, y, w, h, conv, fb)?;
    Ok(4 + comp_len)
}

/// Decodes uncompressed TRLE/ZRLE 64×64 tiles directly into `fb` with zero heap allocations.
pub fn decode_trle_tiles(
    data: &[u8],
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    conv: &PixelConverter,
    fb: &mut FramebufferTarget<'_>,
) -> Result<(), RfbError> {
    let cpixel_bytes = conv.format().cpixel_bytes();
    let mut pos: usize = 0;
    let mut palette = [[0u8; 4]; 128];

    let mut ty = 0u16;
    while ty < h {
        let th = (h - ty).min(64);
        let mut tx = 0u16;
        while tx < w {
            let tw = (w - tx).min(64);
            let subencoding = *data
                .get(pos)
                .ok_or_else(|| RfbError::Protocol("ZRLE truncated at tile header".to_string()))?;
            pos += 1;

            let tile_x = x + tx;
            let tile_y = y + ty;

            match subencoding {
                0 => {
                    // Raw tile: tw * th CPIXELs
                    let needed = usize::from(tw) * usize::from(th) * cpixel_bytes;
                    if pos + needed > data.len() {
                        return Err(RfbError::Protocol("ZRLE raw tile truncated".to_string()));
                    }
                    for row in 0..usize::from(th) {
                        let py = usize::from(tile_y) + row;
                        for col in 0..usize::from(tw) {
                            let color = conv.decode_cpixel(&data[pos..pos + cpixel_bytes]);
                            pos += cpixel_bytes;
                            fb.put_pixel(usize::from(tile_x) + col, py, color);
                        }
                    }
                }
                1 => {
                    // Solid tile: 1 CPIXEL
                    if pos + cpixel_bytes > data.len() {
                        return Err(RfbError::Protocol("ZRLE solid tile truncated".to_string()));
                    }
                    let color = conv.decode_cpixel(&data[pos..pos + cpixel_bytes]);
                    pos += cpixel_bytes;
                    fb.fill_rect(tile_x, tile_y, tw, th, color);
                }
                2..=16 => {
                    // Packed palette tile (1, 2, or 4 bits per pixel, row-padded to byte boundary)
                    let pal_size = usize::from(subencoding);
                    let pal_bytes = pal_size * cpixel_bytes;
                    if pos + pal_bytes > data.len() {
                        return Err(RfbError::Protocol(
                            "ZRLE packed palette truncated".to_string(),
                        ));
                    }
                    for slot in palette.iter_mut().take(pal_size) {
                        *slot = conv.decode_cpixel(&data[pos..pos + cpixel_bytes]);
                        pos += cpixel_bytes;
                    }
                    let bits_per_idx: usize = if pal_size == 2 {
                        1
                    } else if pal_size <= 4 {
                        2
                    } else {
                        4
                    };
                    let row_bytes = (usize::from(tw) * bits_per_idx).div_ceil(8);
                    let packed_total = row_bytes * usize::from(th);
                    if pos + packed_total > data.len() {
                        return Err(RfbError::Protocol(
                            "ZRLE packed indices truncated".to_string(),
                        ));
                    }
                    let mask = (1u8 << bits_per_idx) - 1;
                    for row in 0..usize::from(th) {
                        let row_slice = &data[pos..pos + row_bytes];
                        pos += row_bytes;
                        let py = usize::from(tile_y) + row;
                        for col in 0..usize::from(tw) {
                            let bit_off = col * bits_per_idx;
                            let byte = row_slice[bit_off / 8];
                            let shift = 8 - bits_per_idx - (bit_off % 8);
                            let idx = usize::from((byte >> shift) & mask).min(pal_size - 1);
                            fb.put_pixel(usize::from(tile_x) + col, py, palette[idx]);
                        }
                    }
                }
                128 => {
                    // Plain RLE: sequence of (CPIXEL, run_len)
                    let total_pixels = usize::from(tw) * usize::from(th);
                    let mut written = 0usize;
                    while written < total_pixels {
                        if pos + cpixel_bytes > data.len() {
                            return Err(RfbError::Protocol(
                                "ZRLE plain RLE pixel truncated".to_string(),
                            ));
                        }
                        let color = conv.decode_cpixel(&data[pos..pos + cpixel_bytes]);
                        pos += cpixel_bytes;
                        let run = read_rle_length(data, &mut pos)?;
                        if written.saturating_add(run) > total_pixels {
                            return Err(RfbError::Protocol(
                                "ZRLE plain RLE run overflows tile".to_string(),
                            ));
                        }
                        write_tile_run(fb, tile_x, tile_y, tw, written, run, color);
                        written += run;
                    }
                }
                130..=255 => {
                    // Palette RLE: paletteSize = subencoding - 128 (2..=127)
                    let pal_size = usize::from(subencoding - 128);
                    let pal_bytes = pal_size * cpixel_bytes;
                    if pos + pal_bytes > data.len() {
                        return Err(RfbError::Protocol(
                            "ZRLE palette RLE table truncated".to_string(),
                        ));
                    }
                    for slot in palette.iter_mut().take(pal_size) {
                        *slot = conv.decode_cpixel(&data[pos..pos + cpixel_bytes]);
                        pos += cpixel_bytes;
                    }
                    let total_pixels = usize::from(tw) * usize::from(th);
                    let mut written = 0usize;
                    while written < total_pixels {
                        let b = *data.get(pos).ok_or_else(|| {
                            RfbError::Protocol("ZRLE palette RLE index truncated".to_string())
                        })?;
                        pos += 1;
                        let idx = usize::from(b & 0x7F);
                        if idx >= pal_size {
                            return Err(RfbError::Protocol(format!(
                                "ZRLE palette index {idx} out of range ({pal_size})"
                            )));
                        }
                        let run = if (b & 0x80) != 0 {
                            read_rle_length(data, &mut pos)?
                        } else {
                            1
                        };
                        if written.saturating_add(run) > total_pixels {
                            return Err(RfbError::Protocol(
                                "ZRLE palette RLE run overflows tile".to_string(),
                            ));
                        }
                        write_tile_run(fb, tile_x, tile_y, tw, written, run, palette[idx]);
                        written += run;
                    }
                }
                other => {
                    return Err(RfbError::Protocol(format!(
                        "unsupported ZRLE subencoding {other}"
                    )));
                }
            }

            tx += 64;
        }
        ty += 64;
    }
    Ok(())
}

#[inline]
fn read_rle_length(data: &[u8], pos: &mut usize) -> Result<usize, RfbError> {
    let mut len = 1usize;
    loop {
        let b = *data
            .get(*pos)
            .ok_or_else(|| RfbError::Protocol("ZRLE RLE run length truncated".to_string()))?;
        *pos += 1;
        len = len.saturating_add(usize::from(b));
        if b != 255 {
            return Ok(len);
        }
    }
}

#[inline]
fn write_tile_run(
    fb: &mut FramebufferTarget<'_>,
    tile_x: u16,
    tile_y: u16,
    tw: u16,
    start_idx: usize,
    run: usize,
    color: [u8; 4],
) {
    let tw_usize = usize::from(tw);
    let mut idx = start_idx;
    let end = start_idx + run;
    while idx < end {
        let row = idx / tw_usize;
        let col = idx % tw_usize;
        let span = (tw_usize - col).min(end - idx);
        let py = usize::from(tile_y) + row;
        let px_start = usize::from(tile_x) + col;
        let off = (py * usize::from(fb.width) + px_start) * 4;
        let span_bytes = span * 4;
        if off + span_bytes <= fb.bgra.len() {
            for px in fb.bgra[off..off + span_bytes].as_chunks_mut::<4>().0 {
                px.copy_from_slice(&color);
            }
        }
        idx += span;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rfb::pixel::RfbPixelFormat;
    use flate2::{Compress, Compression, FlushCompress};

    #[tokio::test]
    async fn decodes_zrle_solid_packed_palette_plain_rle_and_palette_rle() {
        let conv = PixelConverter::new(RfbPixelFormat::bgra32_le());
        let mut bufs = DecoderBuffers::new();
        let mut fb_bytes = vec![0u8; 128 * 128 * 4];
        let mut fb = FramebufferTarget::new(128, 128, &mut fb_bytes);

        // Build 4 tiles across a 128x128 rect:
        // Tile (0,0): Solid blue [255, 0, 0]
        // Tile (64,0): Packed 2-color palette (red, green), alternating rows
        // Tile (0,64): Plain RLE (64*64 pixels of yellow [0, 255, 255])
        // Tile (64,64): Palette RLE (2 colors, 2048 each)
        let mut raw_zrle = Vec::new();
        // Tile (0,0): Solid
        raw_zrle.push(1);
        raw_zrle.extend_from_slice(&[255, 0, 0]);
        // Tile (64,0): Packed 2-color palette (1bpp, 8 bytes/row * 64 rows)
        raw_zrle.push(2);
        raw_zrle.extend_from_slice(&[0, 0, 255]); // idx 0 = red
        raw_zrle.extend_from_slice(&[0, 255, 0]); // idx 1 = green
        for _ in 0..64 {
            raw_zrle.extend_from_slice(&[0b1010_1010; 8]); // col 0 = idx 1 (green), col 1 = idx 0 (red)
        }
        // Tile (0,64): Plain RLE for 4096 pixels (run = 1 + 16*255 + 15 = 4096)
        raw_zrle.push(128);
        raw_zrle.extend_from_slice(&[0, 255, 255]); // yellow
        raw_zrle.extend(std::iter::repeat_n(255u8, 16));
        raw_zrle.push(15);
        // Tile (64,64): Palette RLE (subencoding 130 = 2 colors)
        raw_zrle.push(130);
        raw_zrle.extend_from_slice(&[10, 20, 30]); // idx 0
        raw_zrle.extend_from_slice(&[40, 50, 60]); // idx 1
        // 2048 of idx 0: 1 + 8*255 + 7 = 2048
        raw_zrle.push(0x80);
        raw_zrle.extend(std::iter::repeat_n(255u8, 8));
        raw_zrle.push(7);
        // 2048 of idx 1
        raw_zrle.push(0x80 | 1);
        raw_zrle.extend(std::iter::repeat_n(255u8, 8));
        raw_zrle.push(7);

        let mut comp = Compress::new(Compression::fast(), true);
        let mut zout = vec![0u8; raw_zrle.len() + 64];
        comp.compress(&raw_zrle, &mut zout, FlushCompress::Sync)
            .unwrap();
        let written = usize::try_from(comp.total_out()).unwrap();

        let mut wire = Vec::with_capacity(4 + written);
        wire.extend_from_slice(&u32::try_from(written).unwrap().to_be_bytes());
        wire.extend_from_slice(&zout[..written]);
        let mut cursor = wire.as_slice();
        decode_zrle(&mut cursor, 0, 0, 128, 128, &conv, &mut bufs, &mut fb)
            .await
            .unwrap();

        assert_eq!(&fb.bgra[0..4], &[255, 0, 0, 0xFF]);
        assert_eq!(&fb.bgra[64 * 4..64 * 4 + 4], &[0, 255, 0, 0xFF]);
        assert_eq!(&fb.bgra[65 * 4..65 * 4 + 4], &[0, 0, 255, 0xFF]);
        assert_eq!(
            &fb.bgra[(64 * 128) * 4..(64 * 128) * 4 + 4],
            &[0, 255, 255, 0xFF]
        );
        assert_eq!(
            &fb.bgra[(64 * 128 + 64) * 4..(64 * 128 + 64) * 4 + 4],
            &[10, 20, 30, 0xFF]
        );
        assert_eq!(
            &fb.bgra[(127 * 128 + 127) * 4..(127 * 128 + 127) * 4 + 4],
            &[40, 50, 60, 0xFF]
        );
    }
}
