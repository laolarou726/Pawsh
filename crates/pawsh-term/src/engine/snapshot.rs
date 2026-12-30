//! Damage-tracked incremental [`TerminalSnapshot`] builder backed by `alacritty_terminal::Term::damage()`.
//!
//! Only damaged viewport rows are rebuilt into 16B `Copy` [`CompactCell`] rows; untouched rows
//! reuse their existing `Arc<TerminalRow>` pointers verbatim (preserving `generation` and
//! `content_hash` so downstream GPU canvas shaping skips undamaged rows in O(1)).
//! Pure scrollback navigation also shifts existing `Arc<TerminalRow>`s in place and builds
//! only newly exposed rows.

use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::{TermDamage, TermMode, point_to_viewport};
use pawsh_core::{
    CommandBlock, CommandBlockId, CommandBlockState, CommandBlockVisualSpan, CursorShape,
    CursorState, SelectionPoint, TerminalModeFlags, TerminalRow, TerminalSelection, TerminalSize,
    TerminalSnapshot, empty_prompt_marks, empty_visible_blocks,
};

use super::TerminalEngine;
use super::convert::{
    build_collapsed_summary_row, build_terminal_row, convert_cursor_shape,
    convert_mode_with_protocols,
};
use super::osc133::format_duration_compact;

/// Maximum UTF-8 characters stored in [`CommandBlockVisualSpan::command_preview`].
const MAX_COMMAND_PREVIEW_CHARS: usize = 96;

#[derive(Clone, Copy, Debug)]
enum ProjectedRowSource {
    Physical(u64),
    CollapsedSummary {
        block_id: CommandBlockId,
        out_start: u64,
        out_end: u64,
    },
    BlankPadding,
}

impl ProjectedRowSource {
    #[inline]
    fn abs_range(self) -> Option<(u64, u64)> {
        match self {
            Self::Physical(line) => Some((line, line)),
            Self::CollapsedSummary {
                out_start, out_end, ..
            } => Some((out_start, out_end)),
            Self::BlankPadding => None,
        }
    }
}

impl TerminalEngine {
    #[inline]
    fn row_timestamp_for_line(&self, line: Line, in_alt_screen: bool) -> u64 {
        if in_alt_screen {
            0
        } else {
            self.line_timestamps.get(self.abs_tracker.line_to_abs(line))
        }
    }

