//! Kitty Graphics Protocol Unicode Placeholders (`U=1`) for tmux and multiplexer support.
//!
//! Per the Kitty Unicode Placeholder specification:
//! - Virtual placements are created with `U=1` (via `a=T` or `a=p`) and do not move the cursor.
//! - Applications emit placeholder cells using base character `U+10EEEE` with up to three
//!   combining diacritics from [`KITTY_DIACRITICS`] encoding `(row, col, image_id_msb)`.
//! - The cell's foreground color encodes the low 24 bits of `image_id` (24-bit RGB or 8-bit
//!   palette index), and the cell's underline color optionally encodes `placement_id`.
//! - Adjacent cells on the same row sharing `(image_id, placement_id)` may omit the column
//!   (or both row & column) diacritics to continue sequentially from the preceding cell.

use std::collections::HashMap;
use std::sync::Arc;

use pawsh_core::{ImageSourceRect, InlineImageData, VisibleImageClip, VisibleImagePlacement};
use rustc_hash::FxHashMap;

/// Unicode private-use character designating a Kitty graphics placeholder cell.
pub const UNICODE_PLACEHOLDER_CHAR: char = '\u{10EEEE}';

/// Official 297-entry Kitty row/column/MSB combining diacritic lookup table
/// (`gen/rowcolumn-diacritics.txt`, strictly sorted in ascending Unicode scalar order).
pub const KITTY_DIACRITICS: [char; 297] = [
    '\u{0305}',
    '\u{030D}',
    '\u{030E}',
    '\u{0310}',
    '\u{0312}',
    '\u{033D}',
    '\u{033E}',
    '\u{033F}',
    '\u{0346}',
    '\u{034A}',
    '\u{034B}',
    '\u{034C}',
    '\u{0350}',
    '\u{0351}',
    '\u{0352}',
    '\u{0357}',
    '\u{035B}',
    '\u{0363}',
    '\u{0364}',
    '\u{0365}',
    '\u{0366}',
    '\u{0367}',
    '\u{0368}',
    '\u{0369}',
    '\u{036A}',
    '\u{036B}',
    '\u{036C}',
    '\u{036D}',
    '\u{036E}',
    '\u{036F}',
    '\u{0483}',
    '\u{0484}',
    '\u{0485}',
    '\u{0486}',
    '\u{0487}',
    '\u{0592}',
    '\u{0593}',
    '\u{0594}',
    '\u{0595}',
    '\u{0597}',
    '\u{0598}',
    '\u{0599}',
    '\u{059C}',
    '\u{059D}',
    '\u{059E}',
    '\u{059F}',
    '\u{05A0}',
    '\u{05A1}',
    '\u{05A8}',
    '\u{05A9}',
    '\u{05AB}',
    '\u{05AC}',
    '\u{05AF}',
    '\u{05C4}',
    '\u{0610}',
    '\u{0611}',
    '\u{0612}',
    '\u{0613}',
    '\u{0614}',
    '\u{0615}',
    '\u{0616}',
    '\u{0617}',
    '\u{0657}',
    '\u{0658}',
    '\u{0659}',
    '\u{065A}',
    '\u{065B}',
    '\u{065D}',
    '\u{065E}',
    '\u{06D6}',
    '\u{06D7}',
    '\u{06D8}',
    '\u{06D9}',
    '\u{06DA}',
    '\u{06DB}',
    '\u{06DC}',
    '\u{06DF}',
    '\u{06E0}',
    '\u{06E1}',
    '\u{06E2}',
    '\u{06E4}',
    '\u{06E7}',
    '\u{06E8}',
    '\u{06EB}',
    '\u{06EC}',
    '\u{0730}',
    '\u{0732}',
    '\u{0733}',
    '\u{0735}',
    '\u{0736}',
    '\u{073A}',
    '\u{073D}',
    '\u{073F}',
    '\u{0740}',
    '\u{0741}',
    '\u{0743}',
    '\u{0745}',
    '\u{0747}',
    '\u{0749}',
    '\u{074A}',
    '\u{07EB}',
    '\u{07EC}',
    '\u{07ED}',
    '\u{07EE}',
    '\u{07EF}',
    '\u{07F0}',
    '\u{07F1}',
    '\u{07F3}',
    '\u{0816}',
    '\u{0817}',
    '\u{0818}',
    '\u{0819}',
    '\u{081B}',
    '\u{081C}',
    '\u{081D}',
    '\u{081E}',
    '\u{081F}',
    '\u{0820}',
    '\u{0821}',
    '\u{0822}',
    '\u{0823}',
    '\u{0825}',
    '\u{0826}',
    '\u{0827}',
    '\u{0829}',
    '\u{082A}',
    '\u{082B}',
    '\u{082C}',
    '\u{082D}',
    '\u{0951}',
    '\u{0953}',
    '\u{0954}',
    '\u{0F82}',
    '\u{0F83}',
    '\u{0F86}',
    '\u{0F87}',
    '\u{135D}',
    '\u{135E}',
    '\u{135F}',
    '\u{17DD}',
    '\u{193A}',
    '\u{1A17}',
    '\u{1A75}',
    '\u{1A76}',
    '\u{1A77}',
    '\u{1A78}',
    '\u{1A79}',
    '\u{1A7A}',
    '\u{1A7B}',
    '\u{1A7C}',
    '\u{1B6B}',
    '\u{1B6D}',
    '\u{1B6E}',
    '\u{1B6F}',
    '\u{1B70}',
    '\u{1B71}',
    '\u{1B72}',
    '\u{1B73}',
    '\u{1CD0}',
    '\u{1CD1}',
    '\u{1CD2}',
    '\u{1CDA}',
    '\u{1CDB}',
    '\u{1CE0}',
    '\u{1DC0}',
    '\u{1DC1}',
    '\u{1DC3}',
    '\u{1DC4}',
    '\u{1DC5}',
    '\u{1DC6}',
    '\u{1DC7}',
    '\u{1DC8}',
    '\u{1DC9}',
    '\u{1DCB}',
    '\u{1DCC}',
    '\u{1DD1}',
    '\u{1DD2}',
    '\u{1DD3}',
    '\u{1DD4}',
    '\u{1DD5}',
    '\u{1DD6}',
    '\u{1DD7}',
    '\u{1DD8}',
    '\u{1DD9}',
    '\u{1DDA}',
    '\u{1DDB}',
    '\u{1DDC}',
    '\u{1DDD}',
    '\u{1DDE}',
    '\u{1DDF}',
    '\u{1DE0}',
    '\u{1DE1}',
    '\u{1DE2}',
    '\u{1DE3}',
    '\u{1DE4}',
    '\u{1DE5}',
    '\u{1DE6}',
    '\u{1DFE}',
    '\u{20D0}',
    '\u{20D1}',
    '\u{20D4}',
    '\u{20D5}',
    '\u{20D6}',
    '\u{20D7}',
    '\u{20DB}',
    '\u{20DC}',
    '\u{20E1}',
    '\u{20E7}',
    '\u{20E9}',
    '\u{20F0}',
    '\u{2CEF}',
    '\u{2CF0}',
    '\u{2CF1}',
    '\u{2DE0}',
    '\u{2DE1}',
    '\u{2DE2}',
    '\u{2DE3}',
    '\u{2DE4}',
    '\u{2DE5}',
    '\u{2DE6}',
    '\u{2DE7}',
    '\u{2DE8}',
    '\u{2DE9}',
    '\u{2DEA}',
    '\u{2DEB}',
    '\u{2DEC}',
    '\u{2DED}',
    '\u{2DEE}',
    '\u{2DEF}',
    '\u{2DF0}',
    '\u{2DF1}',
    '\u{2DF2}',
    '\u{2DF3}',
    '\u{2DF4}',
    '\u{2DF5}',
    '\u{2DF6}',
    '\u{2DF7}',
    '\u{2DF8}',
    '\u{2DF9}',
    '\u{2DFA}',
    '\u{2DFB}',
    '\u{2DFC}',
    '\u{2DFD}',
    '\u{2DFE}',
    '\u{2DFF}',
    '\u{A66F}',
    '\u{A67C}',
    '\u{A67D}',
    '\u{A6F0}',
    '\u{A6F1}',
    '\u{A8E0}',
    '\u{A8E1}',
    '\u{A8E2}',
    '\u{A8E3}',
    '\u{A8E4}',
    '\u{A8E5}',
    '\u{A8E6}',
    '\u{A8E7}',
    '\u{A8E8}',
    '\u{A8E9}',
    '\u{A8EA}',
    '\u{A8EB}',
    '\u{A8EC}',
    '\u{A8ED}',
    '\u{A8EE}',
    '\u{A8EF}',
    '\u{A8F0}',
    '\u{A8F1}',
    '\u{AAB0}',
    '\u{AAB2}',
    '\u{AAB3}',
    '\u{AAB7}',
    '\u{AAB8}',
    '\u{AABE}',
    '\u{AABF}',
    '\u{AAC1}',
    '\u{FE20}',
    '\u{FE21}',
    '\u{FE22}',
    '\u{FE23}',
    '\u{FE24}',
    '\u{FE25}',
    '\u{FE26}',
    '\u{10A0F}',
    '\u{10A38}',
    '\u{1D185}',
    '\u{1D186}',
    '\u{1D187}',
    '\u{1D188}',
    '\u{1D189}',
    '\u{1D1AA}',
    '\u{1D1AB}',
    '\u{1D1AC}',
    '\u{1D1AD}',
    '\u{1D242}',
    '\u{1D243}',
    '\u{1D244}',
];

