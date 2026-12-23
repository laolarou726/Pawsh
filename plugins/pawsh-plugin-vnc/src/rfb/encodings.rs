//! Core RFB 3.8 framebuffer rectangle decoders (`Raw`, `CopyRect`, `RRE`, `Hextile`, `Zlib`),
//! persistent zlib stream state, and reusable zero-allocation steady-state decode scratch buffers.

use crate::rfb::pixel::PixelConverter;
use crate::rfb::wire::{read_exact_reusable, read_u8, read_u16_be, read_u32_be};
use crate::rfb::{
    MAX_RECT_DECOMPRESSED_BYTES, MAX_WIRE_PAYLOAD_BYTES, RfbError, validate_rect_bounds,
};
use flate2::{Decompress, FlushDecompress, Status};
use tokio::io::AsyncRead;

/// Reusable steady-state buffers and persistent zlib decompressors owned by a single VNC session.
///
/// Pre-allocated and cleared (never deallocated) across rectangles so steady-state frame decoding
/// performs zero heap allocations.
pub struct DecoderBuffers {
    /// Persistent RFC 1950 zlib stream for `Zlib` (`6`) encoding.
    pub zlib_stream: Decompress,
    /// Persistent RFC 1950 zlib stream for `ZRLE` (`16`) encoding.
    pub zrle_stream: Decompress,
    /// 4 persistent individually-resettable zlib streams for `Tight` (`7`) encoding.
    pub tight_streams: [Decompress; 4],
    /// Reusable wire-read scratch buffer (raw pixels, compressed payloads, JPEG bytes).
    pub wire_scratch: Vec<u8>,
    /// Reusable zlib decompression scratch buffer.
    pub inflate_scratch: Vec<u8>,
    /// Reusable Tight JPEG BGRA8 decode output buffer.
    pub jpeg_scratch: Vec<u8>,
    /// Reusable Tight gradient previous-row RGB scratch buffer.
    pub gradient_prev_row: Vec<u8>,
    /// Reusable Tight gradient current-row RGB scratch buffer.
    pub gradient_curr_row: Vec<u8>,
}

impl Default for DecoderBuffers {
    fn default() -> Self {
        Self::new()
    }
}

impl DecoderBuffers {
    pub fn new() -> Self {
        Self {
            zlib_stream: Decompress::new(true),
            zrle_stream: Decompress::new(true),
            tight_streams: [
                Decompress::new(true),
                Decompress::new(true),
                Decompress::new(true),
                Decompress::new(true),
            ],
            wire_scratch: Vec::with_capacity(64 * 1024),
            inflate_scratch: Vec::with_capacity(64 * 1024),
            jpeg_scratch: Vec::with_capacity(64 * 1024),
            gradient_prev_row: Vec::with_capacity(4096 * 3),
            gradient_curr_row: Vec::with_capacity(4096 * 3),
        }
    }

    /// Resets all persistent zlib streams (called on reconnect).
    pub fn reset_streams(&mut self) {
        self.zlib_stream.reset(true);
        self.zrle_stream.reset(true);
        for s in &mut self.tight_streams {
            s.reset(true);
        }
    }
}

/// Target BGRA8 framebuffer view passed to all rectangle decoders.
pub struct FramebufferTarget<'a> {
    pub width: u16,
    pub height: u16,
    pub bgra: &'a mut [u8],
}

impl<'a> FramebufferTarget<'a> {
    pub fn new(width: u16, height: u16, bgra: &'a mut [u8]) -> Self {
        Self {
            width,
            height,
            bgra,
        }
    }

    #[inline]
    pub fn stride(&self) -> usize {
        usize::from(self.width) * 4
    }

    /// Fills a validated rectangle `(x, y, w, h)` with solid BGRA8 pixel `color` (0 allocs).
    pub fn fill_rect(&mut self, x: u16, y: u16, w: u16, h: u16, color: [u8; 4]) {
        let rw = usize::from(w);
        let rh = usize::from(h);
        if rw == 0 || rh == 0 {
            return;
        }
        let fb_w = usize::from(self.width);
        let fb_h = usize::from(self.height);
        let x0 = usize::from(x).min(fb_w);
        let y0 = usize::from(y).min(fb_h);
        let x1 = x0.saturating_add(rw).min(fb_w);
        let y1 = y0.saturating_add(rh).min(fb_h);
        let clamped_w = x1.saturating_sub(x0);
        if clamped_w == 0 || y0 >= y1 {
            return;
        }

        let stride = fb_w * 4;
        let row_bytes = clamped_w * 4;
        let first_start = y0 * stride + x0 * 4;
        let first_end = first_start + row_bytes;
        if first_end > self.bgra.len() {
            return;
        }
        // Fill first scanline, then memcpy that scanline down subsequent rows.
        for px in self.bgra[first_start..first_end].as_chunks_mut::<4>().0 {
            px.copy_from_slice(&color);
        }
        for row in (y0 + 1)..y1 {
            let dst_start = row * stride + x0 * 4;
            if dst_start + row_bytes > self.bgra.len() {
                break;
            }
            self.bgra.copy_within(first_start..first_end, dst_start);
        }
    }

