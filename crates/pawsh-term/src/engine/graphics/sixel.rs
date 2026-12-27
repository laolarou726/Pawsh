//! Pure-Rust DEC Sixel (`DCS P1;P2;P3 q ... ST`) decoder.

use pawsh_core::{MAX_INLINE_IMAGE_BYTES, MAX_INLINE_IMAGE_DIMENSION, validate_image_dimensions};

use super::{GraphicsError, SIXEL_PALETTE_LEN, f32_to_u8_clamped};

// ============================================================================
// Sixel Graphics Parser (DCS [P1;P2;P3] q <sixel data> ST)
// ============================================================================

/// Default VT340 16-color Sixel palette.
const VT340_DEFAULT_PALETTE: [[u8; 3]; 16] = [
    [0, 0, 0],       // 0: black
    [51, 51, 204],   // 1: blue
    [204, 33, 33],   // 2: red
    [51, 204, 51],   // 3: green
    [204, 51, 204],  // 4: magenta
    [51, 204, 204],  // 5: cyan
    [204, 204, 51],  // 6: yellow
    [135, 135, 135], // 7: gray 50%
    [66, 66, 66],    // 8: gray 25%
    [84, 84, 153],   // 9: less saturated blue
    [153, 66, 66],   // 10: less saturated red
    [84, 153, 84],   // 11: less saturated green
    [153, 84, 153],  // 12: less saturated magenta
    [84, 153, 153],  // 13: less saturated cyan
    [153, 153, 84],  // 14: less saturated yellow
    [204, 204, 204], // 15: gray 75%
];

/// Converts VT340 Sixel HLS (`h` in `0..=360` with `0=blue, 120=red, 240=green`,
/// `l` in `0..=100`, `s` in `0..=100`) into RGB8.
pub(crate) fn sixel_hls_to_rgb(h_dec: u32, l_pct: u32, s_pct: u32) -> [u8; 3] {
    let l = (l_pct.min(100) as f32) / 100.0;
    let s = (s_pct.min(100) as f32) / 100.0;
    if s <= 0.0001 {
        let g = f32_to_u8_clamped(l * 255.0);
        return [g, g, g];
    }
    // Shift DEC hue (0=blue, 120=red, 240=green) into standard CSS HSL (0=red, 120=green, 240=blue).
    let h_std = ((h_dec % 360) + 240) % 360;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h_prime = (h_std as f32) / 60.0;
    let x = c * (1.0 - ((h_prime % 2.0) - 1.0).abs());
    let (r1, g1, b1) = match h_std {
        0..60 => (c, x, 0.0),
        60..120 => (x, c, 0.0),
        120..180 => (0.0, c, x),
        180..240 => (0.0, x, c),
        240..300 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    [
        f32_to_u8_clamped((r1 + m) * 255.0),
        f32_to_u8_clamped((g1 + m) * 255.0),
        f32_to_u8_clamped((b1 + m) * 255.0),
    ]
}

fn parse_sixel_params(data: &[u8], pos: &mut usize) -> [Option<u32>; 5] {
    let mut params = [None; 5];
    let mut idx = 0usize;
    let mut current: Option<u32> = None;

    while *pos < data.len() {
        let b = data[*pos];
        if b.is_ascii_digit() {
            let d = u32::from(b - b'0');
            current = Some(current.unwrap_or(0).saturating_mul(10).saturating_add(d));
            *pos += 1;
        } else if b == b';' {
            if idx < params.len() {
                params[idx] = current;
                idx += 1;
            }
            current = None;
            *pos += 1;
        } else {
            break;
        }
    }
    if idx < params.len() && current.is_some() {
        params[idx] = current;
    }
    params
}

/// Decoded Sixel image result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedSixel {
    pub width_px: u32,
    pub height_px: u32,
    pub rgba: Vec<u8>,
    pub ended_with_newline: bool,
}

