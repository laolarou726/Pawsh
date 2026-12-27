//! Opt-in per-row Unicode Bidirectional Algorithm (UAX #9) visual reordering for RTL scripts.
//!
//! Powered by pure-Rust `unicode-bidi` (zero C dependencies), gated behind
//! `terminal.experimental_bidi` (default `false`):
//! - Zero overhead on `RowFlags::ASCII_ONLY` rows (never invoked).
//! - Isolates segments separated by box-drawing characters (`U+2500..=U+257F`) so TUI borders
//!   (`tmux`, `vim`, `htop`) remain anchored in their exact logical columns.
//! - Keeps wide-character (`WIDE_CHAR` + `WIDE_CHAR_SPACER`) pairs atomic when reordering cells.

use pawsh_core::{CellFlags, CompactCell};
use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};

/// Fast scan returning `true` only when `cells` contains at least one strong RTL or explicit
/// RTL formatting character (`R`, `AL`, `RLE`, `RLO`, `RLI`).
#[inline]
pub fn row_contains_rtl(cells: &[CompactCell]) -> bool {
    cells.iter().any(|cell| {
        let ch = cell.ch;
        if ch.is_ascii() {
            return false;
        }
        matches!(
            bidi_class(ch),
            BidiClass::R | BidiClass::AL | BidiClass::RLE | BidiClass::RLO | BidiClass::RLI
        )
    })
}

/// Returns `true` for Unicode Box Drawing characters (`U+2500..=U+257F`) used as TUI pane
/// dividers, which act as hard bidi segment barriers so split-pane borders stay fixed.
#[inline]
const fn is_tui_barrier(ch: char) -> bool {
    matches!(ch as u32, 0x2500..=0x257F)
}

/// Visual-to-logical column mapping entry produced by [`compute_visual_column_map`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BidiCellMapping {
    /// Logical column index in the original row.
    pub logical_col: usize,
    /// True when this cell belongs to an odd (right-to-left) UAX #9 embedding level.
    pub is_rtl: bool,
}

/// Computes a visual-order cell sequence for `cells` (same length as `cells`) using UAX #9
/// with an LTR paragraph base level (`Level::ltr()`), preserving TUI box-drawing barriers and
/// wide-char + spacer atomicity.
///
/// Returns `None` when the row contains no RTL characters (fast path — caller uses logical order).
pub fn compute_visual_column_map(cells: &[CompactCell]) -> Option<Vec<BidiCellMapping>> {
    if cells.is_empty() || !row_contains_rtl(cells) {
        return None;
    }

    let mut out = Vec::with_capacity(cells.len());
    let mut seg_start = 0usize;

    while seg_start < cells.len() {
        if is_tui_barrier(cells[seg_start].ch) {
            out.push(BidiCellMapping {
                logical_col: seg_start,
                is_rtl: false,
            });
            seg_start += 1;
            continue;
        }

        let mut seg_end = seg_start + 1;
        while seg_end < cells.len() && !is_tui_barrier(cells[seg_end].ch) {
            seg_end += 1;
        }

        reorder_segment(&cells[seg_start..seg_end], seg_start, &mut out);
        seg_start = seg_end;
    }

    debug_assert_eq!(out.len(), cells.len());
    Some(out)
}

/// Reorders a slice of [`CompactCell`]s into visual column order for display when RTL characters
/// are present. Returns `None` on pure-LTR rows so callers avoid allocations.
pub fn reorder_row_cells_visual(cells: &[CompactCell]) -> Option<Vec<CompactCell>> {
    let mapping = compute_visual_column_map(cells)?;
    let mut visual = Vec::with_capacity(cells.len());
    for entry in mapping {
        visual.push(cells[entry.logical_col]);
    }
    Some(visual)
}

struct Unit {
    start: usize,
    len: usize,
    byte_start: usize,
    byte_end: usize,
}

