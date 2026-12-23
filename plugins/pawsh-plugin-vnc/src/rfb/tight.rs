//! High-performance RFB `Tight` (`7`) encoding decoder:
//! - 4 persistent individually-resettable zlib streams
//! - `Fill` (solid TPIXEL fill)
//! - `JPEG` decoded directly to GPUI-native BGRA8 via `zune-jpeg` SIMD into reusable scratch
//! - `Basic` (`Copy`, 2-color 1bpp & ≤256-color 8bpp `Palette`, and `Gradient` filters)

use crate::rfb::encodings::{DecoderBuffers, FramebufferTarget, inflate_persistent_bounded};
use crate::rfb::pixel::PixelConverter;
use crate::rfb::wire::{read_compact_len, read_exact_reusable, read_u8};
use crate::rfb::{
    MAX_RECT_DECOMPRESSED_BYTES, MAX_WIRE_PAYLOAD_BYTES, RfbError, validate_rect_bounds,
};
use tokio::io::AsyncRead;
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// Sub-type tag returned for telemetry classification (`Tight+JPEG` vs `Tight`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TightSubkind {
    Fill,
    Jpeg,
    Basic,
}

/// Decodes an RFB `Tight` (`7`) rectangle directly into `fb` with zero steady-state allocations.
#[allow(
    clippy::too_many_arguments,
    reason = "hot-path Tight decoder needs geometry, converter, persistent buffers, and framebuffer target"
)]
pub async fn decode_tight<R: AsyncRead + Unpin>(
    reader: &mut R,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    conv: &PixelConverter,
    bufs: &mut DecoderBuffers,
    fb: &mut FramebufferTarget<'_>,
) -> Result<(usize, TightSubkind), RfbError> {
    validate_rect_bounds(x, y, w, h, fb.width, fb.height)?;
    let comp_ctl = read_u8(reader).await?;
    let mut bytes_read = 1usize;

    // Bits 0..=3 reset the corresponding persistent zlib streams before decoding.
    for (stream_idx, stream) in bufs.tight_streams.iter_mut().enumerate() {
        if (comp_ctl & (1 << stream_idx)) != 0 {
            stream.reset(true);
        }
    }

    let mode = comp_ctl >> 4;
    match mode {
        0x08 => {
            // Fill compression: single TPIXEL fills the entire rectangle.
            let tpx = conv.format().tight_pixel_bytes();
            read_exact_reusable(reader, &mut bufs.wire_scratch, tpx, 4).await?;
            bytes_read += tpx;
            let color = conv.decode_tpixel(&bufs.wire_scratch);
            fb.fill_rect(x, y, w, h, color);
            Ok((bytes_read, TightSubkind::Fill))
        }
        0x09 => {
            // JPEG compression: compact length + baseline/progressive JPEG stream -> BGRA8 SIMD.
            let jpeg_len = read_compact_len(reader).await?;
            bytes_read += compact_len_wire_size(jpeg_len);
            read_exact_reusable(
                reader,
                &mut bufs.wire_scratch,
                jpeg_len,
                MAX_WIRE_PAYLOAD_BYTES,
            )
            .await?;
            bytes_read += jpeg_len;

            decode_jpeg_rect_into_fb(&bufs.wire_scratch, x, y, w, h, &mut bufs.jpeg_scratch, fb)?;
            Ok((bytes_read, TightSubkind::Jpeg))
        }
        0x00..=0x07 => {
            // Basic compression: stream_id = bits 4..5, read_filter_id = bit 6.
            let stream_id = usize::from(mode & 0x03);
            let has_explicit_filter = (mode & 0x04) != 0;
            let filter_id = if has_explicit_filter {
                bytes_read += 1;
                read_u8(reader).await?
            } else {
                0 // CopyFilter default
            };

            let basic_bytes =
                decode_tight_basic(reader, x, y, w, h, stream_id, filter_id, conv, bufs, fb)
                    .await?;
            Ok((bytes_read + basic_bytes, TightSubkind::Basic))
        }
        other => Err(RfbError::Protocol(format!(
            "unsupported Tight compression control mode 0x{other:X}"
        ))),
    }
}

