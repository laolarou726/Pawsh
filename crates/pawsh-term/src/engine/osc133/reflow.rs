//! Exact logical-line reflow remapping for OSC 133 [`CommandBlock`]s across column resizes
//! (`grow_columns`, `shrink_columns`) and resize sequences performed while inside the alternate
//! screen buffer (`?1049h`..`?1049l`).
//!
//! # Invariants (verified against `alacritty_terminal 0.26`'s `Grid::resize`)
//! - A **logical line** is a maximal contiguous run of physical grid rows connected by
//!   `Flags::WRAPLINE` on column `cols - 1`.
//! - `Grid::grow_columns(reflow = true)` preserves all logical lines from index `0` (top-anchored):
//!   every surviving logical line satisfies `new_idx == old_idx`.
//! - `Grid::shrink_columns(reflow = true)` preserves all logical lines from the bottom
//!   (bottom-anchored), only truncating oldest physical rows off the top when `max_scroll_limit`
//!   overflows: every surviving logical line satisfies
//!   `new_idx == old_idx + new_logical_count - old_logical_count`.
//! - While inside `ALT_SCREEN`, `inactive_grid` (the primary screen) is never written to — only
//!   resized with `reflow = true` — so surviving non-empty logical lines retain identical trimmed
//!   content hashes in strict order, allowing exact `O(N)` alignment upon alt-screen exit.

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use pawsh_core::{CommandBlock, CommandBlockState};

use super::term_proxy::AbsLineTracker;
use super::tracker::CommandBlockTracker;
use crate::engine::line_timestamps::LineTimestampStore;
use crate::engine::{usize_to_i32_sat, usize_to_u16_sat};

/// A maximal contiguous run of physical grid rows linked by `Flags::WRAPLINE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LogicalLineSpan {
    start_line: i32,
    end_line: i32,
}

/// Returns the number of logical cells contributed by wrapped physical row `line`
/// (excluding any `LEADING_WIDE_CHAR_SPACER` inserted on the last column before wrapping).
#[inline]
fn wrapped_row_logical_width(grid: &Grid<Cell>, line: Line, cols: usize) -> usize {
    if cols == 0 {
        return 0;
    }
    let last = &grid[line][Column(cols - 1)];
    if last.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
        cols - 1
    } else {
        cols
    }
}

/// Fast 64-bit FxHash accumulator matching `engine::convert`'s mixing constant.
#[inline]
fn fx_mix(hash: u64, value: u64) -> u64 {
    (hash.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95)
}

/// Logical-line decomposition of a terminal grid (`-history_size .. screen_lines`).
struct LogicalGridLayout {
    abs_line_zero: u64,
    history_size: usize,
    screen_lines: usize,
    cols: usize,
    min_line: i32,
    lines: Vec<LogicalLineSpan>,
    row_to_logical: Vec<usize>,
    row_cell_prefix: Vec<usize>,
}

impl LogicalGridLayout {
    fn scan(grid: &Grid<Cell>, abs_line_zero: u64) -> Self {
        let history_size = grid.history_size();
        let screen_lines = grid.screen_lines();
        let cols = grid.columns();
        let min_line = -usize_to_i32_sat(history_size);
        let max_line = usize_to_i32_sat(screen_lines).saturating_sub(1);
        let total_rows = history_size.saturating_add(screen_lines);

        let mut lines = Vec::with_capacity(total_rows);
        let mut row_to_logical = Vec::with_capacity(total_rows);
        let mut row_cell_prefix = Vec::with_capacity(total_rows);

        let mut continuing = false;
        let mut cell_prefix = 0usize;

        for raw_line in min_line..=max_line {
            if !continuing {
                lines.push(LogicalLineSpan {
                    start_line: raw_line,
                    end_line: raw_line,
                });
                cell_prefix = 0;
            } else if let Some(last) = lines.last_mut() {
                last.end_line = raw_line;
            }

            let logical_idx = lines.len().saturating_sub(1);
            row_to_logical.push(logical_idx);
            row_cell_prefix.push(cell_prefix);

            let line = Line(raw_line);
            let wrapped = cols > 0 && grid[line][Column(cols - 1)].flags.contains(Flags::WRAPLINE);
            if wrapped {
                cell_prefix =
                    cell_prefix.saturating_add(wrapped_row_logical_width(grid, line, cols));
                continuing = true;
            } else {
                continuing = false;
            }
        }

        Self {
            abs_line_zero,
            history_size,
            screen_lines,
            cols,
            min_line,
            lines,
            row_to_logical,
            row_cell_prefix,
        }
    }