    /// Overlap-safe, zero-allocation in-place `CopyRect` from `(src_x, src_y)` to `(dst_x, dst_y)`.
    pub fn copy_rect(&mut self, src_x: u16, src_y: u16, dst_x: u16, dst_y: u16, w: u16, h: u16) {
        let rw = usize::from(w);
        let rh = usize::from(h);
        if rw == 0 || rh == 0 || (src_x == dst_x && src_y == dst_y) {
            return;
        }
        let stride = self.stride();
        let row_bytes = rw * 4;
        let sy = usize::from(src_y);
        let dy = usize::from(dst_y);
        let sx_off = usize::from(src_x) * 4;
        let dx_off = usize::from(dst_x) * 4;

        if dy < sy {
            for row in 0..rh {
                let s = (sy + row) * stride + sx_off;
                let d = (dy + row) * stride + dx_off;
                if s + row_bytes <= self.bgra.len() && d + row_bytes <= self.bgra.len() {
                    self.bgra.copy_within(s..s + row_bytes, d);
                }
            }
        } else {
            for row in (0..rh).rev() {
                let s = (sy + row) * stride + sx_off;
                let d = (dy + row) * stride + dx_off;
                if s + row_bytes <= self.bgra.len() && d + row_bytes <= self.bgra.len() {
                    self.bgra.copy_within(s..s + row_bytes, d);
                }
            }
        }
    }

    /// Writes a single BGRA8 pixel at `(px_x, px_y)` if in bounds.
    #[inline]
    pub fn put_pixel(&mut self, px_x: usize, px_y: usize, color: [u8; 4]) {
        let off = (px_y * usize::from(self.width) + px_x) * 4;
        if off + 4 <= self.bgra.len() {
            self.bgra[off..off + 4].copy_from_slice(&color);
        }
    }
}

/// Decompresses `compressed` through a persistent RFB `flate2::Decompress` stream into reusable
/// `out` with a strict `max_out_bytes` zip-bomb cap and zero steady-state allocations.
pub fn inflate_persistent_bounded(
    decompressor: &mut Decompress,
    compressed: &[u8],
    out: &mut Vec<u8>,
    expected_hint: Option<usize>,
    max_out_bytes: usize,
) -> Result<(), RfbError> {
    let cap_limit = max_out_bytes.min(MAX_RECT_DECOMPRESSED_BYTES);
    out.clear();
    if compressed.is_empty() || cap_limit == 0 {
        return Ok(());
    }

    // Reserve 1 extra sentinel byte beyond `cap_limit` so exact-fit payloads terminate cleanly
    // while any genuine overflow (> cap_limit) is caught immediately as PayloadLimitExceeded.
    let sentinel_cap = cap_limit.saturating_add(1);
    let initial_len = expected_hint.map_or_else(
        || compressed.len().saturating_mul(4).clamp(1, sentinel_cap),
        |h| h.saturating_add(1).clamp(1, sentinel_cap),
    );
    out.resize(initial_len, 0);

    let in_base = decompressor.total_in();
    let out_base = decompressor.total_out();
    let mut consumed: usize = 0;
    let mut produced: usize = 0;

    loop {
        if produced > cap_limit {
            return Err(RfbError::PayloadLimitExceeded {
                size: produced,
                limit: cap_limit,
            });
        }
        if produced == out.len() {
            let next_len = out.len().saturating_mul(2).min(sentinel_cap);
            out.resize(next_len, 0);
        }

        let status = decompressor
            .decompress(
                &compressed[consumed..],
                &mut out[produced..],
                FlushDecompress::Sync,
            )
            .map_err(|err| RfbError::Zlib(err.to_string()))?;

        let new_consumed = usize::try_from(decompressor.total_in().saturating_sub(in_base))
            .unwrap_or(compressed.len());
        let new_produced =
            usize::try_from(decompressor.total_out().saturating_sub(out_base)).unwrap_or(out.len());
        let progressed = new_consumed > consumed || new_produced > produced;
        consumed = new_consumed;
        produced = new_produced;

        if produced > cap_limit {
            return Err(RfbError::PayloadLimitExceeded {
                size: produced,
                limit: cap_limit,
            });
        }

        match status {
            Status::StreamEnd => break,
            Status::Ok => {
                if produced == out.len() {
                    continue;
                }
                if consumed >= compressed.len() || !progressed {
                    break;
                }
            }
            Status::BufError => {
                if produced == out.len() {
                    continue;
                }
                if consumed >= compressed.len() {
                    break;
                }
                return Err(RfbError::Zlib(
                    "zlib stream stalled before consuming full payload".to_string(),
                ));
            }
        }
    }

    out.truncate(produced);
    Ok(())
}