/// Decodes a JPEG rectangle directly to GPUI-native BGRA8 using `zune-jpeg` SIMD into reusable
/// `jpeg_scratch` and blits rows into `fb`.
pub fn decode_jpeg_rect_into_fb(
    jpeg_bytes: &[u8],
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    jpeg_scratch: &mut Vec<u8>,
    fb: &mut FramebufferTarget<'_>,
) -> Result<(), RfbError> {
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::BGRA)
        .set_max_width(usize::from(w).max(1))
        .set_max_height(usize::from(h).max(1));
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg_bytes), options);
    decoder
        .decode_headers()
        .map_err(|err| RfbError::Jpeg(format!("JPEG header error: {err:?}")))?;
    let is_luma = decoder.info().is_some_and(|info| info.components == 1);
    if is_luma {
        decoder.set_options(options.jpeg_set_out_colorspace(ColorSpace::Luma));
    }
    let Some((img_w, img_h)) = decoder.dimensions() else {
        return Err(RfbError::Jpeg("JPEG missing dimensions".to_string()));
    };
    let out_size = decoder
        .output_buffer_size()
        .ok_or_else(|| RfbError::Jpeg("JPEG output buffer size unavailable".to_string()))?;
    if out_size > MAX_RECT_DECOMPRESSED_BYTES {
        return Err(RfbError::PayloadLimitExceeded {
            size: out_size,
            limit: MAX_RECT_DECOMPRESSED_BYTES,
        });
    }

    jpeg_scratch.clear();
    jpeg_scratch.resize(out_size, 0);
    decoder
        .decode_into(jpeg_scratch)
        .map_err(|err| RfbError::Jpeg(format!("JPEG decode error: {err:?}")))?;

    let copy_w = img_w.min(usize::from(w));
    let copy_h = img_h.min(usize::from(h));
    let fb_stride = fb.stride();
    let dst_x_off = usize::from(x) * 4;

    if is_luma {
        for row in 0..copy_h {
            let src_start = row * img_w;
            let dst_start = (usize::from(y) + row) * fb_stride + dst_x_off;
            let dst_end = dst_start + copy_w * 4;
            if src_start + copy_w <= jpeg_scratch.len() && dst_end <= fb.bgra.len() {
                for (&luma, px) in jpeg_scratch[src_start..src_start + copy_w].iter().zip(
                    fb.bgra[dst_start..dst_end]
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut(),
                ) {
                    *px = [luma, luma, luma, 0xFF];
                }
            }
        }
    } else {
        let src_stride = img_w * 4;
        let row_bytes = copy_w * 4;
        for row in 0..copy_h {
            let src_start = row * src_stride;
            let dst_start = (usize::from(y) + row) * fb_stride + dst_x_off;
            if src_start + row_bytes <= jpeg_scratch.len() && dst_start + row_bytes <= fb.bgra.len()
            {
                fb.bgra[dst_start..dst_start + row_bytes]
                    .copy_from_slice(&jpeg_scratch[src_start..src_start + row_bytes]);
            }
        }
    }
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "Tight Basic sub-decoder coordinates filter, stream_id, geometry, and reusable buffers"
)]
async fn decode_tight_basic<R: AsyncRead + Unpin>(
    reader: &mut R,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    stream_id: usize,
    filter_id: u8,
    conv: &PixelConverter,
    bufs: &mut DecoderBuffers,
    fb: &mut FramebufferTarget<'_>,
) -> Result<usize, RfbError> {
    let tpx = conv.format().tight_pixel_bytes();
    let rw = usize::from(w);
    let rh = usize::from(h);

    match filter_id {
        0 => {
            // CopyFilter: rw * rh * tpx uncompressed bytes.
            let expected = rw.checked_mul(rh).and_then(|n| n.checked_mul(tpx)).ok_or(
                RfbError::PayloadLimitExceeded {
                    size: usize::MAX,
                    limit: MAX_RECT_DECOMPRESSED_BYTES,
                },
            )?;
            let read_len = read_tight_data_block(reader, stream_id, expected, bufs).await?;
            let data = &bufs.inflate_scratch[..expected];
            blit_tight_tpixels(data, x, y, w, h, tpx, conv, fb);
            Ok(read_len)
        }
        1 => {
            // PaletteFilter: u8 (num_colors - 1), then num_colors * TPIXEL palette.
            let num_colors = usize::from(read_u8(reader).await?) + 1;
            let mut bytes_read = 1usize;
            let pal_bytes = num_colors * tpx;
            read_exact_reusable(reader, &mut bufs.wire_scratch, pal_bytes, 256 * 4).await?;
            bytes_read += pal_bytes;

            let mut palette = [[0u8; 4]; 256];
            for (i, slot) in palette.iter_mut().take(num_colors).enumerate() {
                *slot = conv.decode_tpixel(&bufs.wire_scratch[i * tpx..(i + 1) * tpx]);
            }

            if num_colors == 2 {
                // 1bpp packed indices, row-aligned to byte boundary.
                let row_bytes = rw.div_ceil(8);
                let expected = row_bytes * rh;
                let data_read = read_tight_data_block(reader, stream_id, expected, bufs).await?;
                bytes_read += data_read;

                let data = &bufs.inflate_scratch[..expected];
                for row in 0..rh {
                    let row_slice = &data[row * row_bytes..(row + 1) * row_bytes];
                    let py = usize::from(y) + row;
                    for col in 0..rw {
                        let idx = usize::from((row_slice[col / 8] >> (7 - (col % 8))) & 1);
                        fb.put_pixel(usize::from(x) + col, py, palette[idx]);
                    }
                }
            } else {
                // 8bpp indices.
                let expected = rw * rh;
                let data_read = read_tight_data_block(reader, stream_id, expected, bufs).await?;
                bytes_read += data_read;

                let data = &bufs.inflate_scratch[..expected];
                for row in 0..rh {
                    let row_slice = &data[row * rw..(row + 1) * rw];
                    let py = usize::from(y) + row;
                    for (col, &idx_u8) in row_slice.iter().enumerate() {
                        let idx = usize::from(idx_u8).min(num_colors - 1);
                        fb.put_pixel(usize::from(x) + col, py, palette[idx]);
                    }
                }
            }
            Ok(bytes_read)
        }
        2 => {
            // GradientFilter: only valid for true-color; 3-byte TPIXEL [R, G, B] differences.
            if !conv.format().true_color {
                return Err(RfbError::Protocol(
                    "Tight GradientFilter requires true-color PixelFormat".to_string(),
                ));
            }
            let expected = rw.checked_mul(rh).and_then(|n| n.checked_mul(tpx)).ok_or(
                RfbError::PayloadLimitExceeded {
                    size: usize::MAX,
                    limit: MAX_RECT_DECOMPRESSED_BYTES,
                },
            )?;
            let read_len = read_tight_data_block(reader, stream_id, expected, bufs).await?;
            apply_tight_gradient_filter(
                &bufs.inflate_scratch[..expected],
                x,
                y,
                w,
                h,
                tpx,
                conv,
                &mut bufs.gradient_prev_row,
                &mut bufs.gradient_curr_row,
                fb,
            );
            Ok(read_len)
        }
        other => Err(RfbError::Protocol(format!(
            "unsupported Tight filter_id {other}"
        ))),
    }
}