    /// Synchronizes only damaged viewport rows from `alacritty_terminal::Term::damage()`
    /// and returns an immutable, row-shared `Arc<TerminalSnapshot>`.
    ///
    /// When no visible OSC 133 command block is collapsed (or in the alternate screen), this
    /// preserves the zero-overhead damage-tracked incremental row cache and pure scroll-shift
    /// fast paths verbatim. When one or more blocks are collapsed, it projects synthetic
    /// summary rows over collapsed output ranges without mutating `alacritty_terminal::Grid`.
    pub fn sync_snapshot(&mut self) -> Arc<TerminalSnapshot> {
        // DEC Mode 2026 synchronized output: flush if the safety timeout expired, otherwise
        // hold/freeze the pre-BSU snapshot so high-refresh TUIs never render torn frames.
        if self.is_sync_update_active() {
            let _ = self.flush_expired_sync_update(Instant::now());
            if self.is_sync_update_active()
                && let Some(prev) = &self.last_snapshot
            {
                return Arc::clone(prev);
            }
        }

        let in_alt_screen = self.term.mode().contains(TermMode::ALT_SCREEN);
        let (cols, rows, history_size, display_offset) = {
            let grid = self.term.grid();
            let cols = grid.columns();
            let rows = grid.screen_lines();
            let (history_size, display_offset) = if in_alt_screen {
                (0, 0)
            } else {
                let hist = grid.history_size();
                (hist, grid.display_offset().min(hist))
            };
            (cols, rows, history_size, display_offset)
        };

        let in_vi_mode = self.term.mode().contains(TermMode::VI);
        let has_collapsed = !in_alt_screen && !in_vi_mode && self.blocks.collapsed_count() > 0;
        let abs_top_line = self
            .abs_tracker
            .abs_line_zero
            .saturating_sub(display_offset as u64);

        let graphics_rev = self.graphics.revision();

        // Fast zero-work path if nothing in the engine mutated since the previous snapshot.
        if !self.force_full_damage
            && !self.grid_mutated_since_snapshot
            && self.last_was_collapsed == has_collapsed
            && self.last_graphics_revision == graphics_rev
            && let Some(prev) = &self.last_snapshot
            && prev.generation == self.generation
            && prev.abs_top_line == abs_top_line
            && self.last_dims == (cols, rows)
            && self.last_display_offset == display_offset
            && self.last_history_size == history_size
        {
            return Arc::clone(prev);
        }

        if self.last_was_collapsed != has_collapsed {
            self.force_full_damage = true;
        }

        let row_gen = self.generation;
        let cwd = self.blocks.cwd_arc();

        if has_collapsed {
            return self.sync_collapsed_snapshot(
                cols,
                rows,
                history_size,
                display_offset,
                row_gen,
                cwd,
            );
        }

        let damaged_rows_hint: u64;

        // Pure scrollback navigation fast path: grid contents did not mutate, only `display_offset`
        // shifted by `|delta| < rows`. Shift retained `Arc<TerminalRow>`s and build only exposed rows.
        let scroll_delta = display_offset.cast_signed() - self.last_display_offset.cast_signed();
        let can_scroll_shift = !self.force_full_damage
            && !self.grid_mutated_since_snapshot
            && self.cached_rows.len() == rows
            && self.last_dims == (cols, rows)
            && self.last_history_size == history_size
            && scroll_delta != 0
            && scroll_delta.unsigned_abs() < rows;

        // Live scroll-up fast path: primary screen at live bottom (`display_offset == 0`) with full
        // scroll region (no DECSTBM / clear / scroll_down / alt-screen swap) scrolled up by
        // `0 < abs_delta < rows`. Rotate retained `Arc<TerminalRow>`s and rebuild ONLY rows at or
        // below `min(min_dirty_abs_line - abs_top_line, rows - abs_delta)`.
        let live_scroll_plan: Option<(usize, usize)> = if !can_scroll_shift
            && !self.force_full_damage
            && !in_alt_screen
            && !self.abs_tracker.live_scroll_invalidated
            && display_offset == 0
            && self.last_display_offset == 0
            && self.cached_rows.len() == rows
            && self.last_dims == (cols, rows)
            && let Some(prev) = &self.last_snapshot
            && let Some(delta_u64) = abs_top_line.checked_sub(prev.abs_top_line)
            && delta_u64 > 0
            && let Ok(shift) = usize::try_from(delta_u64)
            && shift < rows
        {
            let first_dirty_row = usize::try_from(
                self.abs_tracker
                    .min_dirty_abs_line
                    .saturating_sub(abs_top_line),
            )
            .unwrap_or(usize::MAX)
            .min(rows);
            let rebuild_from = first_dirty_row.min(rows - shift);
            (rebuild_from > 0).then_some((shift, rebuild_from))
        } else {
            None
        };

        // Exact row-permutation & dirty-row remap fast path for `display_offset == 0` viewports
        // (especially alternate-screen TUI scrolling via `DECSTBM`, `scroll_up`, `scroll_down`,
        // `reverse_index`, `insert_blank_lines`, and `delete_lines`, where `alacritty_terminal`
        // reports `TermDamage::Full`). Reuses retained `Arc<TerminalRow>` pointers verbatim for
        // shifted and untouched rows and calls `build_terminal_row` ONLY for mutated/newly-exposed
        // rows!
        let can_viewport_remap = !can_scroll_shift
            && live_scroll_plan.is_none()
            && !self.force_full_damage
            && display_offset == 0
            && self.last_display_offset == 0
            && self.cached_rows.len() == rows
            && self.last_dims == (cols, rows)
            && self.abs_tracker.viewport.is_valid_for(rows)
            && (self.abs_tracker.viewport.any_shifted
                || matches!(self.term.damage(), TermDamage::Full));

        let display_offset_i32 = super::usize_to_i32_sat(display_offset);
        let shared_rows: Arc<[Arc<TerminalRow>]> = if can_scroll_shift {
            let grid = self.term.grid();
            let shift = scroll_delta.unsigned_abs();
            if scroll_delta > 0 {
                // Scrolled UP into older history: existing rows shift downward by `shift`,
                // exposing `0..shift` at the top of the viewport.
                self.cached_rows.rotate_right(shift);
                for (row_idx, slot) in self.cached_rows.iter_mut().enumerate().take(shift) {
                    let line = Line(super::usize_to_i32_sat(row_idx) - display_offset_i32);
                    let ts = if in_alt_screen {
                        0
                    } else {
                        self.line_timestamps.get(self.abs_tracker.line_to_abs(line))
                    };
                    *slot = build_terminal_row(&grid[line], cols, row_gen, ts);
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
                    let line = Line(super::usize_to_i32_sat(row_idx) - display_offset_i32);
                    let ts = if in_alt_screen {
                        0
                    } else {
                        self.line_timestamps.get(self.abs_tracker.line_to_abs(line))
                    };
                    *slot = build_terminal_row(&grid[line], cols, row_gen, ts);
                }
            }
            // All viewport row indices shifted; downstream canvas matches retained rows via `content_hash` LRU.
            damaged_rows_hint = u64::MAX;
            Arc::from(self.cached_rows.as_slice())
        } else if let Some((shift, rebuild_from)) = live_scroll_plan {
            let grid = self.term.grid();
            self.cached_rows.rotate_left(shift);
            for (row_idx, slot) in self
                .cached_rows
                .iter_mut()
                .enumerate()
                .take(rows)
                .skip(rebuild_from)
            {
                let line = Line(super::usize_to_i32_sat(row_idx));
                let ts = self.line_timestamps.get(self.abs_tracker.line_to_abs(line));
                *slot = build_terminal_row(&grid[line], cols, row_gen, ts);
            }
            // All viewport row indices shifted up by `shift`; downstream canvas hits retained rows via `content_hash` LRU.
            damaged_rows_hint = u64::MAX;
            Arc::from(self.cached_rows.as_slice())
        } else if can_viewport_remap {
            let grid = self.term.grid();
            let any_shifted = self.abs_tracker.viewport.any_shifted;
            let mut next_rows: Vec<Arc<TerminalRow>> = Vec::with_capacity(rows);
            let mut rebuilt_mask: u64 = 0;
            let mut rebuilt_high = false;

            for row_idx in 0..rows {
                let origin = self.abs_tracker.viewport.row_origin[row_idx];
                if origin != super::osc133::DIRTY_VIEWPORT_ROW
                    && let Some(prev_row) = self.cached_rows.get(usize::from(origin))
                {
                    if in_alt_screen {
                        next_rows.push(Arc::clone(prev_row));
                    } else {
                        let line = Line(super::usize_to_i32_sat(row_idx));
                        let expected_ts =
                            self.line_timestamps.get(self.abs_tracker.line_to_abs(line));
                        if prev_row.timestamp_unix_ms == expected_ts {
                            next_rows.push(Arc::clone(prev_row));
                        } else {
                            let mut updated = (**prev_row).clone();
                            updated.generation = row_gen;
                            updated.timestamp_unix_ms = expected_ts;
                            next_rows.push(Arc::new(updated));
                            if row_idx < 64 {
                                rebuilt_mask |= 1u64 << row_idx;
                            } else {
                                rebuilt_high = true;
                            }
                        }
                    }
                } else {
                    let line = Line(super::usize_to_i32_sat(row_idx));
                    let ts = if in_alt_screen {
                        0
                    } else {
                        self.line_timestamps.get(self.abs_tracker.line_to_abs(line))
                    };
                    next_rows.push(build_terminal_row(&grid[line], cols, row_gen, ts));
                    if row_idx < 64 {
                        rebuilt_mask |= 1u64 << row_idx;
                    } else {
                        rebuilt_high = true;
                    }
                }
            }

            self.cached_rows = next_rows;
            damaged_rows_hint = if any_shifted || rebuilt_high {
                u64::MAX
            } else {
                rebuilt_mask
            };
            Arc::from(self.cached_rows.as_slice())
        } else {
            let mut full_rebuild = self.force_full_damage
                || self.cached_rows.len() != rows
                || self.last_dims != (cols, rows)
                || self.last_display_offset != display_offset
                || (display_offset > 0 && self.last_history_size != history_size)
                || self
                    .last_snapshot
                    .as_ref()
                    .is_some_and(|prev| prev.abs_top_line != abs_top_line);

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
                        // Union any cell-mutating rows tracked by `ViewportScrollTracker` that
                        // `alacritty_terminal`'s partial damage omits (e.g. clearing
                        // `LEADING_WIDE_CHAR_SPACER` on `line - 1`, combining marks, `put_tab`).
                        if display_offset == 0 && self.abs_tracker.viewport.is_valid_for(rows) {
                            for (r, &origin) in
                                self.abs_tracker.viewport.row_origin.iter().enumerate()
                            {
                                if origin == super::osc133::DIRTY_VIEWPORT_ROW {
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
            }

            if full_rebuild {
                let grid = self.term.grid();
                self.cached_rows.clear();
                self.cached_rows.reserve(rows);
                for row_idx in 0..rows {
                    let line = Line(super::usize_to_i32_sat(row_idx) - display_offset_i32);
                    let ts = if in_alt_screen {
                        0
                    } else {
                        self.line_timestamps.get(self.abs_tracker.line_to_abs(line))
                    };
                    self.cached_rows
                        .push(build_terminal_row(&grid[line], cols, row_gen, ts));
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
                            let line = Line(super::usize_to_i32_sat(row_idx) - display_offset_i32);
                            let ts = if in_alt_screen {
                                0
                            } else {
                                self.line_timestamps.get(self.abs_tracker.line_to_abs(line))
                            };
                            self.cached_rows[row_idx] =
                                build_terminal_row(&grid[line], cols, row_gen, ts);
                        }
                        w &= w - 1;
                    }
                }
                for &row_idx in &overflow_damaged {
                    if row_idx < rows {
                        let line = Line(super::usize_to_i32_sat(row_idx) - display_offset_i32);
                        let ts = if in_alt_screen {
                            0
                        } else {
                            self.line_timestamps.get(self.abs_tracker.line_to_abs(line))
                        };
                        self.cached_rows[row_idx] =
                            build_terminal_row(&grid[line], cols, row_gen, ts);
                    }
                }
                if !in_alt_screen {
                    for (row_idx, slot) in self.cached_rows.iter_mut().enumerate().take(rows) {
                        let line = Line(super::usize_to_i32_sat(row_idx) - display_offset_i32);
                        let expected_ts =
                            self.line_timestamps.get(self.abs_tracker.line_to_abs(line));
                        if slot.timestamp_unix_ms != expected_ts {
                            let mut updated = (**slot).clone();
                            updated.generation = row_gen;
                            updated.timestamp_unix_ms = expected_ts;
                            *slot = Arc::new(updated);
                        }
                    }
                }
                let has_high_rows =
                    damaged_bits[1..].iter().any(|&w| w != 0) || !overflow_damaged.is_empty();
                damaged_rows_hint = if has_high_rows {
                    u64::MAX
                } else {
                    damaged_bits[0]
                };
                Arc::from(self.cached_rows.as_slice())
            } else {
                let mut ts_patched = false;
                if !in_alt_screen {
                    for (row_idx, slot) in self.cached_rows.iter_mut().enumerate().take(rows) {
                        let line = Line(super::usize_to_i32_sat(row_idx) - display_offset_i32);
                        let expected_ts =
                            self.line_timestamps.get(self.abs_tracker.line_to_abs(line));
                        if slot.timestamp_unix_ms != expected_ts {
                            let mut updated = (**slot).clone();
                            updated.generation = row_gen;
                            updated.timestamp_unix_ms = expected_ts;
                            *slot = Arc::new(updated);
                            ts_patched = true;
                        }
                    }
                }
                damaged_rows_hint = 0;
                if !ts_patched
                    && let Some(prev) = &self.last_snapshot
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
        self.last_was_collapsed = false;
        self.last_dims = (cols, rows);
        self.last_display_offset = display_offset;
        self.last_history_size = history_size;

        let kitty_flags = self.kitty_keyboard_flags();
        let mok_mode = self.modify_other_keys_mode();
        let sync_active = self.is_sync_update_active();
        let has_inline_graphics = self.graphics.has_active_placements();
        self.last_graphics_revision = self.graphics.revision();
        let renderable = self.term.renderable_content();
        let mut mode =
            convert_mode_with_protocols(renderable.mode, kitty_flags, mok_mode, sync_active);
        if self.extra_mouse_modes.sgr_pixel {
            mode.insert(TerminalModeFlags::SGR_PIXEL_MOUSE);
        }
        if has_inline_graphics {
            mode.insert(TerminalModeFlags::HAS_INLINE_GRAPHICS);
        }
        let in_vi_mode = renderable.mode.contains(TermMode::VI);

        let raw_cursor = renderable.cursor;
        let shape = convert_cursor_shape(raw_cursor.shape);
        let cursor_abs_line = self.abs_tracker.line_to_abs(raw_cursor.point.line);
        self.abs_tracker
            .reset_live_scroll_tracking(cursor_abs_line, rows);
        if display_offset == 0 {
            self.abs_tracker.viewport.reset(rows);
        } else {
            self.abs_tracker.viewport.invalidate();
        }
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

        let visible_blocks = if in_alt_screen || self.blocks.blocks().is_empty() {
            empty_visible_blocks()
        } else {
            collect_uncollapsed_visible_blocks(
                self.blocks.blocks(),
                abs_top_line,
                rows,
                cursor_abs_line,
            )
        };
        let prompt_marks = if in_alt_screen || !self.blocks.has_osc133() {
            empty_prompt_marks()
        } else {
            self.blocks.prompt_marks_arc()
        };

        let snapshot_size = TerminalSize::with_cell_px(
            super::usize_to_u16_sat(cols),
            super::usize_to_u16_sat(rows),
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
            abs_top_line,
            cwd,
            visible_blocks,
            prompt_marks,
        });
        self.last_snapshot = Some(Arc::clone(&snap));
        snap
    }

    /// Projects a viewport snapshot when one or more OSC 133 command blocks are collapsed,
    /// replacing each collapsed block's output range `[out_start..=out_end]` with one
    /// synthetic summary row without mutating `alacritty_terminal::Grid`.
    #[inline(never)]
    fn sync_collapsed_snapshot(
        &mut self,
        cols: usize,
        rows: usize,
        history_size: usize,
        display_offset: usize,
        row_gen: u64,
        cwd: Option<Arc<str>>,
    ) -> Arc<TerminalSnapshot> {
        let _ = self.term.damage();
        self.term.reset_damage();
        self.force_full_damage = false;
        self.grid_mutated_since_snapshot = false;
        self.last_was_collapsed = true;
        self.last_dims = (cols, rows);
        self.last_display_offset = display_offset;
        self.last_history_size = history_size;

        let cursor_point = self.term.grid().cursor.point;
        let cursor_abs_line = self.abs_tracker.line_to_abs(cursor_point.line);
        self.abs_tracker.live_scroll_invalidated = true;
        self.abs_tracker.viewport.invalidate();
        let oldest_retained = self.abs_tracker.oldest_retained_abs_line(history_size);
        let bottom_physical = self
            .abs_tracker
            .abs_line_zero
            .saturating_add(rows.saturating_sub(1) as u64);

        // Collect actively collapsible `(block_idx, clamped_start, clamped_end)` ranges in ascending order.
        let blocks = self.blocks.blocks();
        let mut collapsed_ranges: Vec<(usize, u64, u64)> =
            Vec::with_capacity(self.blocks.collapsed_count());
        let mut hidden_savings: u64 = 0;

        for (idx, block) in blocks.iter().enumerate() {
            let Some((raw_start, raw_end)) = collapsed_output_range(block, cursor_abs_line) else {
                continue;
            };
            if raw_end < oldest_retained || raw_start > bottom_physical {
                continue;
            }
            let clamped_start = raw_start.max(oldest_retained);
            let clamped_end = raw_end.min(bottom_physical);
            if clamped_end >= clamped_start {
                hidden_savings = hidden_savings.saturating_add(clamped_end - clamped_start);
                collapsed_ranges.push((idx, clamped_start, clamped_end));
            }
        }

        let total_physical = bottom_physical
            .saturating_sub(oldest_retained)
            .saturating_add(1);
        let total_virtual = total_physical.saturating_sub(hidden_savings);
        let max_virtual_offset = total_virtual.saturating_sub(rows as u64);
        let effective_skip = (display_offset as u64).min(max_virtual_offset);

        // Walk backwards from `bottom_physical` down to `oldest_retained`, collapsing each
        // `[out_start..=out_end]` range into a single synthetic summary row.
        let mut rev_rows: Vec<Arc<TerminalRow>> = Vec::with_capacity(rows);
        let mut rev_sources: Vec<ProjectedRowSource> = Vec::with_capacity(rows);

        {
            let grid = self.term.grid();
            let min_grid_line = -super::usize_to_i32_sat(history_size);
            let max_grid_line = super::usize_to_i32_sat(rows) - 1;
            let mut c_cursor = collapsed_ranges.len();
            let mut skipped: u64 = 0;
            let mut phys = bottom_physical;

            loop {
                while c_cursor > 0 && collapsed_ranges[c_cursor - 1].1 > phys {
                    c_cursor -= 1;
                }

                let matched_collapsed = if c_cursor > 0 {
                    let (b_idx, c_start, c_end) = collapsed_ranges[c_cursor - 1];
                    if phys >= c_start && phys <= c_end {
                        Some((b_idx, c_start, c_end))
                    } else {
                        None
                    }
                } else {
                    None
                };

                if let Some((b_idx, c_start, c_end)) = matched_collapsed {
                    if skipped < effective_skip {
                        skipped += 1;
                    } else {
                        let block = &blocks[b_idx];
                        let hidden_lines = c_end.saturating_sub(c_start).saturating_add(1);
                        let summary_text = format_collapsed_summary(block, hidden_lines);
                        let exit_code = match block.state {
                            CommandBlockState::Finished { exit_code } => exit_code,
                            _ => None,
                        };
                        rev_rows.push(build_collapsed_summary_row(
                            &summary_text,
                            cols,
                            row_gen,
                            exit_code,
                        ));
                        rev_sources.push(ProjectedRowSource::CollapsedSummary {
                            block_id: block.id,
                            out_start: c_start,
                            out_end: c_end,
                        });
                        if rev_rows.len() >= rows {
                            break;
                        }
                    }

                    c_cursor -= 1;
                    if c_start <= oldest_retained {
                        break;
                    }
                    phys = c_start - 1;
                } else {
                    if skipped < effective_skip {
                        skipped += 1;
                    } else {
                        let row_arc = match self.abs_tracker.abs_to_line(phys) {
                            Some(line) if line.0 >= min_grid_line && line.0 <= max_grid_line => {
                                let ts = self.line_timestamps.get(phys);
                                build_terminal_row(&grid[line], cols, row_gen, ts)
                            }
                            _ => Arc::new(TerminalRow::blank(cols, row_gen)),
                        };
                        rev_rows.push(row_arc);
                        rev_sources.push(ProjectedRowSource::Physical(phys));
                        if rev_rows.len() >= rows {
                            break;
                        }
                    }

                    if phys <= oldest_retained {
                        break;
                    }
                    phys -= 1;
                }
            }
        }

        rev_rows.reverse();
        rev_sources.reverse();

        if rev_rows.len() < rows {
            let blank = Arc::new(TerminalRow::blank(cols, row_gen));
            while rev_rows.len() < rows {
                rev_rows.push(Arc::clone(&blank));
                rev_sources.push(ProjectedRowSource::BlankPadding);
            }
        }

        let abs_top_line = rev_sources
            .first()
            .and_then(|s| s.abs_range().map(|(start, _)| start))
            .unwrap_or(self.abs_tracker.abs_line_zero);

        let visible_blocks =
            collect_projected_visible_blocks(blocks, &rev_sources, cursor_abs_line);

        let kitty_flags = self.kitty_keyboard_flags();
        let mok_mode = self.modify_other_keys_mode();
        let sync_active = self.is_sync_update_active();
        let has_inline_graphics = self.graphics.has_active_placements();
        self.last_graphics_revision = self.graphics.revision();
        let renderable = self.term.renderable_content();
        let mut mode =
            convert_mode_with_protocols(renderable.mode, kitty_flags, mok_mode, sync_active);
        if self.extra_mouse_modes.sgr_pixel {
            mode.insert(TerminalModeFlags::SGR_PIXEL_MOUSE);
        }
        if has_inline_graphics {
            mode.insert(TerminalModeFlags::HAS_INLINE_GRAPHICS);
        }
        let in_vi_mode = renderable.mode.contains(TermMode::VI);
        let raw_cursor = renderable.cursor;
        let shape = convert_cursor_shape(raw_cursor.shape);

        let (cursor_col, cursor_row, cursor_visible) = if display_offset == 0 || in_vi_mode {
            let mut found = None;
            for (vp_row, src) in rev_sources.iter().enumerate() {
                match *src {
                    ProjectedRowSource::Physical(line) if line == cursor_abs_line => {
                        let visible = shape != CursorShape::Hidden
                            && (renderable.mode.contains(TermMode::SHOW_CURSOR) || in_vi_mode);
                        found = Some((
                            raw_cursor.point.column.0.min(cols.saturating_sub(1)),
                            vp_row,
                            visible,
                        ));
                        break;
                    }
                    ProjectedRowSource::CollapsedSummary {
                        out_start, out_end, ..
                    } if cursor_abs_line >= out_start && cursor_abs_line <= out_end => {
                        found = Some((
                            raw_cursor.point.column.0.min(cols.saturating_sub(1)),
                            vp_row,
                            false,
                        ));
                        break;
                    }
                    _ => {}
                }
            }
            found.unwrap_or_else(|| {
                (
                    raw_cursor.point.column.0.min(cols.saturating_sub(1)),
                    rows.saturating_sub(1),
                    false,
                )
            })
        } else {
            (
                raw_cursor.point.column.0.min(cols.saturating_sub(1)),
                rows.saturating_sub(1),
                false,
            )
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
            super::usize_to_u16_sat(cols),
            super::usize_to_u16_sat(rows),
            self.size.cell_width_px,
            self.size.cell_height_px,
        );

        let shared_rows: Arc<[Arc<TerminalRow>]> = Arc::from(rev_rows);
        let prompt_marks = if self.blocks.has_osc133() {
            self.blocks.prompt_marks_arc()
        } else {
            empty_prompt_marks()
        };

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
            damaged_rows_hint: u64::MAX,
            abs_top_line,
            cwd,
            visible_blocks,
            prompt_marks,
        });
        self.last_snapshot = Some(Arc::clone(&snap));
        snap
    }

    /// Ergonomic alias for [`Self::sync_snapshot`].
    #[inline]
    pub fn snapshot(&mut self) -> Arc<TerminalSnapshot> {
        self.sync_snapshot()
    }

    /// Returns the single scrollback row immediately above `rows[0]` for sub-pixel smooth
    /// scrolling overscan.
    ///
    /// Returns `None` in the alternate screen, when any OSC 133 command block is collapsed,
    /// or when `display_offset >= history_size` (already pinned at the oldest history line).
    pub fn overscan_top_row(&self) -> Option<Arc<TerminalRow>> {
        if self.term.mode().contains(TermMode::ALT_SCREEN)
            || (!self.term.mode().contains(TermMode::VI) && self.blocks.collapsed_count() > 0)
        {
            return None;
        }
        let grid = self.term.grid();
        let history_size = grid.history_size();
        let display_offset = grid.display_offset().min(history_size);
        if display_offset >= history_size {
            return None;
        }
        let line = Line(-super::usize_to_i32_sat(display_offset) - 1);
        let ts = self.row_timestamp_for_line(line, false);
        Some(build_terminal_row(
            &grid[line],
            grid.columns(),
            self.generation,
            ts,
        ))
    }
}