/// Converts a Kitty row/column/MSB diacritic character into its 0-based index (`0..297`).
#[inline]
pub fn diacritic_to_index(c: char) -> Option<u16> {
    KITTY_DIACRITICS
        .binary_search(&c)
        .ok()
        .and_then(|idx| u16::try_from(idx).ok())
}

/// Converts a 0-based index (`0..297`) into its corresponding Kitty placeholder diacritic.
#[inline]
pub const fn index_to_diacritic(index: usize) -> Option<char> {
    if index < KITTY_DIACRITICS.len() {
        Some(KITTY_DIACRITICS[index])
    } else {
        None
    }
}

/// Stored metadata for a Kitty virtual placement (`U=1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VirtualPlacement {
    pub image_id: u32,
    pub placement_id: u32,
    pub cols: usize,
    pub rows: usize,
    pub source_rect: ImageSourceRect,
    pub z_index: i32,
    pub preserve_aspect_ratio: bool,
}

/// Lightweight grid-cell view passed when scanning a viewport for `U+10EEEE` placeholders.
#[derive(Clone, Copy, Debug)]
pub struct PlaceholderCellInput<'a> {
    pub ch: char,
    pub zerowidth: Option<&'a [char]>,
    /// Low 24 bits of image ID decoded from the cell's foreground color.
    pub fg_id_low24: Option<u32>,
    /// Optional placement ID decoded from the cell's underline color.
    pub underline_id: Option<u32>,
}