/// Decodes a DEC Sixel DCS sequence (`params` = slice before `q`, `body` = slice after `q` before `ST`).
pub fn decode_sixel(dcs_params: &[u8], body: &[u8]) -> Result<DecodedSixel, GraphicsError> {
    // Parse DCS P1;P2;P3 parameters. P2 == 1 requests transparent background.
    let mut p_cursor = 0usize;
    let header_params = parse_sixel_params(dcs_params, &mut p_cursor);
    let transparent_bg = header_params[1] == Some(1);

    let mut palette = [[0u8; 3]; SIXEL_PALETTE_LEN];
    for (i, &rgb) in VT340_DEFAULT_PALETTE.iter().enumerate() {
        palette[i] = rgb;
    }
    for (i, slot) in palette.iter_mut().enumerate().skip(16) {
        let v = u8::try_from(i).unwrap_or(255);
        *slot = [v, v, v];
    }

    let mut active_color: usize = 0;
    let mut cursor_x: u32 = 0;
    let mut cursor_y: u32 = 0;
    let mut declared_w: u32 = 0;
    let mut declared_h: u32 = 0;
    let mut max_x: u32 = 0;
    let mut max_y: u32 = 0;
    let mut ended_with_newline = false;

    // Sparse row-bucketed draw commands so we never allocate before knowing final bounds,
    // while strictly bounding both coordinates and memory.
    let mut bands: Vec<(u32, u32, u32, u8, [u8; 3])> = Vec::new();
    let max_ops = MAX_INLINE_IMAGE_BYTES / 4;

    let mut i = 0usize;
    while i < body.len() {
        let b = body[i];
        match b {
            b'"' => {
                // Raster attributes: `"Pan;Pad;Ph;Pv`
                i += 1;
                let attrs = parse_sixel_params(body, &mut i);
                if let Some(ph) = attrs[2] {
                    declared_w = ph.min(MAX_INLINE_IMAGE_DIMENSION);
                }
                if let Some(pv) = attrs[3] {
                    declared_h = pv.min(MAX_INLINE_IMAGE_DIMENSION);
                }
            }
            b'#' => {
                // Color register select or define: `#Pc` or `#Pc;Pu;Px;Py;Pz`
                i += 1;
                let cp = parse_sixel_params(body, &mut i);
                let reg = (cp[0].unwrap_or(0) as usize) % SIXEL_PALETTE_LEN;
                active_color = reg;
                match cp[1] {
                    Some(2) => {
                        // RGB percentages 0..=100
                        let r = u8::try_from((cp[2].unwrap_or(0).min(100) * 255 + 50) / 100)
                            .unwrap_or(255);
                        let g = u8::try_from((cp[3].unwrap_or(0).min(100) * 255 + 50) / 100)
                            .unwrap_or(255);
                        let bl = u8::try_from((cp[4].unwrap_or(0).min(100) * 255 + 50) / 100)
                            .unwrap_or(255);
                        palette[reg] = [r, g, bl];
                    }
                    Some(1) => {
                        // VT340 HLS: h (0..=360), l (0..=100), s (0..=100)
                        palette[reg] = sixel_hls_to_rgb(
                            cp[2].unwrap_or(0),
                            cp[3].unwrap_or(0),
                            cp[4].unwrap_or(0),
                        );
                    }
                    _ => {}
                }
            }
            b'!' => {
                // Graphics Repeat Introducer: `!Pn<sixel_char>`
                i += 1;
                let mut count: u32 = 0;
                let mut saw_digit = false;
                while i < body.len() && body[i].is_ascii_digit() {
                    saw_digit = true;
                    count = count
                        .saturating_mul(10)
                        .saturating_add(u32::from(body[i] - b'0'));
                    i += 1;
                }
                let repeat = if saw_digit { count } else { 1 };
                if i < body.len() && (0x3F..=0x7E).contains(&body[i]) {
                    let bits = body[i] - 0x3F;
                    i += 1;
                    ended_with_newline = false;
                    if repeat > 0
                        && cursor_x < MAX_INLINE_IMAGE_DIMENSION
                        && cursor_y < MAX_INLINE_IMAGE_DIMENSION
                    {
                        let clamped_repeat =
                            repeat.min(MAX_INLINE_IMAGE_DIMENSION.saturating_sub(cursor_x));
                        if bits != 0 && clamped_repeat > 0 {
                            if bands.len() >= max_ops {
                                return Err(GraphicsError::PayloadTooLarge);
                            }
                            bands.push((
                                cursor_x,
                                cursor_y,
                                clamped_repeat,
                                bits,
                                palette[active_color],
                            ));
                            let highest_bit = 8 - bits.leading_zeros();
                            max_y =
                                max_y.max((cursor_y + highest_bit).min(MAX_INLINE_IMAGE_DIMENSION));
                        }
                        cursor_x = cursor_x.saturating_add(clamped_repeat);
                        max_x = max_x.max(cursor_x.min(MAX_INLINE_IMAGE_DIMENSION));
                        if bits == 0 {
                            max_y = max_y.max((cursor_y + 6).min(MAX_INLINE_IMAGE_DIMENSION));
                        }
                    }
                }
            }
            b'$' => {
                // Graphics carriage return.
                cursor_x = 0;
                i += 1;
            }
            b'-' => {
                // Graphics newline (advance 6 vertical pixels).
                cursor_x = 0;
                cursor_y = cursor_y.saturating_add(6);
                ended_with_newline = true;
                i += 1;
            }
            0x3F..=0x7E => {
                let bits = b - 0x3F;
                i += 1;
                ended_with_newline = false;
                if cursor_x < MAX_INLINE_IMAGE_DIMENSION && cursor_y < MAX_INLINE_IMAGE_DIMENSION {
                    if bits != 0 {
                        if bands.len() >= max_ops {
                            return Err(GraphicsError::PayloadTooLarge);
                        }
                        bands.push((cursor_x, cursor_y, 1, bits, palette[active_color]));
                        let highest_bit = 8 - bits.leading_zeros();
                        max_y = max_y.max((cursor_y + highest_bit).min(MAX_INLINE_IMAGE_DIMENSION));
                    } else {
                        max_y = max_y.max((cursor_y + 6).min(MAX_INLINE_IMAGE_DIMENSION));
                    }
                    cursor_x = cursor_x.saturating_add(1);
                    max_x = max_x.max(cursor_x.min(MAX_INLINE_IMAGE_DIMENSION));
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    let width_px = declared_w.max(max_x);
    let height_px = declared_h.max(max_y);
    let rgba_len =
        validate_image_dimensions(width_px, height_px).ok_or(GraphicsError::InvalidDimensions)?;

    let mut rgba = vec![0u8; rgba_len];
    if !transparent_bg {
        let bg = palette[0];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[0] = bg[0];
            px[1] = bg[1];
            px[2] = bg[2];
            px[3] = 255;
        }
    }

    let w = width_px as usize;
    let h = height_px as usize;
    for (x0, y0, repeat, bits, rgb) in bands {
        let x_start = x0 as usize;
        let x_end = (x_start + repeat as usize).min(w);
        for bit in 0..6u32 {
            if (bits & (1 << bit)) == 0 {
                continue;
            }
            let y = (y0 + bit) as usize;
            if y >= h {
                continue;
            }
            let row_base = y * w * 4;
            for x in x_start..x_end {
                let dst = row_base + x * 4;
                rgba[dst] = rgb[0];
                rgba[dst + 1] = rgb[1];
                rgba[dst + 2] = rgb[2];
                rgba[dst + 3] = 255;
            }
        }
    }

    Ok(DecodedSixel {
        width_px,
        height_px,
        rgba,
        ended_with_newline,
    })
}