fn reorder_segment(segment: &[CompactCell], base_col: usize, out: &mut Vec<BidiCellMapping>) {
    if !row_contains_rtl(segment) {
        for offset in 0..segment.len() {
            out.push(BidiCellMapping {
                logical_col: base_col + offset,
                is_rtl: false,
            });
        }
        return;
    }

    // Group logical cells into atomic column units: a `WIDE_CHAR` + its trailing `WIDE_CHAR_SPACER`
    // move together as a single unit during RTL reversal so wide glyphs never split.
    let mut units: Vec<Unit> = Vec::with_capacity(segment.len());
    let mut text = String::with_capacity(segment.len() * 2);
    let mut idx = 0usize;
    while idx < segment.len() {
        let cell = segment[idx];
        let is_wide_pair = cell.flags.contains(CellFlags::WIDE_CHAR)
            && idx + 1 < segment.len()
            && segment[idx + 1].flags.contains(CellFlags::WIDE_CHAR_SPACER);
        let unit_len = if is_wide_pair { 2 } else { 1 };
        let byte_start = text.len();
        let ch = if cell.ch == '\0' || cell.ch == '\n' || cell.ch == '\r' {
            ' '
        } else {
            cell.ch
        };
        text.push(ch);
        let byte_end = text.len();
        units.push(Unit {
            start: idx,
            len: unit_len,
            byte_start,
            byte_end,
        });
        idx += unit_len;
    }

    let bidi_info = BidiInfo::new(&text, Some(Level::ltr()));
    if bidi_info.paragraphs.is_empty() {
        for offset in 0..segment.len() {
            out.push(BidiCellMapping {
                logical_col: base_col + offset,
                is_rtl: false,
            });
        }
        return;
    }

    let para = &bidi_info.paragraphs[0];
    let (levels, runs) = bidi_info.visual_runs(para, 0..text.len());

    // Map each byte range in `runs` back to our atomic `units` slice.
    for run in runs {
        let is_rtl = levels.get(run.start).is_some_and(Level::is_rtl);
        let first_unit = units.partition_point(|u| u.byte_end <= run.start);
        let mut last_unit = first_unit;
        while last_unit < units.len() && units[last_unit].byte_start < run.end {
            last_unit += 1;
        }
        let run_units = &units[first_unit..last_unit];
        if is_rtl {
            for unit in run_units.iter().rev() {
                for delta in 0..unit.len {
                    out.push(BidiCellMapping {
                        logical_col: base_col + unit.start + delta,
                        is_rtl: true,
                    });
                }
            }
        } else {
            for unit in run_units {
                for delta in 0..unit.len {
                    out.push(BidiCellMapping {
                        logical_col: base_col + unit.start + delta,
                        is_rtl: false,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells_from_str(s: &str) -> Vec<CompactCell> {
        let mut out = Vec::new();
        for ch in s.chars() {
            let mut c = CompactCell::blank();
            c.ch = ch;
            if ch == '中' {
                c.flags = CellFlags::WIDE_CHAR;
                out.push(c);
                let mut sp = CompactCell::blank();
                sp.flags = CellFlags::WIDE_CHAR_SPACER;
                out.push(sp);
            } else {
                out.push(c);
            }
        }
        out
    }

    fn cells_to_string(cells: &[CompactCell]) -> String {
        cells
            .iter()
            .filter(|c| !c.flags.contains(CellFlags::WIDE_CHAR_SPACER))
            .map(|c| c.ch)
            .collect()
    }

    #[test]
    fn pure_ltr_and_ascii_rows_return_none_on_fast_path() {
        let ascii = cells_from_str("hello world 123");
        assert!(!row_contains_rtl(&ascii));
        assert!(compute_visual_column_map(&ascii).is_none());
        assert!(reorder_row_cells_visual(&ascii).is_none());

        let cjk = cells_from_str("hello 中 world");
        assert!(!row_contains_rtl(&cjk));
        assert!(reorder_row_cells_visual(&cjk).is_none());
    }

    #[test]
    fn hebrew_and_mixed_ltr_rtl_reorder_visually_with_numbers_preserved() {
        // Logical Hebrew "שלום" (shin, lamed, vav, mem-sofit) -> visual order reverses letters.
        let hebrew = cells_from_str("שלום");
        let reordered = reorder_row_cells_visual(&hebrew).expect("RTL row should reorder");
        assert_eq!(cells_to_string(&reordered), "םולש");

        // Mixed LTR prefix + Hebrew + ASCII digits: "hi שלום 123"
        // Per UAX #9 (LTR base): "hi " (L0), "שלום" (L1), " " (L1), "123" (L2 EN after R)
        // Visual order reverses L1+L2 as a whole while keeping L2 digits LTR -> "hi 123 םולש".
        let mixed = cells_from_str("hi שלום 123");
        let reordered_mixed = reorder_row_cells_visual(&mixed).expect("mixed row should reorder");
        let vis = cells_to_string(&reordered_mixed);
        assert_eq!(vis, "hi 123 םולש");
    }

    #[test]
    fn tui_box_drawing_barriers_keep_split_borders_anchored() {
        // Left pane has Hebrew, divider '│' at col 4, right pane has "ok".
        let row = cells_from_str("שלום│ok");
        let vis = reorder_row_cells_visual(&row).expect("contains RTL");
        assert_eq!(vis[4].ch, '│');
        assert_eq!(cells_to_string(&vis[..4]), "םולש");
        assert_eq!(cells_to_string(&vis[5..]), "ok");
    }

    #[test]
    fn wide_cjk_cell_pairs_stay_atomic_alongside_rtl() {
        let row = cells_from_str("שלום中");
        let vis = reorder_row_cells_visual(&row).expect("contains RTL");
        assert_eq!(vis.len(), row.len());
        let wide_idx = vis.iter().position(|c| c.ch == '中').expect("wide char");
        assert!(vis[wide_idx].flags.contains(CellFlags::WIDE_CHAR));
        assert!(
            vis[wide_idx + 1]
                .flags
                .contains(CellFlags::WIDE_CHAR_SPACER)
        );
    }
}