    #[inline]
    fn oldest_abs(&self) -> u64 {
        self.abs_line_zero.saturating_sub(self.history_size as u64)
    }

    #[inline]
    fn bottom_abs(&self) -> u64 {
        self.abs_line_zero
            .saturating_add(self.screen_lines.saturating_sub(1) as u64)
    }

    #[inline]
    fn line_to_abs(&self, line: i32) -> u64 {
        if line >= 0 {
            self.abs_line_zero
                .saturating_add(u64::from(line.cast_unsigned()))
        } else {
            self.abs_line_zero
                .saturating_sub(u64::from(line.unsigned_abs()))
        }
    }

    #[inline]
    fn row_slot(&self, line: i32) -> Option<usize> {
        if line < self.min_line {
            return None;
        }
        let offset = i64::from(line) - i64::from(self.min_line);
        let idx = usize::try_from(offset).ok()?;
        (idx < self.row_to_logical.len()).then_some(idx)
    }

    #[inline]
    fn logical_index_for_line(&self, line: i32) -> Option<usize> {
        self.row_slot(line).map(|slot| self.row_to_logical[slot])
    }

    fn abs_to_row_slot(&self, abs_line: u64) -> Option<usize> {
        let oldest = self.oldest_abs();
        if abs_line < oldest {
            return None;
        }
        let idx = usize::try_from(abs_line - oldest).ok()?;
        (idx < self.row_to_logical.len()).then_some(idx)
    }

    fn anchor_for_point(&self, abs_line: u64, col: u16) -> AnchorPos {
        let oldest = self.oldest_abs();
        if abs_line < oldest {
            return AnchorPos::BeforeOldest(oldest - abs_line);
        }
        let bottom = self.bottom_abs();
        if abs_line > bottom {
            return AnchorPos::AfterBottom(abs_line - bottom);
        }
        if let Some(slot) = self.abs_to_row_slot(abs_line) {
            let logical_idx = self.row_to_logical[slot];
            let cell_offset = self.row_cell_prefix[slot].saturating_add(usize::from(col));
            AnchorPos::InGrid {
                logical_idx,
                cell_offset,
            }
        } else {
            AnchorPos::AfterBottom(1)
        }
    }

    fn anchor_for_end(&self, abs_line: u64) -> AnchorPos {
        let oldest = self.oldest_abs();
        if abs_line < oldest {
            return AnchorPos::BeforeOldest(oldest - abs_line);
        }
        let bottom = self.bottom_abs();
        if abs_line > bottom {
            return AnchorPos::AfterBottom(abs_line - bottom);
        }
        if let Some(slot) = self.abs_to_row_slot(abs_line) {
            AnchorPos::InGridEnd {
                logical_idx: self.row_to_logical[slot],
            }
        } else {
            AnchorPos::AfterBottom(1)
        }
    }

    /// Resolves `(logical_idx, cell_offset)` into `(abs_line, col)` in `grid`.
    fn resolve_cell_offset(
        &self,
        grid: &Grid<Cell>,
        logical_idx: usize,
        cell_offset: usize,
    ) -> (u64, u16) {
        let span = self.lines[logical_idx];
        let mut rem = cell_offset;
        for raw_line in span.start_line..=span.end_line {
            if raw_line == span.end_line {
                let clamped_col = rem.min(self.cols.saturating_sub(1));
                return (self.line_to_abs(raw_line), usize_to_u16_sat(clamped_col));
            }
            let row_w = wrapped_row_logical_width(grid, Line(raw_line), self.cols);
            if rem < row_w {
                return (self.line_to_abs(raw_line), usize_to_u16_sat(rem));
            }
            rem -= row_w;
        }
        (self.line_to_abs(span.end_line), 0)
    }