/// Decoded placeholder coordinates for a single grid cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParsedPlaceholderCell {
    pub image_id: u32,
    pub placement_id: u32,
    pub row: Option<u16>,
    pub col: Option<u16>,
    pub has_msb: bool,
}

/// Decodes a single grid cell as a Kitty Unicode placeholder (`U+10EEEE`).
pub fn parse_placeholder_cell(input: PlaceholderCellInput<'_>) -> Option<ParsedPlaceholderCell> {
    if input.ch != UNICODE_PLACEHOLDER_CHAR {
        return None;
    }
    let low24 = input.fg_id_low24?;
    let mut row: Option<u16> = None;
    let mut col: Option<u16> = None;
    let mut msb: Option<u8> = None;

    if let Some(zw) = input.zerowidth {
        let mut diacritic_slot = 0u8;
        for &c in zw {
            if let Some(idx) = diacritic_to_index(c) {
                match diacritic_slot {
                    0 => row = Some(idx),
                    1 => col = Some(idx),
                    2 => {
                        if let Ok(b) = u8::try_from(idx) {
                            msb = Some(b);
                        }
                    }
                    _ => break,
                }
                diacritic_slot = diacritic_slot.saturating_add(1);
            }
        }
    }

    let image_id = (u32::from(msb.unwrap_or(0)) << 24) | (low24 & 0x00FF_FFFF);
    if image_id == 0 {
        return None;
    }

    Some(ParsedPlaceholderCell {
        image_id,
        placement_id: input.underline_id.unwrap_or(0),
        row,
        col,
        has_msb: msb.is_some(),
    })
}

/// Decodes an `alacritty_terminal` ANSI color into the 24-bit Kitty placeholder ID component.
pub(crate) fn ansi_color_to_kitty_id(color: vte::ansi::Color) -> Option<u32> {
    use vte::ansi::{Color, NamedColor};
    match color {
        Color::Spec(rgb) => {
            Some((u32::from(rgb.r) << 16) | (u32::from(rgb.g) << 8) | u32::from(rgb.b))
        }
        Color::Indexed(idx) => Some(u32::from(idx)),
        Color::Named(named) => {
            let idx: u32 = match named {
                NamedColor::Black => 0,
                NamedColor::Red => 1,
                NamedColor::Green => 2,
                NamedColor::Yellow => 3,
                NamedColor::Blue => 4,
                NamedColor::Magenta => 5,
                NamedColor::Cyan => 6,
                NamedColor::White => 7,
                NamedColor::BrightBlack => 8,
                NamedColor::BrightRed => 9,
                NamedColor::BrightGreen => 10,
                NamedColor::BrightYellow => 11,
                NamedColor::BrightBlue => 12,
                NamedColor::BrightMagenta => 13,
                NamedColor::BrightCyan => 14,
                NamedColor::BrightWhite => 15,
                _ => return None,
            };
            Some(idx)
        }
    }
}