/// Decodes an RFB `Raw` (`0`) rectangle directly into `fb`.
#[allow(
    clippy::too_many_arguments,
    reason = "RFB rectangle decoder requires reader, geometry, pixel converter, reusable scratch buffers, and framebuffer target"
)]
pub async fn decode_raw<R: AsyncRead + Unpin>(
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
    let byte_len = usize::from(w)
        .checked_mul(usize::from(h))
        .and_then(|px| px.checked_mul(conv.format().bytes_per_pixel()))
        .ok_or(RfbError::PayloadLimitExceeded {
            size: usize::MAX,
            limit: MAX_RECT_DECOMPRESSED_BYTES,
        })?;
    read_exact_reusable(
        reader,
        &mut bufs.wire_scratch,
        byte_len,
        MAX_RECT_DECOMPRESSED_BYTES,
    )
    .await?;
    conv.blit_raw_rect_to_fb(
        &bufs.wire_scratch,
        x,
        y,
        w,
        h,
        usize::from(fb.width),
        fb.bgra,
    );
    Ok(byte_len)
}

/// Decodes an RFB `CopyRect` (`1`) rectangle in-place with zero allocations.
pub async fn decode_copy_rect<R: AsyncRead + Unpin>(
    reader: &mut R,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    fb: &mut FramebufferTarget<'_>,
) -> Result<usize, RfbError> {
    validate_rect_bounds(x, y, w, h, fb.width, fb.height)?;
    let src_x = read_u16_be(reader).await?;
    let src_y = read_u16_be(reader).await?;
    validate_rect_bounds(src_x, src_y, w, h, fb.width, fb.height)?;
    fb.copy_rect(src_x, src_y, x, y, w, h);
    Ok(4)
}

/// Decodes an RFB `RRE` (`2`) rectangle directly into `fb` with zero allocations.
#[allow(
    clippy::too_many_arguments,
    reason = "RFB rectangle decoder requires reader, geometry, pixel converter, reusable scratch buffers, and framebuffer target"
)]
pub async fn decode_rre<R: AsyncRead + Unpin>(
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
    let bpp = conv.format().bytes_per_pixel();
    let n_subrects = read_u32_be(reader).await? as usize;
    let entry_size = bpp + 8;
    let payload_bytes = n_subrects
        .checked_mul(entry_size)
        .and_then(|n| n.checked_add(bpp))
        .ok_or(RfbError::PayloadLimitExceeded {
            size: usize::MAX,
            limit: MAX_WIRE_PAYLOAD_BYTES,
        })?;
    read_exact_reusable(
        reader,
        &mut bufs.wire_scratch,
        payload_bytes,
        MAX_WIRE_PAYLOAD_BYTES,
    )
    .await?;

    let bg = conv.decode_pixel(&bufs.wire_scratch[..bpp]);
    fb.fill_rect(x, y, w, h, bg);

    let mut off = bpp;
    for _ in 0..n_subrects {
        let color = conv.decode_pixel(&bufs.wire_scratch[off..off + bpp]);
        off += bpp;
        let sx = u16::from_be_bytes([bufs.wire_scratch[off], bufs.wire_scratch[off + 1]]);
        let sy = u16::from_be_bytes([bufs.wire_scratch[off + 2], bufs.wire_scratch[off + 3]]);
        let sw = u16::from_be_bytes([bufs.wire_scratch[off + 4], bufs.wire_scratch[off + 5]]);
        let sh = u16::from_be_bytes([bufs.wire_scratch[off + 6], bufs.wire_scratch[off + 7]]);
        off += 8;
        let dst_x = x.saturating_add(sx);
        let dst_y = y.saturating_add(sy);
        if u32::from(dst_x) < u32::from(fb.width) && u32::from(dst_y) < u32::from(fb.height) {
            fb.fill_rect(dst_x, dst_y, sw, sh, color);
        }
    }
    Ok(4 + payload_bytes)
}