    /// Computes a width-invariant `(content_hash, is_empty)` fingerprint for each logical line.
    fn content_fingerprints(&self, grid: &Grid<Cell>) -> Vec<(u64, bool)> {
        let mut out = Vec::with_capacity(self.lines.len());
        for span in &self.lines {
            let mut hash = 0xcbf2_9ce4_8422_2325u64;
            let mut has_non_space = false;
            let mut pending_spaces = 0u64;

            for raw_line in span.start_line..=span.end_line {
                let row = &grid[Line(raw_line)];
                for col in 0..self.cols {
                    let cell = &row[Column(col)];
                    if cell
                        .flags
                        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                    {
                        continue;
                    }
                    let zw = cell.zerowidth();
                    if cell.c == ' ' && zw.is_none_or(<[char]>::is_empty) {
                        pending_spaces = pending_spaces.saturating_add(1);
                        continue;
                    }
                    if pending_spaces > 0 {
                        hash = fx_mix(hash, 0xFFFF_0000_0000_0000 | pending_spaces);
                        pending_spaces = 0;
                    }
                    has_non_space = true;
                    hash = fx_mix(hash, u64::from(cell.c as u32));
                    if let Some(extra) = zw {
                        for &ch in extra {
                            hash = fx_mix(hash, u64::from(ch as u32));
                        }
                    }
                }
            }
            out.push((if has_non_space { hash } else { 0 }, !has_non_space));
        }
        out
    }
}

#[derive(Clone, Copy, Debug)]
enum AnchorPos {
    BeforeOldest(u64),
    InGrid {
        logical_idx: usize,
        cell_offset: usize,
    },
    InGridEnd {
        logical_idx: usize,
    },
    AfterBottom(u64),
}

#[derive(Clone, Copy, Debug)]
struct BlockAnchorSnapshot {
    prompt: AnchorPos,
    command: AnchorPos,
    output_start: Option<AnchorPos>,
    end: Option<AnchorPos>,
    output_immediately_follows_cmd: bool,
}

/// Captured pre-reflow logical anchors for all blocks in [`CommandBlockTracker`] and per-logical-line
/// timestamps in [`LineTimestampStore`].
pub(crate) struct ReflowAnchorSet {
    old_cursor_logical_idx: usize,
    old_abs_line_zero: u64,
    old_hist: usize,
    anchors: Vec<BlockAnchorSnapshot>,
    logical_timestamps: Vec<u64>,
}

impl ReflowAnchorSet {
    pub(crate) fn capture(
        grid: &Grid<Cell>,
        abs_line_zero: u64,
        blocks: &[CommandBlock],
        line_timestamps: &LineTimestampStore,
    ) -> Self {
        let layout = LogicalGridLayout::scan(grid, abs_line_zero);
        let old_cursor_logical_idx = layout
            .logical_index_for_line(grid.cursor.point.line.0)
            .unwrap_or_else(|| layout.lines.len().saturating_sub(1));
        Self::capture_from_layout(&layout, old_cursor_logical_idx, blocks, line_timestamps)
    }

    fn capture_from_layout(
        layout: &LogicalGridLayout,
        old_cursor_logical_idx: usize,
        blocks: &[CommandBlock],
        line_timestamps: &LineTimestampStore,
    ) -> Self {
        let mut anchors = Vec::with_capacity(blocks.len());
        for block in blocks {
            let prompt = layout.anchor_for_point(block.prompt_start_abs_line, 0);
            let command =
                layout.anchor_for_point(block.command_start_abs_line, block.command_start_col);
            let output_start = block
                .output_start_abs_line
                .map(|abs| layout.anchor_for_point(abs, 0));
            let end = block.end_abs_line.map(|abs| layout.anchor_for_end(abs));

            let output_immediately_follows_cmd =
                if let (AnchorPos::InGrid { logical_idx, .. }, Some(out_abs)) =
                    (command, block.output_start_abs_line)
                {
                    let cmd_end_abs = layout.line_to_abs(layout.lines[logical_idx].end_line);
                    out_abs == cmd_end_abs.saturating_add(1)
                } else {
                    false
                };

            anchors.push(BlockAnchorSnapshot {
                prompt,
                command,
                output_start,
                end,
                output_immediately_follows_cmd,
            });
        }

        let logical_timestamps = if line_timestamps.is_empty() {
            Vec::new()
        } else {
            let mut out = Vec::with_capacity(layout.lines.len());
            for span in &layout.lines {
                let mut ts = 0u64;
                for raw_line in span.start_line..=span.end_line {
                    ts = ts.max(line_timestamps.get(layout.line_to_abs(raw_line)));
                }
                out.push(ts);
            }
            out
        };

        Self {
            old_cursor_logical_idx,
            old_abs_line_zero: layout.abs_line_zero,
            old_hist: layout.history_size,
            anchors,
            logical_timestamps,
        }
    }