/// Reads either raw (< 12 uncompressed bytes) or compact-len + zlib-compressed Tight data into
/// `bufs.inflate_scratch[..expected]`.
async fn read_tight_data_block<R: AsyncRead + Unpin>(
    reader: &mut R,
    stream_id: usize,
    expected: usize,
    bufs: &mut DecoderBuffers,
) -> Result<usize, RfbError> {
    if expected > MAX_RECT_DECOMPRESSED_BYTES {
        return Err(RfbError::PayloadLimitExceeded {
            size: expected,
            limit: MAX_RECT_DECOMPRESSED_BYTES,
        });
    }
    if expected < 12 {
        read_exact_reusable(reader, &mut bufs.inflate_scratch, expected, 12).await?;
        return Ok(expected);
    }

    let comp_len = read_compact_len(reader).await?;
    let hdr_len = compact_len_wire_size(comp_len);
    read_exact_reusable(
        reader,
        &mut bufs.wire_scratch,
        comp_len,
        MAX_WIRE_PAYLOAD_BYTES,
    )
    .await?;
    inflate_persistent_bounded(
        &mut bufs.tight_streams[stream_id],
        &bufs.wire_scratch,
        &mut bufs.inflate_scratch,
        Some(expected),
        expected,
    )?;
    if bufs.inflate_scratch.len() < expected {
        return Err(RfbError::Zlib(format!(
            "Tight stream {stream_id} underflow: got {}, expected {expected}",
            bufs.inflate_scratch.len()
        )));
    }
    Ok(hdr_len + comp_len)
}