/// Decodes an RFB `Hextile` (`5`) rectangle (16×16 tiles) directly into `fb` with zero allocs.
#[allow(
    clippy::too_many_arguments,
    reason = "RFB rectangle decoder requires reader, geometry, pixel converter, reusable scratch buffers, and framebuffer target"
)]
pub async fn decode_hextile<R: AsyncRead + Unpin>(
    reader: &mut R,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    conv: &PixelConverter,
    bufs: &mut DecoderBuffers,
    fb: &mut FramebufferTarget<'_>,
) -> Result<usize, RfbError> {
    const SUB_RAW: u8 = 1 << 0;
    const SUB_BG_SPECIFIED: u8 = 1 << 1;
    const SUB_FG_SPECIFIED: u8 = 1 << 2;
    const SUB_ANY_SUBRECTS: u8 = 1 << 3;
    const SUB_SUBRECTS_COLOURED: u8 = 1 << 4;

    validate_rect_bounds(x, y, w, h, fb.width, fb.height)?;
    let bpp = conv.format().bytes_per_pixel();
    let mut bg = [0u8, 0, 0, 0xFF];
    let mut fg = [0xFFu8, 0xFF, 0xFF, 0xFF];
    let mut bytes_read: usize = 0;

    let mut ty = 0u16;
    while ty < h {
        let th = (h - ty).min(16);
        let mut tx = 0u16;
        while tx < w {
            let tw = (w - tx).min(16);
            let subencoding = read_u8(reader).await?;
            bytes_read += 1;

            let tile_x = x + tx;
            let tile_y = y + ty;

            if (subencoding & SUB_RAW) != 0 {
                let raw_len = usize::from(tw) * usize::from(th) * bpp;
                read_exact_reusable(reader, &mut bufs.wire_scratch, raw_len, 16 * 16 * 4).await?;
                bytes_read += raw_len;
                conv.blit_raw_rect_to_fb(
                    &bufs.wire_scratch,
                    tile_x,
                    tile_y,
                    tw,
                    th,
                    usize::from(fb.width),
                    fb.bgra,
                );
            } else {
                if (subencoding & SUB_BG_SPECIFIED) != 0 {
                    read_exact_reusable(reader, &mut bufs.wire_scratch, bpp, 4).await?;
                    bytes_read += bpp;
                    bg = conv.decode_pixel(&bufs.wire_scratch);
                }
                fb.fill_rect(tile_x, tile_y, tw, th, bg);

                if (subencoding & SUB_FG_SPECIFIED) != 0 {
                    read_exact_reusable(reader, &mut bufs.wire_scratch, bpp, 4).await?;
                    bytes_read += bpp;
                    fg = conv.decode_pixel(&bufs.wire_scratch);
                }

                if (subencoding & SUB_ANY_SUBRECTS) != 0 {
                    let count = usize::from(read_u8(reader).await?);
                    bytes_read += 1;
                    let coloured = (subencoding & SUB_SUBRECTS_COLOURED) != 0;
                    let entry_len = if coloured { bpp + 2 } else { 2 };
                    let sub_len = count * entry_len;
                    read_exact_reusable(reader, &mut bufs.wire_scratch, sub_len, 256 * 6).await?;
                    bytes_read += sub_len;

                    let mut off = 0;
                    for _ in 0..count {
                        let color = if coloured {
                            let c = conv.decode_pixel(&bufs.wire_scratch[off..off + bpp]);
                            off += bpp;
                            c
                        } else {
                            fg
                        };
                        let xy = bufs.wire_scratch[off];
                        let wh = bufs.wire_scratch[off + 1];
                        off += 2;
                        let sx = u16::from(xy >> 4);
                        let sy = u16::from(xy & 0x0F);
                        let sw = u16::from((wh >> 4) + 1);
                        let sh = u16::from((wh & 0x0F) + 1);
                        fb.fill_rect(
                            tile_x + sx,
                            tile_y + sy,
                            sw.min(tw.saturating_sub(sx)),
                            sh.min(th.saturating_sub(sy)),
                            color,
                        );
                    }
                }
            }
            tx += 16;
        }
        ty += 16;
    }

    Ok(bytes_read)
}