/// Internal accumulator coalescing placeholder cells sharing a virtual image origin
/// `(image_id, placement_id, origin_vp_row, origin_vp_col)` into one visible placement rect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PlaceholderGroupKey {
    image_id: u32,
    placement_id: u32,
    origin_vp_row: i32,
    origin_vp_col: i32,
}

struct PlaceholderBounds {
    min_vp_row: usize,
    max_vp_row: usize,
    min_vp_col: usize,
    max_vp_col: usize,
    min_src_row: usize,
    max_src_row: usize,
    min_src_col: usize,
    max_src_col: usize,
}

/// Scans viewport grid cells for Kitty Unicode placeholders (`U+10EEEE`) and resolves them
/// against stored `U=1` virtual placements into concrete [`VisibleImagePlacement`] rects.
///
/// Handles tmux split-pane clipping naturally: if only a sub-rectangle of the virtual
/// placement's `(src_col, src_row)` tiles is visible on screen, `source_rect` is cropped
/// proportionally to that visible sub-rectangle.
pub(crate) fn project_virtual_placements<'a, F, G>(
    viewport_rows: usize,
    viewport_cols: usize,
    virtual_placements: &FxHashMap<(u32, u32), VirtualPlacement>,
    mut cell_at: F,
    mut resolve_image: G,
) -> Vec<VisibleImagePlacement>
where
    F: FnMut(usize, usize) -> PlaceholderCellInput<'a>,
    G: FnMut(u32) -> Option<Arc<InlineImageData>>,
{
    if virtual_placements.is_empty() || viewport_rows == 0 || viewport_cols == 0 {
        return Vec::new();
    }

    let mut groups: FxHashMap<PlaceholderGroupKey, PlaceholderBounds> = HashMap::default();

    for vp_row in 0..viewport_rows {
        // Track preceding cell on this row for implicit sequential column continuation.
        let mut prev: Option<(u32, u32, u16, u16)> = None;

        for vp_col in 0..viewport_cols {
            let Some(parsed) = parse_placeholder_cell(cell_at(vp_row, vp_col)) else {
                prev = None;
                continue;
            };

            // Resolve omitted row/col diacritics from the adjacent left cell when part of the same run.
            let (src_row, src_col, image_id) = match (parsed.row, parsed.col, prev) {
                (Some(r), Some(c), _) => (r, c, parsed.image_id),
                (Some(r), None, Some((p_img, p_pid, p_r, p_c)))
                    if (parsed.has_msb && parsed.image_id == p_img
                        || !parsed.has_msb
                            && (parsed.image_id & 0x00FF_FFFF) == (p_img & 0x00FF_FFFF))
                        && parsed.placement_id == p_pid
                        && r == p_r =>
                {
                    (r, p_c.saturating_add(1), p_img)
                }
                (Some(r), None, _) => (r, 0, parsed.image_id),
                (None, None, Some((p_img, p_pid, p_r, p_c)))
                    if (parsed.has_msb && parsed.image_id == p_img
                        || !parsed.has_msb
                            && (parsed.image_id & 0x00FF_FFFF) == (p_img & 0x00FF_FFFF))
                        && parsed.placement_id == p_pid =>
                {
                    (p_r, p_c.saturating_add(1), p_img)
                }
                _ => {
                    prev = None;
                    continue;
                }
            };

            prev = Some((image_id, parsed.placement_id, src_row, src_col));

            // Match explicit `(image_id, placement_id)` or fallback to `(image_id, 0)` / any single virtual placement for `image_id`.
            let Some(vp) =
                find_virtual_placement(virtual_placements, image_id, parsed.placement_id)
            else {
                continue;
            };
            let sr = usize::from(src_row);
            let sc = usize::from(src_col);
            if sr >= vp.rows || sc >= vp.cols {
                continue;
            }

            let origin_vp_row = i32::try_from(vp_row)
                .unwrap_or(i32::MAX)
                .saturating_sub(i32::from(src_row));
            let origin_vp_col = i32::try_from(vp_col)
                .unwrap_or(i32::MAX)
                .saturating_sub(i32::from(src_col));

            let key = PlaceholderGroupKey {
                image_id: vp.image_id,
                placement_id: vp.placement_id,
                origin_vp_row,
                origin_vp_col,
            };
            groups
                .entry(key)
                .and_modify(|b| {
                    b.min_vp_row = b.min_vp_row.min(vp_row);
                    b.max_vp_row = b.max_vp_row.max(vp_row);
                    b.min_vp_col = b.min_vp_col.min(vp_col);
                    b.max_vp_col = b.max_vp_col.max(vp_col);
                    b.min_src_row = b.min_src_row.min(sr);
                    b.max_src_row = b.max_src_row.max(sr);
                    b.min_src_col = b.min_src_col.min(sc);
                    b.max_src_col = b.max_src_col.max(sc);
                })
                .or_insert(PlaceholderBounds {
                    min_vp_row: vp_row,
                    max_vp_row: vp_row,
                    min_vp_col: vp_col,
                    max_vp_col: vp_col,
                    min_src_row: sr,
                    max_src_row: sr,
                    min_src_col: sc,
                    max_src_col: sc,
                });
        }
    }

    let mut out = Vec::with_capacity(groups.len());
    for (key, bounds) in groups {
        let Some(vp) = virtual_placements.get(&(key.image_id, key.placement_id)) else {
            continue;
        };
        let Some(image) = resolve_image(vp.image_id) else {
            continue;
        };
        let Some(base_rect) = vp
            .source_rect
            .clamp_to_image(image.width_px, image.height_px)
        else {
            continue;
        };

        let vis_cols = bounds.max_vp_col - bounds.min_vp_col + 1;
        let vis_rows = bounds.max_vp_row - bounds.min_vp_row + 1;

        // Crop `base_rect` proportionally to `[min_src_col..=max_src_col, min_src_row..=max_src_row]`.
        let total_cols = vp.cols.max(1) as u64;
        let total_rows = vp.rows.max(1) as u64;
        let base_w = u64::from(base_rect.width);
        let base_h = u64::from(base_rect.height);

        let sx0 = (bounds.min_src_col as u64 * base_w) / total_cols;
        let sx1 = (((bounds.max_src_col + 1) as u64 * base_w) / total_cols)
            .max(sx0 + 1)
            .min(base_w);
        let sy0 = (bounds.min_src_row as u64 * base_h) / total_rows;
        let sy1 = (((bounds.max_src_row + 1) as u64 * base_h) / total_rows)
            .max(sy0 + 1)
            .min(base_h);

        let cropped_rect = ImageSourceRect {
            x: base_rect.x.saturating_add(u32::try_from(sx0).unwrap_or(0)),
            y: base_rect.y.saturating_add(u32::try_from(sy0).unwrap_or(0)),
            width: u32::try_from(sx1.saturating_sub(sx0)).unwrap_or(1).max(1),
            height: u32::try_from(sy1.saturating_sub(sy0)).unwrap_or(1).max(1),
        };
        let Some(final_rect) = cropped_rect.clamp_to_image(image.width_px, image.height_px) else {
            continue;
        };

        out.push(VisibleImagePlacement {
            placement_id: vp.placement_id,
            image_id: vp.image_id,
            content_revision: image.content_revision,
            image,
            viewport_row: i32::try_from(bounds.min_vp_row).unwrap_or(i32::MAX),
            col: bounds.min_vp_col,
            cols: vis_cols,
            rows: vis_rows,
            pixel_offset_x: 0,
            pixel_offset_y: 0,
            source_rect: final_rect,
            clip: VisibleImageClip {
                clipped_top_rows: 0,
                clipped_bottom_rows: 0,
                visible_start_row: bounds.min_vp_row,
                visible_end_row: bounds.max_vp_row + 1,
            },
            z_index: vp.z_index,
            preserve_aspect_ratio: vp.preserve_aspect_ratio,
        });
    }

    out
}

fn find_virtual_placement(
    map: &FxHashMap<(u32, u32), VirtualPlacement>,
    image_id: u32,
    placement_id: u32,
) -> Option<&VirtualPlacement> {
    if let Some(vp) = map.get(&(image_id, placement_id)) {
        return Some(vp);
    }
    if placement_id == 0 {
        // When underline color is absent, Kitty matches any virtual placement for `image_id`
        // (preferring the lowest placement_id for determinism).
        return map
            .values()
            .filter(|vp| vp.image_id == image_id)
            .min_by_key(|vp| vp.placement_id);
    }
    None
}