    /// Remaps all captured block anchors and line timestamps after a horizontal primary-screen
    /// resize (`grow_columns` or `shrink_columns`) and updates `abs_line_zero`.
    pub(crate) fn apply_horizontal_reflow(
        self,
        new_grid: &Grid<Cell>,
        abs_line_zero: &mut u64,
        grew_columns: bool,
        tracker: &mut CommandBlockTracker,
        line_timestamps: &mut LineTimestampStore,
    ) {
        let mut new_layout = LogicalGridLayout::scan(new_grid, 0);
        let new_cursor_logical_idx = new_layout
            .logical_index_for_line(new_grid.cursor.point.line.0)
            .unwrap_or_else(|| new_layout.lines.len().saturating_sub(1));

        let (shift, evicted_logical_count) = if grew_columns {
            // `grow_columns` is top-anchored: surviving logical lines keep index `old_idx`.
            (0isize, 0usize)
        } else {
            // `shrink_columns` drops blank rows below the cursor first (keeping `new_idx == old_idx`)
            // and only evicts oldest logical lines off the top when scrollback overflows; anchoring
            // on the cursor's logical line index recovers the exact top eviction count in both cases.
            let evicted = self
                .old_cursor_logical_idx
                .saturating_sub(new_cursor_logical_idx);
            let shift = -isize::try_from(evicted).unwrap_or(isize::MAX);
            (shift, evicted)
        };

        let new_hist = new_grid.history_size();
        let hist_delta = i64::try_from(new_hist).unwrap_or(i64::MAX)
            - i64::try_from(self.old_hist).unwrap_or(i64::MAX);
        let next_abs_zero = self
            .old_abs_line_zero
            .saturating_add_signed(hist_delta)
            .max(new_hist as u64)
            .saturating_add(evicted_logical_count as u64);

        *abs_line_zero = next_abs_zero;
        new_layout.abs_line_zero = next_abs_zero;

        self.apply_with_shift(&new_layout, new_grid, shift, tracker, line_timestamps);
    }

    fn apply_with_shift(
        &self,
        new_layout: &LogicalGridLayout,
        new_grid: &Grid<Cell>,
        shift: isize,
        tracker: &mut CommandBlockTracker,
        line_timestamps: &mut LineTimestampStore,
    ) {
        if !self.logical_timestamps.is_empty() {
            line_timestamps.clear();
            let old_len_i = isize::try_from(self.logical_timestamps.len()).unwrap_or(isize::MAX);
            for (new_idx, span) in new_layout.lines.iter().enumerate() {
                let old_i = isize::try_from(new_idx)
                    .unwrap_or(isize::MAX)
                    .saturating_sub(shift);
                if old_i < 0 || old_i >= old_len_i {
                    continue;
                }
                let ts = self.logical_timestamps[usize::try_from(old_i).unwrap_or(0)];
                if ts != 0 {
                    for raw_line in span.start_line..=span.end_line {
                        line_timestamps.stamp(new_layout.line_to_abs(raw_line), ts);
                    }
                }
            }
        }
        let new_oldest = new_layout.oldest_abs();
        let new_bottom = new_layout.bottom_abs();
        let new_len_i = isize::try_from(new_layout.lines.len()).unwrap_or(isize::MAX);

        let resolve = |anchor: AnchorPos| -> (u64, u16) {
            match anchor {
                AnchorPos::BeforeOldest(delta) => (new_oldest.saturating_sub(delta), 0),
                AnchorPos::AfterBottom(delta) => (new_bottom.saturating_add(delta), 0),
                AnchorPos::InGrid {
                    logical_idx,
                    cell_offset,
                } => {
                    let mapped = isize::try_from(logical_idx)
                        .unwrap_or(isize::MAX)
                        .saturating_add(shift);
                    if mapped < 0 {
                        let dist = mapped.unsigned_abs() as u64;
                        (new_oldest.saturating_sub(dist), 0)
                    } else if mapped >= new_len_i {
                        (new_bottom, 0)
                    } else {
                        let idx = usize::try_from(mapped).unwrap_or(0);
                        new_layout.resolve_cell_offset(new_grid, idx, cell_offset)
                    }
                }
                AnchorPos::InGridEnd { logical_idx } => {
                    let mapped = isize::try_from(logical_idx)
                        .unwrap_or(isize::MAX)
                        .saturating_add(shift);
                    if mapped < 0 {
                        let dist = mapped.unsigned_abs() as u64;
                        (new_oldest.saturating_sub(dist), 0)
                    } else if mapped >= new_len_i {
                        (new_bottom, 0)
                    } else {
                        let idx = usize::try_from(mapped).unwrap_or(0);
                        (new_layout.line_to_abs(new_layout.lines[idx].end_line), 0)
                    }
                }
            }
        };

        tracker.remap_after_reflow(new_oldest, |blocks| {
            let count = blocks.len().min(self.anchors.len());
            for i in 0..count {
                let anchor = self.anchors[i];
                let block = &mut blocks[i];

                let (new_prompt_abs, _) = resolve(anchor.prompt);
                let (raw_cmd_abs, new_cmd_col) = resolve(anchor.command);
                let new_cmd_abs = raw_cmd_abs.max(new_prompt_abs);

                block.prompt_start_abs_line = new_prompt_abs;
                block.command_start_abs_line = new_cmd_abs;
                block.command_start_col = new_cmd_col;

                block.output_start_abs_line = anchor.output_start.map(|out_anchor| {
                    if matches!(out_anchor, AnchorPos::AfterBottom(_))
                        && anchor.output_immediately_follows_cmd
                        && let AnchorPos::InGrid { logical_idx, .. } = anchor.command
                    {
                        let mapped = isize::try_from(logical_idx)
                            .unwrap_or(isize::MAX)
                            .saturating_add(shift);
                        if mapped >= 0 && mapped < new_len_i {
                            let idx = usize::try_from(mapped).unwrap_or(0);
                            return new_layout
                                .line_to_abs(new_layout.lines[idx].end_line)
                                .saturating_add(1);
                        }
                    }
                    resolve(out_anchor).0.max(new_cmd_abs)
                });

                block.end_abs_line = anchor.end.map(|end_anchor| {
                    let resolved = resolve(end_anchor).0;
                    resolved.max(new_cmd_abs)
                });

                if let (Some(out), Some(end)) = (block.output_start_abs_line, block.end_abs_line)
                    && out > end
                {
                    block.output_start_abs_line = None;
                }
            }

            // Preserve strict monotonic block ordering across adjacent blocks.
            for i in 1..blocks.len() {
                let next_start = blocks[i].prompt_start_abs_line;
                let prev = &mut blocks[i - 1];
                if let Some(prev_end) = prev.end_abs_line
                    && prev_end > next_start
                {
                    let clamped = next_start.max(prev.prompt_start_abs_line);
                    prev.end_abs_line = Some(clamped);
                    if prev.command_start_abs_line > clamped {
                        prev.command_start_abs_line = clamped;
                    }
                    if prev.output_start_abs_line.is_some_and(|o| o > clamped) {
                        prev.output_start_abs_line = None;
                    }
                }
            }

            // Retain Running blocks and any block whose end is still within scrollback.
            blocks.retain(|b| {
                if b.state == CommandBlockState::Running {
                    return true;
                }
                let block_end = b
                    .end_abs_line
                    .unwrap_or(b.command_start_abs_line)
                    .max(b.prompt_start_abs_line);
                block_end >= new_oldest
            });
        });
    }
}