/// Decodes an RFB `Zlib` (`6`) rectangle through the persistent session zlib stream.
#[allow(
    clippy::too_many_arguments,
    reason = "RFB rectangle decoder requires reader, geometry, pixel converter, reusable scratch buffers, and framebuffer target"
)]
pub async fn decode_zlib<R: AsyncRead + Unpin>(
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

    let expected = usize::from(w)
        .checked_mul(usize::from(h))
        .and_then(|px| px.checked_mul(conv.format().bytes_per_pixel()))
        .ok_or(RfbError::PayloadLimitExceeded {
            size: usize::MAX,
            limit: MAX_RECT_DECOMPRESSED_BYTES,
        })?;
    if expected > MAX_RECT_DECOMPRESSED_BYTES {
        return Err(RfbError::PayloadLimitExceeded {
            size: expected,
            limit: MAX_RECT_DECOMPRESSED_BYTES,
        });
    }

    inflate_persistent_bounded(
        &mut bufs.zlib_stream,
        &bufs.wire_scratch,
        &mut bufs.inflate_scratch,
        Some(expected),
        expected,
    )?;
    if bufs.inflate_scratch.len() < expected {
        return Err(RfbError::Zlib(format!(
            "zlib rect underflow: got {} bytes, expected {expected}",
            bufs.inflate_scratch.len()
        )));
    }
    conv.blit_raw_rect_to_fb(
        &bufs.inflate_scratch[..expected],
        x,
        y,
        w,
        h,
        usize::from(fb.width),
        fb.bgra,
    );
    Ok(4 + comp_len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rfb::pixel::RfbPixelFormat;
    use flate2::{Compress, Compression, FlushCompress};

    #[tokio::test]
    async fn decodes_raw_copyrect_rre_hextile_and_persistent_zlib_accurately() {
        let conv = PixelConverter::new(RfbPixelFormat::bgra32_le());
        let mut bufs = DecoderBuffers::new();
        let mut fb_bytes = vec![0u8; 32 * 32 * 4];
        let mut fb = FramebufferTarget::new(32, 32, &mut fb_bytes);

        // 1. Raw 2x2 rect at (1, 1)
        let raw_pixels: Vec<u8> = vec![
            10, 20, 30, 0, 40, 50, 60, 0, // row 0
            70, 80, 90, 0, 100, 110, 120, 0, // row 1
        ];
        let mut cursor = raw_pixels.as_slice();
        decode_raw(&mut cursor, 1, 1, 2, 2, &conv, &mut bufs, &mut fb)
            .await
            .unwrap();
        assert_eq!(
            &fb.bgra[(32 + 1) * 4..(32 + 1) * 4 + 4],
            &[10, 20, 30, 0xFF]
        );

        // 2. CopyRect overlapping (+1, +1) -> (2, 2)
        let copy_wire = [0u8, 1, 0, 1];
        let mut cursor = copy_wire.as_slice();
        decode_copy_rect(&mut cursor, 2, 2, 2, 2, &mut fb)
            .await
            .unwrap();
        assert_eq!(
            &fb.bgra[(2 * 32 + 2) * 4..(2 * 32 + 2) * 4 + 4],
            &[10, 20, 30, 0xFF]
        );
        assert_eq!(
            &fb.bgra[(3 * 32 + 3) * 4..(3 * 32 + 3) * 4 + 4],
            &[100, 110, 120, 0xFF]
        );

        // 3. RRE at (10, 10, 4x4) with bg red + 1 blue subrect (1,1,2x2)
        let mut rre_wire = Vec::new();
        rre_wire.extend_from_slice(&1u32.to_be_bytes());
        rre_wire.extend_from_slice(&[0, 0, 255, 0]); // bg: red in BGRA
        rre_wire.extend_from_slice(&[255, 0, 0, 0]); // subrect: blue
        rre_wire.extend_from_slice(&1u16.to_be_bytes());
        rre_wire.extend_from_slice(&1u16.to_be_bytes());
        rre_wire.extend_from_slice(&2u16.to_be_bytes());
        rre_wire.extend_from_slice(&2u16.to_be_bytes());
        let mut cursor = rre_wire.as_slice();
        decode_rre(&mut cursor, 10, 10, 4, 4, &conv, &mut bufs, &mut fb)
            .await
            .unwrap();
        assert_eq!(
            &fb.bgra[(10 * 32 + 10) * 4..(10 * 32 + 10) * 4 + 4],
            &[0, 0, 255, 0xFF]
        );
        assert_eq!(
            &fb.bgra[(11 * 32 + 11) * 4..(11 * 32 + 11) * 4 + 4],
            &[255, 0, 0, 0xFF]
        );

        // 4. Hextile 16x16 at (16, 0) with bg green + fg white + 1 subrect at (2, 3) size (4, 5)
        let mut hex_wire = Vec::new();
        hex_wire.push(2 | 4 | 8); // BG + FG + AnySubrects
        hex_wire.extend_from_slice(&[0, 200, 0, 0]); // bg green
        hex_wire.extend_from_slice(&[250, 250, 250, 0]); // fg white
        hex_wire.push(1); // 1 subrect
        hex_wire.push((2 << 4) | 3); // x=2, y=3
        hex_wire.push((3 << 4) | 4); // w=4, h=5
        let mut cursor = hex_wire.as_slice();
        decode_hextile(&mut cursor, 16, 0, 16, 16, &conv, &mut bufs, &mut fb)
            .await
            .unwrap();
        assert_eq!(&fb.bgra[16 * 4..16 * 4 + 4], &[0, 200, 0, 0xFF]);
        assert_eq!(
            &fb.bgra[(3 * 32 + 18) * 4..(3 * 32 + 18) * 4 + 4],
            &[250, 250, 250, 0xFF]
        );

        // 5. Persistent Zlib across TWO consecutive sync-flushed rectangles
        let mut comp = Compress::new(Compression::fast(), true);
        let rect1: Vec<u8> = [11u8, 22, 33, 0].repeat(16);
        let rect2: Vec<u8> = [44u8, 55, 66, 0].repeat(16);
        for (idx, src) in [rect1, rect2].into_iter().enumerate() {
            let mut zout = vec![0u8; 256];
            let before = comp.total_out();
            comp.compress(&src, &mut zout, FlushCompress::Sync).unwrap();
            let written = usize::try_from(comp.total_out() - before).unwrap();
            let mut wire = Vec::with_capacity(4 + written);
            wire.extend_from_slice(&u32::try_from(written).unwrap().to_be_bytes());
            wire.extend_from_slice(&zout[..written]);
            let mut c = wire.as_slice();
            let rx = u16::try_from(idx).unwrap() * 4;
            decode_zlib(&mut c, rx, 20, 4, 4, &conv, &mut bufs, &mut fb)
                .await
                .unwrap();
        }
        assert_eq!(
            &fb.bgra[(20 * 32) * 4..(20 * 32) * 4 + 4],
            &[11, 22, 33, 0xFF]
        );
        assert_eq!(
            &fb.bgra[(20 * 32 + 4) * 4..(20 * 32 + 4) * 4 + 4],
            &[44, 55, 66, 0xFF]
        );
    }

    #[tokio::test]
    async fn rejects_zlib_zip_bomb_and_out_of_bounds_rectangles() {
        // Compress 8 KiB of zeroes, then cap decompression to 64 bytes -> PayloadLimitExceeded!
        let mut comp = Compress::new(Compression::best(), true);
        let bomb_plain = vec![0u8; 8192];
        let mut bomb_comp = vec![0u8; 256];
        comp.compress(&bomb_plain, &mut bomb_comp, FlushCompress::Sync)
            .unwrap();
        let comp_len = usize::try_from(comp.total_out()).unwrap();

        let mut decomp = Decompress::new(true);
        let mut out = Vec::new();
        let err =
            inflate_persistent_bounded(&mut decomp, &bomb_comp[..comp_len], &mut out, Some(64), 64)
                .unwrap_err();
        assert!(matches!(err, RfbError::PayloadLimitExceeded { .. }));

        // Out-of-bounds rectangle rejected before reading wire payload.
        let conv = PixelConverter::new(RfbPixelFormat::bgra32_le());
        let mut bufs = DecoderBuffers::new();
        let mut fb_bytes = vec![0u8; 16 * 16 * 4];
        let mut fb = FramebufferTarget::new(16, 16, &mut fb_bytes);
        let empty: &[u8] = &[];
        let mut cursor = empty;
        let rect_err = decode_raw(&mut cursor, 10, 10, 8, 8, &conv, &mut bufs, &mut fb)
            .await
            .unwrap_err();
        assert!(matches!(rect_err, RfbError::RectOutOfBounds { .. }));
    }
}