#[inline]
fn block_effective_end_abs_line(block: &CommandBlock, cursor_abs_line: u64) -> u64 {
    let start = block
        .prompt_start_abs_line
        .min(block.command_start_abs_line);
    match block.end_abs_line {
        Some(end) => end.max(start),
        None => cursor_abs_line
            .max(
                block
                    .output_start_abs_line
                    .unwrap_or(block.command_start_abs_line),
            )
            .max(start),
    }
}

#[inline]
fn collapsed_output_range(block: &CommandBlock, cursor_abs_line: u64) -> Option<(u64, u64)> {
    if !block.collapsed {
        return None;
    }
    let out_start = block.output_start_abs_line?;
    let out_end = match block.end_abs_line {
        Some(end) => end,
        None => {
            if cursor_abs_line > out_start {
                cursor_abs_line - 1
            } else {
                return None;
            }
        }
    };
    if out_end >= out_start {
        Some((out_start, out_end))
    } else {
        None
    }
}

fn format_collapsed_summary(block: &CommandBlock, hidden_lines: u64) -> String {
    let noun = if hidden_lines == 1 { "line" } else { "lines" };
    let mut s = format!("▶ {hidden_lines} {noun} collapsed");
    if let CommandBlockState::Finished {
        exit_code: Some(code),
    } = block.state
    {
        use std::fmt::Write;
        if code <= -0x1_0000 {
            let _ = write!(s, " · exit 0x{:08X}", code.cast_unsigned());
        } else {
            let _ = write!(s, " · exit {code}");
        }
    }
    if let Some(ms) = block.duration_ms {
        s.push_str(" · ");
        s.push_str(&format_duration_compact(ms));
    }
    s
}

