//! Damage-tracked incremental [`TerminalSnapshot`] builder backed by `alacritty_terminal::Term::damage()`.
//!
//! Only damaged viewport rows are rebuilt into 16B `Copy` [`CompactCell`] rows; untouched rows
//! reuse their existing `Arc<TerminalRow>` pointers verbatim (preserving `generation` and
//! `content_hash` so downstream GPU canvas shaping skips undamaged rows in O(1)).
//! Pure scrollback navigation also shifts existing `Arc<TerminalRow>`s in place and builds
//! only newly exposed rows.

use std::sync::Arc;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::{TermDamage, TermMode, point_to_viewport};
use pawsh_core::{
    CursorShape, CursorState, SelectionPoint, TerminalRow, TerminalSelection, TerminalSize,
    TerminalSnapshot,
};

use super::TerminalEngine;
use super::convert::{build_terminal_row, convert_cursor_shape, convert_mode};

impl TerminalEngine {
    /// Synchronizes only damaged viewport rows from `alacritty_terminal::Term::damage()`
    /// and returns an immutable, row-shared `Arc<TerminalSnapshot>`.
    pub fn sync_snapshot(&mut self) -> Arc<TerminalSnapshot> {
        let (cols, rows, history_size, display_offset) = {
            let grid = self.term.grid();
            let cols = grid.columns();
            let rows = grid.screen_lines();
            let history_size = grid.history_size();
            let display_offset = grid.display_offset().min(history_size);
            (cols, rows, history_size, display_offset)
        };

        // Fast zero-work path if nothing in the engine mutated since the previous snapshot.
        if !self.force_full_damage
            && !self.grid_mutated_since_snapshot
            && let Some(prev) = &self.last_snapshot
            && prev.generation == self.generation
            && self.last_dims == (cols, rows)
            && self.last_display_offset == display_offset
            && self.last_history_size == history_size
        {
            return Arc::clone(prev);
        }

        let row_gen = self.generation;
        let damaged_rows_hint: u64;

        // Pure scrollback navigation fast path: grid contents did not mutate, only `display_offset`
        // shifted by `|delta| < rows`. Shift retained `Arc<TerminalRow>`s and build only exposed rows.
        let scroll_delta = display_offset as isize - self.last_display_offset as isize;
        let can_scroll_shift = !self.force_full_damage
            && !self.grid_mutated_since_snapshot
            && self.cached_rows.len() == rows
            && self.last_dims == (cols, rows)
            && self.last_history_size == history_size
            && scroll_delta != 0
            && scroll_delta.unsigned_abs() < rows;

        let shared_rows: Arc<[Arc<TerminalRow>]> = if can_scroll_shift {
            let grid = self.term.grid();
            let shift = scroll_delta.unsigned_abs();
            if scroll_delta > 0 {
                // Scrolled UP into older history: existing rows shift downward by `shift`,
                // exposing `0..shift` at the top of the viewport.
                self.cached_rows.rotate_right(shift);
                for (row_idx, slot) in self.cached_rows.iter_mut().enumerate().take(shift) {
                    let line = Line(row_idx as i32 - display_offset as i32);
                    *slot = build_terminal_row(&grid[line], cols, row_gen);
                }
            } else {
                // Scrolled DOWN toward live bottom: existing rows shift upward by `shift`,
                // exposing `(rows - shift)..rows` at the bottom of the viewport.
                self.cached_rows.rotate_left(shift);
                for (row_idx, slot) in self
                    .cached_rows
                    .iter_mut()
                    .enumerate()
                    .take(rows)
                    .skip(rows - shift)
                {
                    let line = Line(row_idx as i32 - display_offset as i32);
                    *slot = build_terminal_row(&grid[line], cols, row_gen);
                }
            }
            // All viewport row indices shifted; downstream canvas matches retained rows via `content_hash` LRU.
            damaged_rows_hint = u64::MAX;
            Arc::from(self.cached_rows.as_slice())
        } else {
            let mut full_rebuild = self.force_full_damage
                || self.cached_rows.len() != rows
                || self.last_dims != (cols, rows)
                || self.last_display_offset != display_offset
                || (display_offset > 0 && self.last_history_size != history_size);

            // Stack bitset covering up to 512 viewport rows with zero heap allocation.
            let mut damaged_bits = [0u64; 8];
            let mut overflow_damaged: Vec<usize> = Vec::new();
            let mut any_damaged = false;

            if !full_rebuild {
                match self.term.damage() {
                    TermDamage::Full => {
                        full_rebuild = true;
                    }
                    TermDamage::Partial(iter) => {
                        for bounds in iter {
                            let r = bounds.line;
                            if r < rows {
                                any_damaged = true;
                                if r < 512 {
                                    damaged_bits[r >> 6] |= 1u64 << (r & 63);
                                } else {
                                    overflow_damaged.push(r);
                                }
                            }
                        }
                    }
                }
            }

            if full_rebuild {
                let grid = self.term.grid();
                self.cached_rows.clear();
                self.cached_rows.reserve(rows);
                for row_idx in 0..rows {
                    let line = Line(row_idx as i32 - display_offset as i32);
                    self.cached_rows
                        .push(build_terminal_row(&grid[line], cols, row_gen));
                }
                damaged_rows_hint = u64::MAX;
                Arc::from(self.cached_rows.as_slice())
            } else if any_damaged {
                let grid = self.term.grid();
                for (word_idx, &word) in damaged_bits.iter().enumerate() {
                    let mut w = word;
                    while w != 0 {
                        let bit = w.trailing_zeros() as usize;
                        let row_idx = (word_idx << 6) + bit;
                        if row_idx < rows {
                            let line = Line(row_idx as i32 - display_offset as i32);
                            self.cached_rows[row_idx] =
                                build_terminal_row(&grid[line], cols, row_gen);
                        }
                        w &= w - 1;
                    }
                }
                for row_idx in overflow_damaged {
                    if row_idx < rows {
                        let line = Line(row_idx as i32 - display_offset as i32);
                        self.cached_rows[row_idx] =
                            build_terminal_row(&grid[line], cols, row_gen);
                    }
                }
                let has_high_rows = damaged_bits[1..].iter().any(|&w| w != 0) || rows > 64;
                damaged_rows_hint = if has_high_rows {
                    u64::MAX
                } else {
                    damaged_bits[0]
                };
                Arc::from(self.cached_rows.as_slice())
            } else {
                damaged_rows_hint = 0;
                if let Some(prev) = &self.last_snapshot
                    && prev.rows.len() == rows
                {
                    Arc::clone(&prev.rows)
                } else {
                    Arc::from(self.cached_rows.as_slice())
                }
            }
        };

        // Always advance `Term::damage()` before `reset_damage()` so `alacritty_terminal`'s
        // internal `last_cursor` stays synchronized even after full rebuilds or scroll shifts.
        let _ = self.term.damage();
        self.term.reset_damage();
        self.force_full_damage = false;
        self.grid_mutated_since_snapshot = false;
        self.last_dims = (cols, rows);
        self.last_display_offset = display_offset;
        self.last_history_size = history_size;

        let renderable = self.term.renderable_content();
        let mode = convert_mode(renderable.mode);
        let in_vi_mode = renderable.mode.contains(TermMode::VI);

        let raw_cursor = renderable.cursor;
        let shape = convert_cursor_shape(raw_cursor.shape);
        let (cursor_col, cursor_row, cursor_visible) =
            match point_to_viewport(display_offset, raw_cursor.point) {
                Some(vp) if vp.line < rows && (display_offset == 0 || in_vi_mode) => {
                    let visible = shape != CursorShape::Hidden
                        && (renderable.mode.contains(TermMode::SHOW_CURSOR) || in_vi_mode);
                    (vp.column.0.min(cols.saturating_sub(1)), vp.line, visible)
                }
                _ => (
                    raw_cursor.point.column.0.min(cols.saturating_sub(1)),
                    rows.saturating_sub(1),
                    false,
                ),
            };

        let selection = renderable.selection.map(|range| TerminalSelection {
            start: SelectionPoint {
                line: range.start.line.0,
                col: range.start.column.0,
            },
            end: SelectionPoint {
                line: range.end.line.0,
                col: range.end.column.0,
            },
            block: range.is_block,
        });

        let snapshot_size = TerminalSize::with_cell_px(
            cols.min(u16::MAX as usize) as u16,
            rows.min(u16::MAX as usize) as u16,
            self.size.cell_width_px,
            self.size.cell_height_px,
        );

        let snap = Arc::new(TerminalSnapshot {
            size: snapshot_size,
            rows: shared_rows,
            cursor: CursorState {
                col: cursor_col,
                row: cursor_row,
                shape,
                visible: cursor_visible,
            },
            display_offset,
            history_size,
            selection,
            mode,
            title: self.title.clone(),
            generation: self.generation,
            damaged_rows_hint,
        });
        self.last_snapshot = Some(Arc::clone(&snap));
        snap
    }

    /// Ergonomic alias for [`Self::sync_snapshot`].
    #[inline]
    pub fn snapshot(&mut self) -> Arc<TerminalSnapshot> {
        self.sync_snapshot()
    }
}