/// Snapshot of primary-screen logical lines captured when entering `ALT_SCREEN`, enabling exact
/// block coordinate remapping upon alt-screen exit if the terminal was resized while in alt screen.
pub(crate) struct PreAltPrimaryState {
    anchors: ReflowAnchorSet,
    old_cursor_logical_idx: usize,
    old_fingerprints: Vec<(u64, bool)>,
    pub(crate) resized: bool,
}

impl PreAltPrimaryState {
    pub(crate) fn capture(
        grid: &Grid<Cell>,
        abs_line_zero: u64,
        blocks: &[CommandBlock],
        line_timestamps: &LineTimestampStore,
    ) -> Self {
        let layout = LogicalGridLayout::scan(grid, abs_line_zero);
        let old_cursor_logical_idx = layout
            .logical_index_for_line(grid.cursor.point.line.0)
            .unwrap_or_else(|| layout.lines.len().saturating_sub(1));
        let anchors = ReflowAnchorSet::capture_from_layout(
            &layout,
            old_cursor_logical_idx,
            blocks,
            line_timestamps,
        );
        let old_fingerprints = layout.content_fingerprints(grid);

        Self {
            anchors,
            old_cursor_logical_idx,
            old_fingerprints,
            resized: false,
        }
    }

    pub(crate) fn restore_after_alt_exit(
        self,
        new_grid: &Grid<Cell>,
        abs_tracker: &mut AbsLineTracker,
        tracker: &mut CommandBlockTracker,
        line_timestamps: &mut LineTimestampStore,
    ) {
        if !self.resized {
            return;
        }
        let mut new_layout = LogicalGridLayout::scan(new_grid, 0);
        let new_cursor_logical_idx = new_layout
            .logical_index_for_line(new_grid.cursor.point.line.0)
            .unwrap_or_else(|| new_layout.lines.len().saturating_sub(1));
        let new_fingerprints = new_layout.content_fingerprints(new_grid);

        let shift = find_logical_alignment_shift(
            &self.old_fingerprints,
            self.old_cursor_logical_idx,
            &new_fingerprints,
            new_cursor_logical_idx,
        );
        let evicted_logical_count = if shift < 0 { shift.unsigned_abs() } else { 0 };

        let new_hist = new_grid.history_size();
        let hist_delta = i64::try_from(new_hist).unwrap_or(i64::MAX)
            - i64::try_from(self.anchors.old_hist).unwrap_or(i64::MAX);
        let next_abs_zero = self
            .anchors
            .old_abs_line_zero
            .saturating_add_signed(hist_delta)
            .max(new_hist as u64)
            .saturating_add(evicted_logical_count as u64);

        abs_tracker.abs_line_zero = next_abs_zero;
        abs_tracker.scroll_region_top = 0;
        abs_tracker.scroll_region_bottom = usize_to_i32_sat(new_grid.screen_lines());
        abs_tracker.live_scroll_invalidated = true;

        new_layout.abs_line_zero = next_abs_zero;
        self.anchors
            .apply_with_shift(&new_layout, new_grid, shift, tracker, line_timestamps);
    }
}