fn truncate_preview(cmd: &str) -> Arc<str> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return Arc::from("");
    }
    let single_line = trimmed.lines().next().unwrap_or(trimmed);
    if single_line.chars().count() <= MAX_COMMAND_PREVIEW_CHARS {
        Arc::from(single_line)
    } else {
        let mut preview: String = single_line
            .chars()
            .take(MAX_COMMAND_PREVIEW_CHARS.saturating_sub(1))
            .collect();
        preview.push('…');
        Arc::from(preview)
    }
}

fn collect_uncollapsed_visible_blocks(
    blocks: &[CommandBlock],
    abs_top_line: u64,
    rows: usize,
    cursor_abs_line: u64,
) -> Arc<[CommandBlockVisualSpan]> {
    if blocks.is_empty() || rows == 0 {
        return empty_visible_blocks();
    }
    let abs_bottom_excl = abs_top_line.saturating_add(rows as u64);
    let first_idx =
        blocks.partition_point(|b| block_effective_end_abs_line(b, cursor_abs_line) < abs_top_line);
    if first_idx >= blocks.len() {
        return empty_visible_blocks();
    }

    let mut spans = Vec::new();
    for block in &blocks[first_idx..] {
        let b_start = block
            .prompt_start_abs_line
            .min(block.command_start_abs_line);
        if b_start >= abs_bottom_excl {
            break;
        }
        let b_end = block_effective_end_abs_line(block, cursor_abs_line);
        if b_end < abs_top_line {
            continue;
        }
        let clipped_top = b_start < abs_top_line;
        let header_in_overscan_top = clipped_top && b_start.saturating_add(1) == abs_top_line;
        let clipped_bottom = b_end >= abs_bottom_excl;
        let start_row = b_start.max(abs_top_line).saturating_sub(abs_top_line);
        let end_row = b_end
            .min(abs_bottom_excl.saturating_sub(1))
            .saturating_sub(abs_top_line);
        spans.push(CommandBlockVisualSpan {
            id: block.id,
            start_row: u16::try_from(start_row).unwrap_or(u16::MAX),
            end_row: u16::try_from(end_row).unwrap_or(u16::MAX),
            clipped_top,
            header_in_overscan_top,
            clipped_bottom,
            state: block.state,
            duration_ms: block.duration_ms,
            started_at_unix_ms: block.started_at_unix_ms,
            collapsed: false,
            hidden_lines: 0,
            command_preview: truncate_preview(&block.command_text),
        });
    }

    if spans.is_empty() {
        empty_visible_blocks()
    } else {
        Arc::from(spans)
    }
}