#[allow(
    clippy::too_many_arguments,
    reason = "Tight TPIXEL blit helper avoids extra indirection on hot path"
)]
fn blit_tight_tpixels(
    data: &[u8],
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    tpx: usize,
    conv: &PixelConverter,
    fb: &mut FramebufferTarget<'_>,
) {
    let rw = usize::from(w);
    let rh = usize::from(h);
    let fb_stride = fb.stride();
    let dst_x_off = usize::from(x) * 4;

    if conv.format().uses_tight_tpixel() {
        // Fast path: 3-byte RGB -> 4-byte BGRA8.
        let mut src_off = 0usize;
        for row in 0..rh {
            let dst_start = (usize::from(y) + row) * fb_stride + dst_x_off;
            let dst_end = dst_start + rw * 4;
            if dst_end > fb.bgra.len() || src_off + rw * 3 > data.len() {
                break;
            }
            for (s, d) in data[src_off..src_off + rw * 3]
                .as_chunks::<3>()
                .0
                .iter()
                .zip(
                    fb.bgra[dst_start..dst_end]
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut(),
                )
            {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 0xFF;
            }
            src_off += rw * 3;
        }
    } else {
        let row_src = rw * tpx;
        let row_dst = rw * 4;
        for row in 0..rh {
            let src_start = row * row_src;
            let dst_start = (usize::from(y) + row) * fb_stride + dst_x_off;
            if src_start + row_src <= data.len() && dst_start + row_dst <= fb.bgra.len() {
                conv.convert_pixels_to_bgra(
                    &data[src_start..src_start + row_src],
                    &mut fb.bgra[dst_start..dst_start + row_dst],
                );
            }
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Tight GradientFilter reuses caller scratch row buffers for zero steady-state allocations"
)]
fn apply_tight_gradient_filter(
    data: &[u8],
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    tpx: usize,
    conv: &PixelConverter,
    prev_row: &mut Vec<u8>,
    curr_row: &mut Vec<u8>,
    fb: &mut FramebufferTarget<'_>,
) {
    let rw = usize::from(w);
    let rh = usize::from(h);
    let row_rgb_len = rw * 3;
    prev_row.clear();
    prev_row.resize(row_rgb_len, 0);
    curr_row.clear();
    curr_row.resize(row_rgb_len, 0);

    let fb_stride = fb.stride();
    let dst_x_off = usize::from(x) * 4;
    let uses_tpixel = conv.format().uses_tight_tpixel();

    let mut src_off = 0usize;
    for row in 0..rh {
        let dst_row_start = (usize::from(y) + row) * fb_stride + dst_x_off;
        for col in 0..rw {
            if src_off + tpx > data.len() {
                return;
            }
            let diffs = if uses_tpixel {
                [data[src_off], data[src_off + 1], data[src_off + 2]]
            } else {
                let bgra = conv.decode_tpixel(&data[src_off..src_off + tpx]);
                [bgra[2], bgra[1], bgra[0]]
            };
            src_off += tpx;

            let c_off = col * 3;
            let [r, g, b] = diffs.map_index(|ch, diff| {
                let top = i32::from(prev_row[c_off + ch]);
                let left = if col > 0 {
                    i32::from(curr_row[c_off - 3 + ch])
                } else {
                    0
                };
                let top_left = if col > 0 {
                    i32::from(prev_row[c_off - 3 + ch])
                } else {
                    0
                };
                let est = (left + top - top_left).clamp(0, 255);
                let val = (est + i32::from(diff)) & 0xFF;
                u8::try_from(val).unwrap_or(0)
            });

            curr_row[c_off] = r;
            curr_row[c_off + 1] = g;
            curr_row[c_off + 2] = b;

            let px_off = dst_row_start + col * 4;
            if px_off + 4 <= fb.bgra.len() {
                fb.bgra[px_off] = b;
                fb.bgra[px_off + 1] = g;
                fb.bgra[px_off + 2] = r;
                fb.bgra[px_off + 3] = 0xFF;
            }
        }
        std::mem::swap(prev_row, curr_row);
    }
}

trait ArrayMapIndex<T, const N: usize> {
    fn map_index<U>(self, f: impl FnMut(usize, T) -> U) -> [U; N];
}

impl<T: Copy> ArrayMapIndex<T, 3> for [T; 3] {
    #[inline]
    fn map_index<U>(self, mut f: impl FnMut(usize, T) -> U) -> [U; 3] {
        [f(0, self[0]), f(1, self[1]), f(2, self[2])]
    }
}

#[inline]
const fn compact_len_wire_size(len: usize) -> usize {
    if len < 0x80 {
        1
    } else if len < 0x4000 {
        2
    } else {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rfb::pixel::RfbPixelFormat;
    use flate2::{Compress, Compression, FlushCompress};

    fn write_compact_len(out: &mut Vec<u8>, len: usize) {
        if len < 0x80 {
            out.push(u8::try_from(len).unwrap());
        } else if len < 0x4000 {
            out.push(u8::try_from(len & 0x7F).unwrap() | 0x80);
            out.push(u8::try_from(len >> 7).unwrap());
        } else {
            out.push(u8::try_from(len & 0x7F).unwrap() | 0x80);
            out.push(u8::try_from((len >> 7) & 0x7F).unwrap() | 0x80);
            out.push(u8::try_from(len >> 14).unwrap());
        }
    }

    #[tokio::test]
    async fn decodes_tight_fill_palette_copy_and_gradient() {
        let conv = PixelConverter::new(RfbPixelFormat::bgra32_le());
        let mut bufs = DecoderBuffers::new();
        let mut fb_bytes = vec![0u8; 32 * 32 * 4];
        let mut fb = FramebufferTarget::new(32, 32, &mut fb_bytes);

        // 1. Tight Fill (0x80) at (0,0, 8x8) with RGB(0x11, 0x22, 0x33) -> BGRA(0x33, 0x22, 0x11, 0xFF)
        let fill_wire = [0x80u8, 0x11, 0x22, 0x33];
        let mut c = fill_wire.as_slice();
        let (_, kind) = decode_tight(&mut c, 0, 0, 8, 8, &conv, &mut bufs, &mut fb)
            .await
            .unwrap();
        assert_eq!(kind, TightSubkind::Fill);
        assert_eq!(&fb.bgra[0..4], &[0x33, 0x22, 0x11, 0xFF]);

        // 2. Tight Basic 2-color Palette (<12 bytes uncompressed, raw inline!) at (8, 0, 4x2)
        // mode = 0x40 (stream 0 + explicit filter), filter_id = 1 (Palette), num_colors - 1 = 1
        let pal_wire = [
            0x40u8,
            1, // PaletteFilter
            1, // 2 colors
            255,
            0,
            0, // idx 0: RGB red
            0,
            0,
            255,         // idx 1: RGB blue
            0b1010_0000, // row 0: blue, red, blue, red
            0b0101_0000, // row 1: red, blue, red, blue
        ];
        let mut c = pal_wire.as_slice();
        let (_, kind) = decode_tight(&mut c, 8, 0, 4, 2, &conv, &mut bufs, &mut fb)
            .await
            .unwrap();
        assert_eq!(kind, TightSubkind::Basic);
        assert_eq!(&fb.bgra[8 * 4..8 * 4 + 4], &[255, 0, 0, 0xFF]); // blue
        assert_eq!(&fb.bgra[9 * 4..9 * 4 + 4], &[0, 0, 255, 0xFF]); // red

        // 3. Tight Basic CopyFilter zlib-compressed (>=12 bytes) on stream 1 at (0, 8, 4x4)
        let mut comp = Compress::new(Compression::fast(), true);
        let raw_rgb = [10u8, 20, 30].repeat(16); // 48 bytes
        let mut zout = vec![0u8; 128];
        comp.compress(&raw_rgb, &mut zout, FlushCompress::Sync)
            .unwrap();
        let zlen = usize::try_from(comp.total_out()).unwrap();
        let mut copy_wire = vec![0x10u8]; // stream_id = 1, default CopyFilter
        write_compact_len(&mut copy_wire, zlen);
        copy_wire.extend_from_slice(&zout[..zlen]);
        let mut c = copy_wire.as_slice();
        decode_tight(&mut c, 0, 8, 4, 4, &conv, &mut bufs, &mut fb)
            .await
            .unwrap();
        assert_eq!(
            &fb.bgra[(8 * 32) * 4..(8 * 32) * 4 + 4],
            &[30, 20, 10, 0xFF]
        );

        // 4. Tight GradientFilter (<12 bytes raw) on 2x1 rect at (16, 0)
        // Pixel 0 diff = (100, 50, 20), Pixel 1 diff = (10, 10, 10) -> (110, 60, 30)
        let grad_wire = [0x40u8, 2, 100, 50, 20, 10, 10, 10];
        let mut c = grad_wire.as_slice();
        decode_tight(&mut c, 16, 0, 2, 1, &conv, &mut bufs, &mut fb)
            .await
            .unwrap();
        assert_eq!(&fb.bgra[16 * 4..16 * 4 + 4], &[20, 50, 100, 0xFF]);
        assert_eq!(&fb.bgra[17 * 4..17 * 4 + 4], &[30, 60, 110, 0xFF]);
    }

    #[tokio::test]
    async fn decodes_tight_jpeg_both_luma_and_ycbcr_directly_into_bgra8_framebuffer() {
        // 1. Minimal canonical 1x1 1-component Luma baseline JPEG (DC=0, AC=EOB => neutral gray 128).
        let mut luma_jpeg = Vec::with_capacity(140);
        luma_jpeg.extend_from_slice(&[0xFF, 0xD8]); // SOI
        luma_jpeg.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x43, 0x00]);
        luma_jpeg.extend(std::iter::repeat_n(1u8, 64));
        luma_jpeg.extend_from_slice(&[
            0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x11, 0x00,
        ]);
        luma_jpeg.extend_from_slice(&[
            0xFF, 0xC4, 0x00, 0x14, 0x00, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        luma_jpeg.extend_from_slice(&[
            0xFF, 0xC4, 0x00, 0x14, 0x10, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        luma_jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
        luma_jpeg.extend_from_slice(&[0x00, 0xFF, 0xD9]);

        let mut wire = vec![0x90u8];
        write_compact_len(&mut wire, luma_jpeg.len());
        wire.extend_from_slice(&luma_jpeg);

        let conv = PixelConverter::new(RfbPixelFormat::bgra32_le());
        let mut bufs = DecoderBuffers::new();
        let mut fb_bytes = vec![0u8; 4 * 4 * 4];
        let mut fb = FramebufferTarget::new(4, 4, &mut fb_bytes);
        let mut c = wire.as_slice();
        let (_, kind) = decode_tight(&mut c, 2, 1, 1, 1, &conv, &mut bufs, &mut fb)
            .await
            .unwrap();
        assert_eq!(kind, TightSubkind::Jpeg);
        let off = (4 + 2) * 4;
        assert_eq!(&fb.bgra[off..off + 4], &[128, 128, 128, 0xFF]);

        // 2. Minimal canonical 1x1 3-component YCbCr 4:4:4 baseline JPEG (direct SIMD ColorSpace::BGRA path).
        let mut ycbcr_jpeg = Vec::with_capacity(160);
        ycbcr_jpeg.extend_from_slice(&[0xFF, 0xD8]); // SOI
        ycbcr_jpeg.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x43, 0x00]);
        ycbcr_jpeg.extend(std::iter::repeat_n(1u8, 64));
        // SOF0: 3 components (Y=1, Cb=2, Cr=3), 1x1 sampling, qt=0
        ycbcr_jpeg.extend_from_slice(&[
            0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x01, 0x00, 0x01, 0x03, 0x01, 0x11, 0x00, 0x02,
            0x11, 0x00, 0x03, 0x11, 0x00,
        ]);
        // DHT DC table 0 & AC table 0 (both 1-bit code 0 -> symbol 0)
        ycbcr_jpeg.extend_from_slice(&[
            0xFF, 0xC4, 0x00, 0x14, 0x00, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        ycbcr_jpeg.extend_from_slice(&[
            0xFF, 0xC4, 0x00, 0x14, 0x10, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        // SOS: 3 components all using DC=0, AC=0
        ycbcr_jpeg.extend_from_slice(&[
            0xFF, 0xDA, 0x00, 0x0C, 0x03, 0x01, 0x00, 0x02, 0x00, 0x03, 0x00, 0x00, 0x3F, 0x00,
        ]);
        // 6 zero bits (Y DC=0 AC=EOB, Cb DC=0 AC=EOB, Cr DC=0 AC=EOB) -> 0x00 byte + EOI
        ycbcr_jpeg.extend_from_slice(&[0x00, 0xFF, 0xD9]);

        let mut wire2 = vec![0x90u8];
        write_compact_len(&mut wire2, ycbcr_jpeg.len());
        wire2.extend_from_slice(&ycbcr_jpeg);
        let mut c2 = wire2.as_slice();
        let (_, kind2) = decode_tight(&mut c2, 0, 0, 1, 1, &conv, &mut bufs, &mut fb)
            .await
            .unwrap();
        assert_eq!(kind2, TightSubkind::Jpeg);
        // Y=128, Cb=128, Cr=128 -> B=128, G=128, R=128, A=255
        assert_eq!(&fb.bgra[0..4], &[128, 128, 128, 0xFF]);
    }
}