/// Finds the unique contiguous shift `shift = new_idx - old_idx` aligning unmodified primary
/// logical lines across an arbitrary sequence of vertical and horizontal resizes while in alt screen.
fn find_logical_alignment_shift(
    old_fp: &[(u64, bool)],
    old_cursor_idx: usize,
    new_fp: &[(u64, bool)],
    new_cursor_idx: usize,
) -> isize {
    let old_len = isize::try_from(old_fp.len()).unwrap_or(isize::MAX);
    let new_len = isize::try_from(new_fp.len()).unwrap_or(isize::MAX);
    let cursor_shift = isize::try_from(new_cursor_idx).unwrap_or(isize::MAX)
        - isize::try_from(old_cursor_idx).unwrap_or(isize::MAX);

    let validate = |shift: isize| -> Option<usize> {
        let mut matched_non_empty = 0usize;
        // Every non-empty line in `new` (except possibly index 0 which may be partially
        // truncated off top of history) must match its counterpart in `old`.
        for (new_idx, &(new_hash, new_empty)) in new_fp.iter().enumerate() {
            let old_i = isize::try_from(new_idx).unwrap_or(isize::MAX) - shift;
            if old_i < 0 || old_i >= old_len {
                if !new_empty {
                    return None;
                }
                continue;
            }
            let old_idx = usize::try_from(old_i).unwrap_or(0);
            let (old_hash, old_empty) = old_fp[old_idx];
            if new_idx == 0 && old_hash != new_hash {
                // Top surviving logical line may have lost its leading wrapped row(s).
                continue;
            }
            if old_empty != new_empty || old_hash != new_hash {
                return None;
            }
            if !new_empty {
                matched_non_empty += 1;
            }
        }
        Some(matched_non_empty)
    };

    if validate(cursor_shift).is_some() {
        return cursor_shift;
    }

    // Anchor on the last non-empty logical line in `old` (never truncated off the top unless
    // the entire scrollback vanished) and pick the highest-scoring valid shift closest to cursor.
    let Some((anchor_old_idx, &(anchor_hash, _))) = old_fp
        .iter()
        .enumerate()
        .rev()
        .find(|&(_, &(_, empty))| !empty)
    else {
        return cursor_shift;
    };

    let mut best: Option<(usize, usize, isize)> = None;
    for (new_idx, &(h, empty)) in new_fp.iter().enumerate() {
        if empty || h != anchor_hash {
            continue;
        }
        let shift = isize::try_from(new_idx).unwrap_or(isize::MAX)
            - isize::try_from(anchor_old_idx).unwrap_or(isize::MAX);
        if let Some(score) = validate(shift) {
            let dist = shift.abs_diff(cursor_shift);
            let better = match best {
                None => true,
                Some((best_score, best_dist, _)) => {
                    score > best_score || (score == best_score && dist < best_dist)
                }
            };
            if better {
                best = Some((score, dist, shift));
            }
        }
    }

    if let Some((_, _, shift)) = best {
        return shift;
    }

    // Fallback when even the last non-empty line was truncated (e.g., extreme shrink): clamp shift.
    cursor_shift.clamp(-old_len, new_len)
}