fn collect_projected_visible_blocks(
    blocks: &[CommandBlock],
    sources: &[ProjectedRowSource],
    cursor_abs_line: u64,
) -> Arc<[CommandBlockVisualSpan]> {
    if blocks.is_empty() || sources.is_empty() {
        return empty_visible_blocks();
    }

    let mut min_abs = u64::MAX;
    let mut max_abs = 0u64;
    let mut has_any_abs = false;
    for src in sources {
        if let Some((s, e)) = src.abs_range() {
            min_abs = min_abs.min(s);
            max_abs = max_abs.max(e);
            has_any_abs = true;
        }
    }
    if !has_any_abs {
        return empty_visible_blocks();
    }

    let first_idx =
        blocks.partition_point(|b| block_effective_end_abs_line(b, cursor_abs_line) < min_abs);
    if first_idx >= blocks.len() {
        return empty_visible_blocks();
    }

    let mut spans = Vec::new();
    for block in &blocks[first_idx..] {
        let b_start = block
            .prompt_start_abs_line
            .min(block.command_start_abs_line);
        if b_start > max_abs {
            break;
        }
        let b_end = block_effective_end_abs_line(block, cursor_abs_line);
        if b_end < min_abs {
            continue;
        }

        let mut vis_start: Option<usize> = None;
        let mut vis_end: usize = 0;
        let mut hidden_lines: u32 = 0;
        let mut is_collapsed_summary = false;

        for (vp_row, src) in sources.iter().enumerate() {
            match *src {
                ProjectedRowSource::Physical(line) => {
                    if line >= b_start && line <= b_end {
                        if vis_start.is_none() {
                            vis_start = Some(vp_row);
                        }
                        vis_end = vp_row;
                    }
                }
                ProjectedRowSource::CollapsedSummary {
                    block_id,
                    out_start,
                    out_end,
                } => {
                    if block_id == block.id || (out_end >= b_start && out_start <= b_end) {
                        if vis_start.is_none() {
                            vis_start = Some(vp_row);
                        }
                        vis_end = vp_row;
                        if block_id == block.id {
                            is_collapsed_summary = true;
                            hidden_lines =
                                u32::try_from(out_end.saturating_sub(out_start).saturating_add(1))
                                    .unwrap_or(u32::MAX);
                        }
                    }
                }
                ProjectedRowSource::BlankPadding => {}
            }
        }

        if let Some(start_row) = vis_start {
            spans.push(CommandBlockVisualSpan {
                id: block.id,
                start_row: super::usize_to_u16_sat(start_row),
                end_row: super::usize_to_u16_sat(vis_end),
                clipped_top: b_start < min_abs,
                header_in_overscan_top: false,
                clipped_bottom: b_end > max_abs,
                state: block.state,
                duration_ms: block.duration_ms,
                started_at_unix_ms: block.started_at_unix_ms,
                collapsed: block.collapsed && is_collapsed_summary,
                hidden_lines,
                command_preview: truncate_preview(&block.command_text),
            });
        }
    }

    if spans.is_empty() {
        empty_visible_blocks()
    } else {
        Arc::from(spans)
    }
}
