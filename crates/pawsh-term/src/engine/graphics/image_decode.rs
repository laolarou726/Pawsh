//! Pure-Rust PNG, BMP, and raw RGB/RGBA decoders with strict dimension and byte caps.

use pawsh_core::{MAX_GRAPHICS_PAYLOAD_BYTES, MAX_INLINE_IMAGE_BYTES, validate_image_dimensions};

use super::codec::decompress_zlib_bounded;
use super::{GraphicsError, MAX_PNG_CHUNKS};

pub(crate) const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

const ADAM7_PASSES: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

/// IEEE 802.3 CRC-32 used for PNG chunk integrity validation.
pub(crate) fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

#[inline]
pub(crate) const fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let a_i = a as i32;
    let b_i = b as i32;
    let c_i = c as i32;
    let p = a_i + b_i - c_i;
    let pa = (p - a_i).abs();
    let pb = (p - b_i).abs();
    let pc = (p - c_i).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

#[inline]
const fn png_channels(color_type: u8) -> Option<usize> {
    match color_type {
        0 | 3 => Some(1),
        2 => Some(3),
        4 => Some(2),
        6 => Some(4),
        _ => None,
    }
}

#[inline]
const fn png_valid_bit_depth(color_type: u8, bit_depth: u8) -> bool {
    match color_type {
        0 => matches!(bit_depth, 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(bit_depth, 8 | 16),
        3 => matches!(bit_depth, 1 | 2 | 4 | 8),
        _ => false,
    }
}

#[inline]
fn png_row_bytes(width: usize, channels: usize, bit_depth: u8) -> Option<usize> {
    let bits = width
        .checked_mul(channels)?
        .checked_mul(usize::from(bit_depth))?;
    Some(bits.div_ceil(8))
}

#[inline]
const fn scale_subbyte_sample(sample: u8, bit_depth: u8) -> u8 {
    match bit_depth {
        1 => {
            if sample != 0 {
                255
            } else {
                0
            }
        }
        2 => sample * 85,
        4 => sample * 17,
        _ => sample,
    }
}

fn unfilter_scanline(
    filter: u8,
    raw: &[u8],
    prev: &[u8],
    out: &mut [u8],
    bpp: usize,
) -> Result<(), GraphicsError> {
    match filter {
        0 => out.copy_from_slice(raw),
        1 => {
            for i in 0..raw.len() {
                let a = if i >= bpp { out[i - bpp] } else { 0 };
                out[i] = raw[i].wrapping_add(a);
            }
        }
        2 => {
            for i in 0..raw.len() {
                out[i] = raw[i].wrapping_add(prev[i]);
            }
        }
        3 => {
            for i in 0..raw.len() {
                let a = if i >= bpp { out[i - bpp] } else { 0 };
                let b = prev[i];
                out[i] = raw[i].wrapping_add(u8::midpoint(a, b));
            }
        }
        4 => {
            for i in 0..raw.len() {
                let a = if i >= bpp { out[i - bpp] } else { 0 };
                let b = prev[i];
                let c = if i >= bpp { prev[i - bpp] } else { 0 };
                out[i] = raw[i].wrapping_add(paeth_predictor(a, b, c));
            }
        }
        _ => {
            return Err(GraphicsError::InvalidPng(
                "unknown PNG scanline filter type",
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct PngDecodeMeta<'a> {
    color_type: u8,
    bit_depth: u8,
    palette: &'a [[u8; 3]],
    trns_indexed: &'a [u8],
    trns_gray: Option<u16>,
    trns_rgb: Option<[u16; 3]>,
}

fn unpack_png_row_to_rgba(
    recon: &[u8],
    pass_width: usize,
    meta: PngDecodeMeta<'_>,
    mut write_pixel: impl FnMut(usize, [u8; 4]),
) -> Result<(), GraphicsError> {
    match (meta.color_type, meta.bit_depth) {
        // Grayscale 1/2/4-bit
        (0, 1 | 2 | 4) => {
            let bd = usize::from(meta.bit_depth);
            let mask = (1u8 << bd) - 1;
            let per_byte = 8 / bd;
            for x in 0..pass_width {
                let byte = recon[x / per_byte];
                let shift = 8 - bd - (x % per_byte) * bd;
                let sample = (byte >> shift) & mask;
                let g = scale_subbyte_sample(sample, meta.bit_depth);
                let a = if meta.trns_gray == Some(u16::from(sample)) {
                    0
                } else {
                    255
                };
                write_pixel(x, [g, g, g, a]);
            }
        }
        // Grayscale 8-bit
        (0, 8) => {
            for (x, &g) in recon.iter().take(pass_width).enumerate() {
                let a = if meta.trns_gray == Some(u16::from(g)) {
                    0
                } else {
                    255
                };
                write_pixel(x, [g, g, g, a]);
            }
        }
        // Grayscale 16-bit
        (0, 16) => {
            for x in 0..pass_width {
                let sample = u16::from_be_bytes([recon[x * 2], recon[x * 2 + 1]]);
                let g = recon[x * 2];
                let a = if meta.trns_gray == Some(sample) {
                    0
                } else {
                    255
                };
                write_pixel(x, [g, g, g, a]);
            }
        }
        // Truecolor RGB 8-bit
        (2, 8) => {
            for x in 0..pass_width {
                let r = recon[x * 3];
                let g = recon[x * 3 + 1];
                let b = recon[x * 3 + 2];
                let a = if meta.trns_rgb == Some([u16::from(r), u16::from(g), u16::from(b)]) {
                    0
                } else {
                    255
                };
                write_pixel(x, [r, g, b, a]);
            }
        }
        // Truecolor RGB 16-bit
        (2, 16) => {
            for x in 0..pass_width {
                let base = x * 6;
                let r16 = u16::from_be_bytes([recon[base], recon[base + 1]]);
                let g16 = u16::from_be_bytes([recon[base + 2], recon[base + 3]]);
                let b16 = u16::from_be_bytes([recon[base + 4], recon[base + 5]]);
                let a = if meta.trns_rgb == Some([r16, g16, b16]) {
                    0
                } else {
                    255
                };
                write_pixel(x, [recon[base], recon[base + 2], recon[base + 4], a]);
            }
        }
        // Indexed palette 1/2/4/8-bit
        (3, 1 | 2 | 4 | 8) => {
            let bd = usize::from(meta.bit_depth);
            let mask = if bd == 8 { 0xFF } else { (1u8 << bd) - 1 };
            let per_byte = 8 / bd;
            for x in 0..pass_width {
                let idx = if bd == 8 {
                    usize::from(recon[x])
                } else {
                    let byte = recon[x / per_byte];
                    let shift = 8 - bd - (x % per_byte) * bd;
                    usize::from((byte >> shift) & mask)
                };
                let rgb = *meta
                    .palette
                    .get(idx)
                    .ok_or(GraphicsError::InvalidPng("palette index out of range"))?;
                let a = meta.trns_indexed.get(idx).copied().unwrap_or(255);
                write_pixel(x, [rgb[0], rgb[1], rgb[2], a]);
            }
        }
        // Grayscale + Alpha 8-bit
        (4, 8) => {
            for x in 0..pass_width {
                let g = recon[x * 2];
                let a = recon[x * 2 + 1];
                write_pixel(x, [g, g, g, a]);
            }
        }
        // Grayscale + Alpha 16-bit
        (4, 16) => {
            for x in 0..pass_width {
                let g = recon[x * 4];
                let a = recon[x * 4 + 2];
                write_pixel(x, [g, g, g, a]);
            }
        }
        // RGBA 8-bit
        (6, 8) => {
            for x in 0..pass_width {
                let base = x * 4;
                write_pixel(
                    x,
                    [
                        recon[base],
                        recon[base + 1],
                        recon[base + 2],
                        recon[base + 3],
                    ],
                );
            }
        }
        // RGBA 16-bit
        (6, 16) => {
            for x in 0..pass_width {
                let base = x * 8;
                write_pixel(
                    x,
                    [
                        recon[base],
                        recon[base + 2],
                        recon[base + 4],
                        recon[base + 6],
                    ],
                );
            }
        }
        _ => return Err(GraphicsError::InvalidPng("unsupported PNG color/depth")),
    }
    Ok(())
}

/// Decodes a PNG byte slice into `(width_px, height_px, rgba8)` using our pure-Rust
/// RFC 1950/1951 zlib decompressor with strict dimension and decompression-bomb limits.
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), GraphicsError> {
    if bytes.len() < PNG_SIGNATURE.len() || bytes[..8] != PNG_SIGNATURE {
        return Err(GraphicsError::InvalidPng("invalid PNG signature"));
    }

    let mut pos = 8usize;
    let mut chunk_count = 0usize;
    let mut ihdr: Option<(u32, u32, u8, u8, u8)> = None;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns_raw: Option<Vec<u8>> = None;
    let mut idat = Vec::new();
    let mut saw_iend = false;

    while pos < bytes.len() {
        if chunk_count >= MAX_PNG_CHUNKS {
            return Err(GraphicsError::InvalidPng("too many PNG chunks"));
        }
        chunk_count += 1;

        if pos + 12 > bytes.len() {
            return Err(GraphicsError::InvalidPng("truncated PNG chunk header"));
        }
        let length =
            u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                as usize;
        let chunk_type = [
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ];
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(length)
            .ok_or(GraphicsError::InvalidPng("chunk length overflow"))?;
        let crc_end = data_end
            .checked_add(4)
            .ok_or(GraphicsError::InvalidPng("chunk CRC overflow"))?;
        if crc_end > bytes.len() {
            return Err(GraphicsError::InvalidPng("truncated PNG chunk payload"));
        }
        let chunk_data = &bytes[data_start..data_end];
        let stored_crc = u32::from_be_bytes([
            bytes[data_end],
            bytes[data_end + 1],
            bytes[data_end + 2],
            bytes[data_end + 3],
        ]);
        pos = crc_end;

        // Validate CRC-32 on critical chunks (uppercase first letter) and `tRNS`.
        if chunk_type[0].is_ascii_uppercase() || &chunk_type == b"tRNS" {
            let computed = crc32_ieee(&bytes[data_start - 4..data_end]);
            if computed != stored_crc {
                return Err(GraphicsError::InvalidPng("PNG chunk CRC mismatch"));
            }
        }

        match &chunk_type {
            b"IHDR" => {
                if ihdr.is_some() || chunk_data.len() != 13 {
                    return Err(GraphicsError::InvalidPng("invalid or duplicate IHDR"));
                }
                let width = u32::from_be_bytes([
                    chunk_data[0],
                    chunk_data[1],
                    chunk_data[2],
                    chunk_data[3],
                ]);
                let height = u32::from_be_bytes([
                    chunk_data[4],
                    chunk_data[5],
                    chunk_data[6],
                    chunk_data[7],
                ]);
                let bit_depth = chunk_data[8];
                let color_type = chunk_data[9];
                let compression = chunk_data[10];
                let filter = chunk_data[11];
                let interlace = chunk_data[12];

                if validate_image_dimensions(width, height).is_none() {
                    return Err(GraphicsError::InvalidDimensions);
                }
                if !png_valid_bit_depth(color_type, bit_depth) {
                    return Err(GraphicsError::InvalidPng("invalid color_type/bit_depth"));
                }
                if compression != 0 || filter != 0 || interlace > 1 {
                    return Err(GraphicsError::InvalidPng(
                        "unsupported compression, filter, or interlace method",
                    ));
                }
                ihdr = Some((width, height, bit_depth, color_type, interlace));
            }
            b"PLTE" => {
                if ihdr.is_none() || !chunk_data.len().is_multiple_of(3) || chunk_data.len() > 768 {
                    return Err(GraphicsError::InvalidPng("invalid PLTE chunk"));
                }
                palette.clear();
                palette.reserve(chunk_data.len() / 3);
                for rgb in chunk_data.as_chunks::<3>().0 {
                    palette.push(*rgb);
                }
            }
            b"tRNS" => {
                if ihdr.is_none() || chunk_data.len() > 256 {
                    return Err(GraphicsError::InvalidPng("invalid tRNS chunk"));
                }
                trns_raw = Some(chunk_data.to_vec());
            }
            b"IDAT" => {
                if ihdr.is_none() {
                    return Err(GraphicsError::InvalidPng("IDAT before IHDR"));
                }
                if idat
                    .len()
                    .checked_add(chunk_data.len())
                    .is_none_or(|n| n > MAX_GRAPHICS_PAYLOAD_BYTES)
                {
                    return Err(GraphicsError::PayloadTooLarge);
                }
                idat.extend_from_slice(chunk_data);
            }
            b"IEND" => {
                saw_iend = true;
                break;
            }
            _ => {
                if ihdr.is_none() {
                    return Err(GraphicsError::InvalidPng("chunk before IHDR"));
                }
            }
        }
    }

    let Some((width, height, bit_depth, color_type, interlace)) = ihdr else {
        return Err(GraphicsError::InvalidPng("missing IHDR chunk"));
    };
    if !saw_iend || idat.is_empty() {
        return Err(GraphicsError::InvalidPng("missing IDAT or IEND chunk"));
    }
    if color_type == 3 && palette.is_empty() {
        return Err(GraphicsError::InvalidPng("indexed PNG missing PLTE"));
    }

    let channels =
        png_channels(color_type).ok_or(GraphicsError::InvalidPng("invalid PNG color type"))?;
    let bpp = (channels * usize::from(bit_depth) / 8).max(1);
    let w = width as usize;
    let h = height as usize;

    // Parse tRNS according to color type.
    let mut trns_indexed: &[u8] = &[];
    let mut trns_gray: Option<u16> = None;
    let mut trns_rgb: Option<[u16; 3]> = None;
    if let Some(ref trns) = trns_raw {
        match color_type {
            0 if trns.len() == 2 => {
                trns_gray = Some(u16::from_be_bytes([trns[0], trns[1]]));
            }
            2 if trns.len() == 6 => {
                trns_rgb = Some([
                    u16::from_be_bytes([trns[0], trns[1]]),
                    u16::from_be_bytes([trns[2], trns[3]]),
                    u16::from_be_bytes([trns[4], trns[5]]),
                ]);
            }
            3 => {
                trns_indexed = trns.as_slice();
            }
            _ => {}
        }
    }

    let expected_raw_len = if interlace == 0 {
        let row_bytes =
            png_row_bytes(w, channels, bit_depth).ok_or(GraphicsError::InvalidDimensions)?;
        h.checked_mul(row_bytes + 1)
            .ok_or(GraphicsError::DecompressionLimitExceeded)?
    } else {
        let mut total = 0usize;
        for (x0, y0, dx, dy) in ADAM7_PASSES {
            if w <= x0 || h <= y0 {
                continue;
            }
            let pw = (w - x0).div_ceil(dx);
            let ph = (h - y0).div_ceil(dy);
            let prb =
                png_row_bytes(pw, channels, bit_depth).ok_or(GraphicsError::InvalidDimensions)?;
            total = total
                .checked_add(
                    ph.checked_mul(prb + 1)
                        .ok_or(GraphicsError::DecompressionLimitExceeded)?,
                )
                .ok_or(GraphicsError::DecompressionLimitExceeded)?;
        }
        total
    };

    // Hard decompression ceiling: never exceed `expected_raw_len` OR `2 * MAX_INLINE_IMAGE_BYTES`.
    // (16-bit RGBA images have 8 bytes/pixel raw before downsampling to 4 bytes/pixel RGBA8.)
    let max_raw_cap = (MAX_INLINE_IMAGE_BYTES * 2).saturating_add(h * 2);
    if expected_raw_len > max_raw_cap {
        return Err(GraphicsError::DecompressionLimitExceeded);
    }

    let raw_scanlines = decompress_zlib_bounded(&idat, expected_raw_len)?;
    if raw_scanlines.len() < expected_raw_len {
        return Err(GraphicsError::InvalidPng(
            "decompressed IDAT shorter than expected",
        ));
    }

    let rgba_len =
        validate_image_dimensions(width, height).ok_or(GraphicsError::InvalidDimensions)?;
    let mut rgba = vec![0u8; rgba_len];
    let meta = PngDecodeMeta {
        color_type,
        bit_depth,
        palette: &palette,
        trns_indexed,
        trns_gray,
        trns_rgb,
    };

    if interlace == 0 {
        let row_bytes =
            png_row_bytes(w, channels, bit_depth).ok_or(GraphicsError::InvalidDimensions)?;
        let mut prev = vec![0u8; row_bytes];
        let mut curr = vec![0u8; row_bytes];
        let mut src_off = 0usize;

        for y in 0..h {
            let filter = raw_scanlines[src_off];
            src_off += 1;
            let raw_row = &raw_scanlines[src_off..src_off + row_bytes];
            src_off += row_bytes;
            unfilter_scanline(filter, raw_row, &prev, &mut curr, bpp)?;

            let row_base = y * w * 4;
            unpack_png_row_to_rgba(&curr, w, meta, |x, px| {
                let dst = row_base + x * 4;
                rgba[dst..dst + 4].copy_from_slice(&px);
            })?;
            std::mem::swap(&mut prev, &mut curr);
        }
    } else {
        let mut src_off = 0usize;
        for (x0, y0, dx, dy) in ADAM7_PASSES {
            if w <= x0 || h <= y0 {
                continue;
            }
            let pw = (w - x0).div_ceil(dx);
            let ph = (h - y0).div_ceil(dy);
            let prb =
                png_row_bytes(pw, channels, bit_depth).ok_or(GraphicsError::InvalidDimensions)?;
            let mut prev = vec![0u8; prb];
            let mut curr = vec![0u8; prb];

            for py in 0..ph {
                let filter = raw_scanlines[src_off];
                src_off += 1;
                let raw_row = &raw_scanlines[src_off..src_off + prb];
                src_off += prb;
                unfilter_scanline(filter, raw_row, &prev, &mut curr, bpp)?;

                let dest_y = y0 + py * dy;
                unpack_png_row_to_rgba(&curr, pw, meta, |px_idx, px| {
                    let dest_x = x0 + px_idx * dx;
                    let dst = (dest_y * w + dest_x) * 4;
                    rgba[dst..dst + 4].copy_from_slice(&px);
                })?;
                std::mem::swap(&mut prev, &mut curr);
            }
        }
    }

    Ok((width, height, rgba))
}

// ============================================================================
// Pure-Rust BMP Decoder (uncompressed 24-bit & 32-bit fallback for iTerm2)
// ============================================================================

/// Decodes an uncompressed 24-bit or 32-bit BMP into `(width_px, height_px, rgba8)`.
pub fn decode_bmp(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), GraphicsError> {
    if bytes.len() < 54 || &bytes[0..2] != b"BM" {
        return Err(GraphicsError::InvalidBmp("invalid BMP header"));
    }
    let data_offset = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]) as usize;
    let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    if dib_size < 40 || bytes.len() < 14 + dib_size as usize {
        return Err(GraphicsError::InvalidBmp("unsupported DIB header"));
    }

    let raw_w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
    let raw_h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
    let planes = u16::from_le_bytes([bytes[26], bytes[27]]);
    let bpp = u16::from_le_bytes([bytes[28], bytes[29]]);
    let compression = u32::from_le_bytes([bytes[30], bytes[31], bytes[32], bytes[33]]);

    if raw_w <= 0 || raw_h == 0 || planes != 1 {
        return Err(GraphicsError::InvalidBmp("invalid BMP geometry"));
    }
    if !matches!(bpp, 24 | 32) || !matches!(compression, 0 | 3) {
        return Err(GraphicsError::InvalidBmp(
            "unsupported BMP bit depth or compression",
        ));
    }

    let top_down = raw_h < 0;
    let width = raw_w.cast_unsigned();
    let height = raw_h.unsigned_abs();
    let rgba_len =
        validate_image_dimensions(width, height).ok_or(GraphicsError::InvalidDimensions)?;

    let w = width as usize;
    let h = height as usize;
    let bytes_per_px = usize::from(bpp / 8);
    let row_stride = (w * bytes_per_px).div_ceil(4) * 4;
    let required_end = data_offset
        .checked_add(
            row_stride
                .checked_mul(h)
                .ok_or(GraphicsError::InvalidDimensions)?,
        )
        .ok_or(GraphicsError::InvalidDimensions)?;
    if required_end > bytes.len() {
        return Err(GraphicsError::InvalidBmp("truncated BMP pixel data"));
    }

    let mut rgba = vec![0u8; rgba_len];
    for src_row in 0..h {
        let dst_y = if top_down { src_row } else { h - 1 - src_row };
        let src_base = data_offset + src_row * row_stride;
        let dst_base = dst_y * w * 4;
        for x in 0..w {
            let s = src_base + x * bytes_per_px;
            let d = dst_base + x * 4;
            rgba[d] = bytes[s + 2];
            rgba[d + 1] = bytes[s + 1];
            rgba[d + 2] = bytes[s];
            rgba[d + 3] = if bytes_per_px == 4 { bytes[s + 3] } else { 255 };
        }
    }

    Ok((width, height, rgba))
}

pub(crate) fn decode_raw_rgba(
    width: u32,
    height: u32,
    bytes: Vec<u8>,
) -> Result<(u32, u32, Vec<u8>), GraphicsError> {
    let expected =
        validate_image_dimensions(width, height).ok_or(GraphicsError::InvalidDimensions)?;
    if bytes.len() != expected {
        return Err(GraphicsError::InvalidParameters(
            "RGBA payload length mismatch",
        ));
    }
    Ok((width, height, bytes))
}

pub(crate) fn decode_raw_rgb(
    width: u32,
    height: u32,
    bytes: &[u8],
) -> Result<(u32, u32, Vec<u8>), GraphicsError> {
    let expected_rgba =
        validate_image_dimensions(width, height).ok_or(GraphicsError::InvalidDimensions)?;
    let expected_rgb = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or(GraphicsError::InvalidDimensions)?;
    if bytes.len() != expected_rgb {
        return Err(GraphicsError::InvalidParameters(
            "RGB payload length mismatch",
        ));
    }
    let mut rgba = Vec::with_capacity(expected_rgba);
    for px in bytes.as_chunks::<3>().0 {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    Ok((width, height, rgba))
}
