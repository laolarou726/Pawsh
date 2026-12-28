//! Strided `O(max_buckets <= 512)` terminal scrollback & viewport minimap sampler.
//!
//! Zero work is performed unless minimap mode is explicitly enabled. When active, even a
//! 250,000-line scrollback buffer touches at most 512 sampled rows (< 50 us), producing a
//! compact `Arc<MinimapSnapshot>` cached by `(content_generation, max_buckets, highlight_rev)`
//! so scrolling and dragging hit the cache in O(1).

use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions, Grid, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags as AlacFlags, LineLength};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor};
use pawsh_core::{
    HighlightSpan, HighlightStyle, MAX_MINIMAP_RUNS, MINIMAP_RUN_BG_ONLY, MINIMAP_RUN_BOLD,
    MINIMAP_RUN_DIM, MinimapBucket, MinimapRun, MinimapSnapshot, PackedColor, RgbColor,
    RowHighlighter, empty_prompt_marks,
};

use super::TerminalEngine;
use super::convert::convert_packed_color;

/// Hard upper bound on sampled vertical buckets per minimap snapshot.
pub const MAX_MINIMAP_BUCKETS: usize = 512;

/// Number of horizontal bins used to quantize each sampled row.
const MINIMAP_BINS: usize = 64;

/// Reusable scratch buffers allocated at most once per `compute_minimap_with_highlighter` call
/// when an active [`RowHighlighter`] is supplied.
struct HighlightScratch {
    text: String,
    col_map: Vec<u16>,
    spans: Vec<HighlightSpan>,
}

impl HighlightScratch {
    fn new(cols: usize) -> Self {
        Self {
            text: String::with_capacity(cols),
            col_map: Vec::new(),
            spans: Vec::with_capacity(8),
        }
    }

    fn evaluate(&mut self, row: &Row<Cell>, occupied: usize, hl: &dyn RowHighlighter) {
        self.text.clear();
        self.col_map.clear();
        self.spans.clear();

        let mut needs_col_map = false;
        for col in 0..occupied {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
            {
                needs_col_map = true;
                break;
            }
            if !cell.c.is_ascii() {
                needs_col_map = true;
                break;
            }
        }

        if needs_col_map {
            self.col_map.reserve(occupied.saturating_add(1));
            for col in 0..occupied {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let ch = sanitize_highlight_char(cell.c);
                let before = self.text.len();
                self.text.push(ch);
                let added = self.text.len() - before;
                let col_u16 = super::usize_to_u16_sat(col);
                for _ in 0..added {
                    self.col_map.push(col_u16);
                }
            }
            self.col_map.push(super::usize_to_u16_sat(occupied));
            hl.highlight_row(&self.text, Some(&self.col_map), &mut self.spans);
        } else {
            for col in 0..occupied {
                let ch = sanitize_highlight_char(row[Column(col)].c);
                self.text.push(ch);
            }
            hl.highlight_row(&self.text, None, &mut self.spans);
        }

        if self.spans.len() > 1 && !self.spans.is_sorted_by_key(|s| (s.start_col, s.priority)) {
            self.spans
                .sort_unstable_by_key(|s| (s.start_col, s.priority));
        }
    }
}

#[inline]
fn sanitize_highlight_char(ch: char) -> char {
    if ch == '\0' || ch == '\n' || ch == '\r' {
        ' '
    } else {
        ch
    }
}

#[inline]
fn highlight_style_at(
    spans: &[HighlightSpan],
    cursor: &mut usize,
    col: u16,
) -> Option<HighlightStyle> {
    while *cursor < spans.len() && spans[*cursor].end_col <= col {
        *cursor += 1;
    }
    let first = spans.get(*cursor)?;
    if col < first.start_col {
        return None;
    }
    let mut best_prio = first.priority;
    let mut best_style = first.style;
    let mut probe = *cursor + 1;
    while probe < spans.len() && spans[probe].start_col <= col {
        let candidate = spans[probe];
        if col < candidate.end_col && candidate.priority < best_prio {
            best_prio = candidate.priority;
            best_style = candidate.style;
        }
        probe += 1;
    }
    Some(best_style)
}

/// Cached strided minimap snapshot with structural metadata enabling `O(dirty_rows)`
/// incremental reuse of immutable scrollback buckets across normal output appends.
pub(crate) struct CachedMinimap {
    pub(crate) content_generation: u64,
    pub(crate) layout_epoch: u64,
    pub(crate) cols: usize,
    pub(crate) max_buckets: usize,
    pub(crate) highlight_rev: u64,
    pub(crate) prompt_marks_rev: u64,
    pub(crate) is_alt_screen: bool,
    pub(crate) abs_line_zero: u64,
    pub(crate) stride: usize,
    pub(crate) snapshot: Arc<MinimapSnapshot>,
}

/// Computes the deterministic, phase-stable row offset in `[0, total_lines)` sampled for
/// minimap bucket `b`.
///
/// For `b == 0`, always anchors at `0` (`abs_top_history_line`). When `stride = total_lines /
/// bucket_count >= 2`, aligns `abs_top + raw_start` upward to the next multiple of `stride`,
/// which is guaranteed to remain strictly inside `[raw_start, raw_end)` (monotonic and
/// in-bounds) while keeping ~99.5% of scrollback bucket `abs_line`s invariant across 1-line
/// appends so incremental updates reuse cached immutable scrollback buckets in O(1).
#[inline]
fn minimap_bucket_offset(b: usize, bucket_count: usize, total_lines: usize, abs_top: u64) -> usize {
    if b == 0 || total_lines <= bucket_count {
        return b;
    }
    let raw_start =
        usize::try_from((b as u128 * total_lines as u128) / bucket_count as u128).unwrap_or(0);
    let stride = total_lines / bucket_count;
    if stride < 2 {
        return raw_start;
    }
    let stride_u64 = stride as u64;
    let raw_abs = abs_top.saturating_add(raw_start as u64);
    let rem = raw_abs % stride_u64;
    let aligned_abs = if rem == 0 {
        raw_abs
    } else {
        raw_abs.saturating_add(stride_u64 - rem)
    };
    let delta = aligned_abs.saturating_sub(abs_top);
    let raw_end = usize::try_from(((b + 1) as u128 * total_lines as u128) / bucket_count as u128)
        .unwrap_or(total_lines);
    usize::try_from(delta)
        .unwrap_or(raw_start)
        .min(raw_end.saturating_sub(1))
}

/// Computes `(line_offset, probe_span)` for minimap bucket `b`.
///
/// Adjacent buckets' probe windows `[line_offset, line_offset + probe_span)` are guaranteed
/// pairwise disjoint and strictly phase-stable for incremental scrollback cache reuse.
#[inline]
fn minimap_bucket_window(
    b: usize,
    bucket_count: usize,
    total_lines: usize,
    abs_top: u64,
) -> (usize, usize) {
    if total_lines <= bucket_count {
        return (b, 1);
    }
    let stride = total_lines / bucket_count;
    if stride < 2 {
        let raw_start =
            usize::try_from((b as u128 * total_lines as u128) / bucket_count as u128).unwrap_or(0);
        let raw_end =
            usize::try_from(((b + 1) as u128 * total_lines as u128) / bucket_count as u128)
                .unwrap_or(total_lines);
        return (raw_start, raw_end.saturating_sub(raw_start).max(1));
    }
    let line_offset = minimap_bucket_offset(b, bucket_count, total_lines, abs_top);
    let probe_span = stride.min(total_lines.saturating_sub(line_offset)).max(1);
    (line_offset, probe_span)
}

#[derive(Clone, Copy, Default)]
struct BinSample {
    color: PackedColor,
    flags: u8,
    /// `0` means unoccupied; non-zero encodes sample precedence (`1..=4`).
    priority: u8,
}

impl BinSample {
    #[inline]
    const fn is_occupied(self) -> bool {
        self.priority != 0
    }

    #[inline]
    fn record(&mut self, color: PackedColor, flags: u8, priority: u8) {
        if priority > self.priority {
            self.priority = priority;
            self.color = color;
            self.flags = flags;
        }
    }
}

impl TerminalEngine {
    /// Returns the effective prompt-marks revision visible to the minimap (`0` on alt-screen).
    #[inline]
    pub(crate) fn minimap_prompt_marks_revision(&self) -> u64 {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            0
        } else {
            self.blocks.prompt_marks_revision()
        }
    }

    /// Returns a cached strided [`MinimapSnapshot`] covering retained scrollback + live grid.
    ///
    /// Cache key is `(self.content_generation, max_buckets.clamp(1, MAX_MINIMAP_BUCKETS), 0)`,
    /// so repeated UI frames or viewport scrolling return an `Arc::clone` in O(1).
    pub fn sample_minimap(&mut self, max_buckets: usize) -> Arc<MinimapSnapshot> {
        self.sample_minimap_with_highlighter(max_buckets, None)
    }

    /// Returns a cached strided [`MinimapSnapshot`] incorporating an optional active
    /// [`RowHighlighter`]. Cache key is `(content_generation, clamped_max_buckets, highlight_rev)`.
    ///
    /// When content mutated without a layout reflow/reset, reuses immutable scrollback buckets
    /// from the prior cached snapshot via a linear two-pointer `abs_line` merge so 1-line
    /// appends only re-summarize the live viewport and boundary buckets.
    pub fn sample_minimap_with_highlighter(
        &mut self,
        max_buckets: usize,
        highlighter: Option<&dyn RowHighlighter>,
    ) -> Arc<MinimapSnapshot> {
        let clamped = max_buckets.clamp(1, MAX_MINIMAP_BUCKETS);
        let active_hl = highlighter.filter(|h| h.is_enabled());
        let highlight_rev = active_hl.map_or(0, |h| h.revision().max(1));
        let is_alt_screen = self.term.mode().contains(TermMode::ALT_SCREEN);
        let prompt_marks_rev = self.minimap_prompt_marks_revision();

        if let Some(ref cached) = self.cached_minimap
            && cached.content_generation == self.content_generation
            && cached.layout_epoch == self.layout_epoch
            && cached.max_buckets == clamped
            && cached.highlight_rev == highlight_rev
            && cached.is_alt_screen == is_alt_screen
        {
            if cached.prompt_marks_rev == prompt_marks_rev {
                return Arc::clone(&cached.snapshot);
            }
            // Only OSC 133 prompt mark metadata changed (e.g. `D;0` finished without grid diff):
            // reuse all cached buckets in O(1) without re-summarizing any rows!
            let updated_marks = if is_alt_screen || !self.blocks.has_osc133() {
                empty_prompt_marks()
            } else {
                self.blocks.prompt_marks_arc()
            };
            let updated_snap = Arc::new(MinimapSnapshot {
                total_lines: cached.snapshot.total_lines,
                history_size: cached.snapshot.history_size,
                screen_rows: cached.snapshot.screen_rows,
                abs_top_history_line: cached.snapshot.abs_top_history_line,
                buckets: Arc::clone(&cached.snapshot.buckets),
                prompt_marks: updated_marks,
                generation: self.generation,
            });
            let cols = cached.cols;
            let abs_line_zero = cached.abs_line_zero;
            let stride = cached.stride;
            self.cached_minimap = Some(CachedMinimap {
                content_generation: self.content_generation,
                layout_epoch: self.layout_epoch,
                cols,
                max_buckets: clamped,
                highlight_rev,
                prompt_marks_rev,
                is_alt_screen,
                abs_line_zero,
                stride,
                snapshot: Arc::clone(&updated_snap),
            });
            return updated_snap;
        }

        let cols = self.term.grid().columns().max(1);
        let snap = Arc::new(self.compute_minimap_incremental(
            clamped,
            active_hl,
            self.cached_minimap.as_ref(),
            highlight_rev,
            is_alt_screen,
        ));
        let stride = if snap.buckets.is_empty() {
            1
        } else {
            (snap.total_lines / snap.buckets.len()).max(1)
        };
        self.cached_minimap = Some(CachedMinimap {
            content_generation: self.content_generation,
            layout_epoch: self.layout_epoch,
            cols,
            max_buckets: clamped,
            highlight_rev,
            prompt_marks_rev,
            is_alt_screen,
            abs_line_zero: self.abs_tracker.abs_line_zero,
            stride,
            snapshot: Arc::clone(&snap),
        });
        snap
    }

    /// Computes a fresh strided [`MinimapSnapshot`] without mutating the engine cache.
    pub fn compute_minimap(&self, max_buckets: usize) -> MinimapSnapshot {
        self.compute_minimap_with_highlighter(max_buckets, None)
    }

    /// Computes a fresh strided [`MinimapSnapshot`] with optional [`RowHighlighter`] colors,
    /// without mutating the engine cache.
    pub fn compute_minimap_with_highlighter(
        &self,
        max_buckets: usize,
        highlighter: Option<&dyn RowHighlighter>,
    ) -> MinimapSnapshot {
        let clamped = max_buckets.clamp(1, MAX_MINIMAP_BUCKETS);
        let active_hl = highlighter.filter(|h| h.is_enabled());
        let is_alt_screen = self.term.mode().contains(TermMode::ALT_SCREEN);
        self.compute_minimap_incremental(clamped, active_hl, None, 0, is_alt_screen)
    }

    fn compute_minimap_incremental(
        &self,
        clamped: usize,
        active_hl: Option<&dyn RowHighlighter>,
        prev: Option<&CachedMinimap>,
        highlight_rev: u64,
        is_alt_screen: bool,
    ) -> MinimapSnapshot {
        let grid = self.term.grid();
        let history_size = grid.history_size();
        let screen_rows = grid.screen_lines();
        let total_lines = history_size.saturating_add(screen_rows);
        let cols = grid.columns().max(1);
        let abs_top_history_line = self.abs_tracker.oldest_retained_abs_line(history_size);

        let prompt_marks = if is_alt_screen || !self.blocks.has_osc133() {
            empty_prompt_marks()
        } else {
            self.blocks.prompt_marks_snapshot()
        };

        if total_lines == 0 {
            return MinimapSnapshot {
                total_lines: 0,
                history_size,
                screen_rows,
                abs_top_history_line,
                buckets: Arc::from([]),
                prompt_marks,
                generation: self.generation,
            };
        }

        let bucket_count = total_lines.min(clamped);
        let stride = (total_lines / bucket_count).max(1);

        // Only scrollback rows that were ALREADY strictly `< prev_abs_screen_top` when `prev`
        // was sampled are guaranteed immutable. Rows at `>= prev_abs_screen_top` were on `prev`'s
        // mutable live screen (often empty rows below the prompt) and may have been filled or
        // overwritten before scrolling into history, so they MUST NEVER be reused from `prev`.
        let abs_screen_top = abs_top_history_line.saturating_add(history_size as u64);
        let current_abs_aligned = self.abs_tracker.abs_line_zero == abs_screen_top;
        let reusable_prev: Option<(&[MinimapBucket], u64, bool)> = prev
            .filter(|c| {
                if !current_abs_aligned
                    || is_alt_screen
                    || c.is_alt_screen
                    || c.layout_epoch != self.layout_epoch
                    || c.cols != cols
                    || c.highlight_rev != highlight_rev
                    || c.stride != stride
                    || history_size < c.snapshot.history_size
                    || abs_top_history_line < c.snapshot.abs_top_history_line
                {
                    return false;
                }
                let prev_abs_screen_top = c
                    .snapshot
                    .abs_top_history_line
                    .saturating_add(c.snapshot.history_size as u64);
                prev_abs_screen_top == c.abs_line_zero && abs_screen_top >= prev_abs_screen_top
            })
            .map(|c| {
                let prev_abs_screen_top = c
                    .snapshot
                    .abs_top_history_line
                    .saturating_add(c.snapshot.history_size as u64);
                let prev_is_one_to_one = c.snapshot.total_lines <= c.snapshot.buckets.len();
                (
                    &*c.snapshot.buckets,
                    prev_abs_screen_top,
                    prev_is_one_to_one,
                )
            });

        let mut scratch: Option<HighlightScratch> = None;
        let mut buckets = Vec::with_capacity(bucket_count);
        let history_i32 = super::usize_to_i32_sat(history_size);
        let mut prev_idx = 0usize;

        for b in 0..bucket_count {
            let (line_offset, probe_span) =
                minimap_bucket_window(b, bucket_count, total_lines, abs_top_history_line);
            let abs_line = abs_top_history_line.saturating_add(line_offset as u64);
            let probe_end_abs = abs_line.saturating_add(probe_span as u64);

            if let Some((prev_buckets, reusable_limit, prev_is_one_to_one)) = reusable_prev
                && probe_end_abs <= reusable_limit
            {
                while prev_idx < prev_buckets.len() && prev_buckets[prev_idx].abs_line < abs_line {
                    prev_idx += 1;
                }
                if let Some(&cached_bucket) = prev_buckets.get(prev_idx)
                    && cached_bucket.abs_line == abs_line
                {
                    let span_matches = if stride >= 2 {
                        probe_span == stride
                    } else if prev_is_one_to_one {
                        probe_span == 1
                    } else {
                        prev_buckets.get(prev_idx + 1).is_some_and(|next| {
                            next.abs_line.saturating_sub(abs_line) == probe_span as u64
                        })
                    };
                    if span_matches {
                        buckets.push(cached_bucket);
                        prev_idx += 1;
                        continue;
                    }
                }
            }

            buckets.push(summarize_bucket_window(
                grid,
                line_offset,
                probe_span,
                history_i32,
                cols,
                abs_line,
                active_hl,
                &mut scratch,
            ));
        }

        MinimapSnapshot {
            total_lines,
            history_size,
            screen_rows,
            abs_top_history_line,
            buckets: Arc::from(buckets),
            prompt_marks,
            generation: self.generation,
        }
    }
}

/// Resolves a single terminal cell's minimap `(PackedColor, flags, priority)`.
/// Returns `None` when the cell is empty or carries only a neutral TUI background.
#[inline]
fn resolve_cell_sample(
    cell: &Cell,
    hl_style: Option<HighlightStyle>,
) -> Option<(PackedColor, u8, u8)> {
    let is_hidden = cell.flags.contains(AlacFlags::HIDDEN);
    let is_inverse = cell.flags.contains(AlacFlags::INVERSE);
    let is_bold = cell.flags.contains(AlacFlags::BOLD)
        || matches!(cell.fg, AnsiColor::Named(NamedColor::BrightForeground));
    let is_dim = cell.flags.contains(AlacFlags::DIM) || is_dim_named(cell.fg);
    let has_explicit_bg = !matches!(cell.bg, AnsiColor::Named(NamedColor::Background));
    let has_glyph = !is_hidden && cell.c != ' ' && cell.c != '\0';

    let hl_fg = hl_style.and_then(|s| s.fg).filter(|_| !is_hidden);
    let hl_bg = hl_style.and_then(|s| s.bg);

    if is_inverse {
        let color = convert_packed_color(cell.fg);
        let flags = if is_bold { MINIMAP_RUN_BOLD } else { 0 };
        let priority = if is_neutral_packed(color) { 3 } else { 4 };
        return Some((color, flags, priority));
    }

    if has_glyph {
        if let Some(rgb) = hl_fg {
            let bold = is_bold || hl_style.is_some_and(|s| s.bold);
            let flags = if bold { MINIMAP_RUN_BOLD } else { 0 };
            return Some((PackedColor::rgb(rgb), flags, 4));
        }

        let fg_packed = convert_packed_color(cell.fg);
        if is_neutral_packed(fg_packed) {
            // Chromatic badges (e.g. black text on green PASS / red FAIL or Powerline pills)
            // surface their vivid background color in the minimap so they stay instantly visible.
            if let Some(rgb) = hl_bg {
                let packed = PackedColor::rgb(rgb);
                if !is_neutral_packed(packed) {
                    return Some((packed, 0, 4));
                }
            }
            if has_explicit_bg {
                let bg_packed = convert_packed_color(cell.bg);
                if !is_neutral_packed(bg_packed) {
                    return Some((bg_packed, 0, 4));
                }
            }

            let mut flags = 0u8;
            if is_bold {
                flags |= MINIMAP_RUN_BOLD;
            }
            if is_dim {
                flags |= MINIMAP_RUN_DIM;
            }
            let priority = if fg_packed.is_default_fg() { 2 } else { 3 };
            return Some((fg_packed, flags, priority));
        }

        let mut flags = 0u8;
        if is_bold {
            flags |= MINIMAP_RUN_BOLD;
        }
        if is_dim {
            flags |= MINIMAP_RUN_DIM;
        }
        let priority = if is_dim { 3 } else { 4 };
        return Some((fg_packed, flags, priority));
    }

    // Empty cell: only retain chromatic highlight/explicit backgrounds (skip neutral TUI backdrops).
    if let Some(rgb) = hl_bg {
        return Some((PackedColor::rgb(rgb), MINIMAP_RUN_BG_ONLY, 1));
    }
    if has_explicit_bg {
        let bg_packed = convert_packed_color(cell.bg);
        if !is_neutral_packed(bg_packed) {
            return Some((bg_packed, MINIMAP_RUN_BG_ONLY, 1));
        }
    }
    None
}

/// Summarizes a bucket's disjoint vertical window `[line_offset, line_offset + probe_span)`.
///
/// Touches only the primary row (`line_offset`) when it has visible content (zero overhead on
/// dense output). When the primary row is blank and `probe_span > 1`, performs at most 4 bounded,
/// parity-covering fallback probes inside the bucket's disjoint window so alternating blank lines
/// or sparse text blocks never alias into blank minimap regions.
#[allow(
    clippy::too_many_arguments,
    reason = "internal helper forwards grid, window bounds, highlighter, and reusable scratch buffer"
)]
fn summarize_bucket_window(
    grid: &Grid<Cell>,
    line_offset: usize,
    probe_span: usize,
    history_i32: i32,
    cols: usize,
    abs_line: u64,
    active_hl: Option<&dyn RowHighlighter>,
    scratch: &mut Option<HighlightScratch>,
) -> MinimapBucket {
    let primary_line = Line(super::usize_to_i32_sat(line_offset) - history_i32);
    let primary = summarize_row(
        &grid[primary_line],
        cols,
        abs_line,
        active_hl,
        active_hl.map(|_| scratch.get_or_insert_with(|| HighlightScratch::new(cols))),
    );
    if primary.has_content || probe_span <= 1 {
        return primary;
    }

    let (probe_deltas, probe_count): ([usize; 4], usize) = match probe_span {
        2 => ([1, 0, 0, 0], 1),
        3 => ([1, 2, 0, 0], 2),
        4 => ([2, 1, 3, 0], 3),
        _ => (
            [
                probe_span / 2,
                probe_span / 4,
                probe_span - probe_span.div_ceil(4),
                probe_span - 1,
            ],
            4,
        ),
    };

    for &delta in &probe_deltas[..probe_count] {
        let probe_offset = line_offset.saturating_add(delta);
        let probe_line = Line(super::usize_to_i32_sat(probe_offset) - history_i32);
        let candidate = summarize_row(
            &grid[probe_line],
            cols,
            abs_line,
            active_hl,
            active_hl.map(|_| scratch.get_or_insert_with(|| HighlightScratch::new(cols))),
        );
        if candidate.has_content {
            return candidate;
        }
    }

    primary
}

/// Compresses a single terminal row into a 64-bit column occupancy mask, Boyer-Moore dominant
/// accent foreground color (backward-compatible), and up to [`MAX_MINIMAP_RUNS`] theme-symbolic
/// colored runs.
fn summarize_row(
    row: &Row<Cell>,
    cols: usize,
    abs_line: u64,
    active_hl: Option<&dyn RowHighlighter>,
    scratch: Option<&mut HighlightScratch>,
) -> MinimapBucket {
    let occupied = row.line_length().0.min(cols);
    if occupied == 0 {
        return MinimapBucket {
            abs_line,
            ..MinimapBucket::default()
        };
    }

    let spans: &[HighlightSpan] = if let (Some(hl), Some(sc)) = (active_hl, scratch) {
        sc.evaluate(row, occupied, hl);
        &sc.spans
    } else {
        &[]
    };

    let mut mask = 0u64;
    let mut dom_color: Option<RgbColor> = None;
    let mut dom_votes: u32 = 0;
    let mut bins = [BinSample::default(); MINIMAP_BINS];
    let mut hl_cursor = 0usize;

    for col in 0..occupied {
        let cell = &row[Column(col)];
        if cell
            .flags
            .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }

        let hl_style = if spans.is_empty() {
            None
        } else {
            highlight_style_at(spans, &mut hl_cursor, super::usize_to_u16_sat(col))
        };

        let Some((sample_color, sample_flags, priority)) = resolve_cell_sample(cell, hl_style)
        else {
            continue;
        };

        if cols < MINIMAP_BINS {
            let start_bit = (col * MINIMAP_BINS) / cols;
            let end_col = if cell.flags.contains(AlacFlags::WIDE_CHAR) && col + 1 < cols {
                col + 2
            } else {
                col + 1
            };
            let end_bit = ((end_col * MINIMAP_BINS) / cols)
                .max(start_bit + 1)
                .min(MINIMAP_BINS);
            for (bit, slot) in bins.iter_mut().enumerate().take(end_bit).skip(start_bit) {
                mask |= 1u64 << bit;
                slot.record(sample_color, sample_flags, priority);
            }
        } else {
            let bit = if cols == MINIMAP_BINS {
                col
            } else {
                ((col * MINIMAP_BINS) / cols).min(MINIMAP_BINS - 1)
            };
            mask |= 1u64 << bit;
            bins[bit].record(sample_color, sample_flags, priority);

            if cell.flags.contains(AlacFlags::WIDE_CHAR) && col + 1 < cols {
                let bit2 = if cols == MINIMAP_BINS {
                    col + 1
                } else {
                    (((col + 1) * MINIMAP_BINS) / cols).min(MINIMAP_BINS - 1)
                };
                mask |= 1u64 << bit2;
                bins[bit2].record(sample_color, sample_flags, priority);
            }
        }

        let has_glyph = !cell.flags.contains(AlacFlags::HIDDEN) && cell.c != ' ' && cell.c != '\0';
        let dom_candidate = if has_glyph {
            hl_style
                .and_then(|s| s.fg)
                .or_else(|| ansi_color_to_minimap_rgb(cell.fg))
                .or_else(|| hl_style.and_then(|s| s.bg))
                .or_else(|| ansi_color_to_minimap_rgb(cell.bg))
        } else {
            hl_style
                .and_then(|s| s.bg)
                .or_else(|| ansi_color_to_minimap_rgb(cell.bg))
        };

        if let Some(rgb) = dom_candidate {
            if dom_votes == 0 {
                dom_color = Some(rgb);
                dom_votes = 1;
            } else if dom_color == Some(rgb) {
                dom_votes = dom_votes.saturating_add(1);
            } else {
                dom_votes -= 1;
            }
        }
    }

    if mask == 0 {
        return MinimapBucket {
            abs_line,
            ..MinimapBucket::default()
        };
    }

    let mut runs = [MinimapRun::default(); MAX_MINIMAP_RUNS];
    let run_count = build_minimap_runs(&bins, &mut runs);

    MinimapBucket {
        abs_line,
        occupancy_mask: mask,
        dominant_color: dom_color,
        has_content: true,
        run_count,
        runs,
    }
}

/// Compresses 64 horizontal [`BinSample`]s into up to [`MAX_MINIMAP_RUNS`] contiguous
/// `(color, flags)` runs, bridging isolated 1-bin gaps only when flanking bins share the exact
/// same `(color, flags)`, and coalescing lowest-cost adjacent pairs when a line exceeds
/// [`MAX_MINIMAP_RUNS`].
fn build_minimap_runs(
    bins: &[BinSample; MINIMAP_BINS],
    out: &mut [MinimapRun; MAX_MINIMAP_RUNS],
) -> u8 {
    // Single-pass scan bridging isolated 1-bin gaps when flanking bins share identical
    // `(color, flags)`, avoiding copying the 64-entry `BinSample` array on every row.
    let mut raw = [MinimapRun::default(); MINIMAP_BINS];
    let mut raw_len = 0usize;
    let mut i = 0usize;
    while i < MINIMAP_BINS {
        if !bins[i].is_occupied() {
            i += 1;
            continue;
        }
        let color = bins[i].color;
        let flags = bins[i].flags;
        let start = i;
        i += 1;
        while i < MINIMAP_BINS {
            if bins[i].is_occupied() && bins[i].color == color && bins[i].flags == flags {
                i += 1;
            } else if !bins[i].is_occupied()
                && i + 1 < MINIMAP_BINS
                && bins[i + 1].is_occupied()
                && bins[i + 1].color == color
                && bins[i + 1].flags == flags
            {
                i += 2;
            } else {
                break;
            }
        }
        raw[raw_len] = MinimapRun::new(
            u8::try_from(start).unwrap_or(u8::MAX),
            u8::try_from(i).unwrap_or(u8::MAX),
            color,
            flags,
        );
        raw_len += 1;
    }

    while raw_len > MAX_MINIMAP_RUNS {
        let mut best_idx = 0usize;
        let mut best_cost = u32::MAX;
        for idx in 0..(raw_len - 1) {
            let cost = merge_pair_cost(raw[idx], raw[idx + 1]);
            if cost < best_cost {
                best_cost = cost;
                best_idx = idx;
            }
        }
        raw[best_idx] = merge_runs(raw[best_idx], raw[best_idx + 1]);
        raw.copy_within((best_idx + 2)..raw_len, best_idx + 1);
        raw_len -= 1;
    }

    out[..raw_len].copy_from_slice(&raw[..raw_len]);
    u8::try_from(raw_len).unwrap_or(u8::MAX)
}

#[inline]
fn merge_pair_cost(a: MinimapRun, b: MinimapRun) -> u32 {
    let gap = u32::from(b.start_bin.saturating_sub(a.end_bin));
    if a.color == b.color && a.flags == b.flags {
        return gap;
    }
    let width_sum = u32::from(a.bin_len()) + u32::from(b.bin_len());
    if gap <= 2 {
        100 + width_sum + gap * 8
    } else {
        500 + gap * 16 + width_sum
    }
}

#[inline]
fn merge_runs(a: MinimapRun, b: MinimapRun) -> MinimapRun {
    let a_chromatic = !a.is_bg_only() && !is_neutral_packed(a.color);
    let b_chromatic = !b.is_bg_only() && !is_neutral_packed(b.color);
    let winner = match (a_chromatic, b_chromatic) {
        (true, false) => a,
        (false, true) => b,
        _ if a.bin_len() >= b.bin_len() => a,
        _ => b,
    };
    MinimapRun::new(a.start_bin, b.end_bin, winner.color, winner.flags)
}

#[inline]
fn is_dim_named(color: AnsiColor) -> bool {
    matches!(
        color,
        AnsiColor::Named(
            NamedColor::DimBlack
                | NamedColor::DimRed
                | NamedColor::DimGreen
                | NamedColor::DimYellow
                | NamedColor::DimBlue
                | NamedColor::DimMagenta
                | NamedColor::DimCyan
                | NamedColor::DimWhite
                | NamedColor::DimForeground
        )
    )
}

/// Returns `true` for default/neutral grayscale colors where a chromatic badge background
/// or syntax accent takes visual precedence over neutral text ink.
#[inline]
fn is_neutral_packed(color: PackedColor) -> bool {
    match color.tag() {
        PackedColor::TAG_INDEXED => {
            let idx = (color.raw_bits() & 0xFF) as u8;
            match idx {
                0 | 7 | 8 | 15 | 232..=255 => true,
                16..=231 => {
                    let n = idx - 16;
                    let r_i = n / 36;
                    let g_i = (n % 36) / 6;
                    let b_i = n % 6;
                    r_i == g_i && g_i == b_i
                }
                _ => false,
            }
        }
        PackedColor::TAG_RGB => {
            let raw = color.raw_bits() & 0x00FF_FFFF;
            let r = ((raw >> 16) & 0xFF) as u8;
            let g = ((raw >> 8) & 0xFF) as u8;
            let b = (raw & 0xFF) as u8;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            max_c - min_c < 36
        }
        // TAG_DEFAULT_FG, TAG_DEFAULT_BG, and any unrecognized tag are treated as neutral.
        _ => true,
    }
}

/// Maps non-neutral ANSI/indexed/RGB colors into representative [`RgbColor`] accents for the
/// minimap's backward-compatible `dominant_color` field. Default/neutral grayscale cells return
/// `None` so callers adapt them seamlessly to the active light/dark theme foreground.
#[inline]
fn ansi_color_to_minimap_rgb(color: AnsiColor) -> Option<RgbColor> {
    match color {
        AnsiColor::Spec(rgb) => Some(RgbColor::new(rgb.r, rgb.g, rgb.b)),
        AnsiColor::Indexed(idx) => xterm_256_accent_rgb(idx),
        AnsiColor::Named(named) => match named {
            NamedColor::Red | NamedColor::DimRed => Some(RgbColor::new(224, 108, 117)),
            NamedColor::BrightRed => Some(RgbColor::new(247, 118, 142)),
            NamedColor::Green | NamedColor::DimGreen => Some(RgbColor::new(152, 195, 121)),
            NamedColor::BrightGreen => Some(RgbColor::new(158, 206, 106)),
            NamedColor::Yellow | NamedColor::DimYellow => Some(RgbColor::new(229, 192, 123)),
            NamedColor::BrightYellow => Some(RgbColor::new(224, 175, 104)),
            NamedColor::Blue | NamedColor::DimBlue => Some(RgbColor::new(97, 175, 239)),
            NamedColor::BrightBlue => Some(RgbColor::new(122, 162, 247)),
            NamedColor::Magenta | NamedColor::DimMagenta => Some(RgbColor::new(198, 120, 221)),
            NamedColor::BrightMagenta => Some(RgbColor::new(187, 154, 247)),
            NamedColor::Cyan | NamedColor::DimCyan => Some(RgbColor::new(86, 182, 194)),
            NamedColor::BrightCyan => Some(RgbColor::new(125, 207, 255)),
            NamedColor::Black
            | NamedColor::DimBlack
            | NamedColor::BrightBlack
            | NamedColor::White
            | NamedColor::DimWhite
            | NamedColor::BrightWhite
            | NamedColor::Foreground
            | NamedColor::BrightForeground
            | NamedColor::DimForeground
            | NamedColor::Background
            | NamedColor::Cursor => None,
        },
    }
}

#[inline]
fn xterm_256_accent_rgb(idx: u8) -> Option<RgbColor> {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match idx {
        1 => Some(RgbColor::new(224, 108, 117)),
        2 => Some(RgbColor::new(152, 195, 121)),
        3 => Some(RgbColor::new(229, 192, 123)),
        4 => Some(RgbColor::new(97, 175, 239)),
        5 => Some(RgbColor::new(198, 120, 221)),
        6 => Some(RgbColor::new(86, 182, 194)),
        9 => Some(RgbColor::new(247, 118, 142)),
        10 => Some(RgbColor::new(158, 206, 106)),
        11 => Some(RgbColor::new(224, 175, 104)),
        12 => Some(RgbColor::new(122, 162, 247)),
        13 => Some(RgbColor::new(187, 154, 247)),
        14 => Some(RgbColor::new(125, 207, 255)),
        16..=231 => {
            let n = idx - 16;
            let r_i = n / 36;
            let g_i = (n % 36) / 6;
            let b_i = n % 6;
            // Neutral cube grays delegate to the active theme foreground.
            if r_i == g_i && g_i == b_i {
                return None;
            }
            Some(RgbColor::new(
                LEVELS[r_i as usize],
                LEVELS[g_i as usize],
                LEVELS[b_i as usize],
            ))
        }
        // Standard neutral ANSI (0, 7, 8, 15) and grayscale ramp (232..=255)
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::TerminalSize;
    use std::fmt::Write as _;

    struct TestHighlighter {
        rev: u64,
        enabled: bool,
        needle: &'static str,
        fg: RgbColor,
    }

    impl RowHighlighter for TestHighlighter {
        fn revision(&self) -> u64 {
            self.rev
        }

        fn is_enabled(&self) -> bool {
            self.enabled
        }

        fn highlight_row(
            &self,
            row_text: &str,
            col_map: Option<&[u16]>,
            out: &mut Vec<HighlightSpan>,
        ) {
            let mut offset = 0usize;
            while let Some(pos) = row_text[offset..].find(self.needle) {
                let b_start = offset + pos;
                let b_end = b_start + self.needle.len();
                let (c_start, c_end) = if let Some(map) = col_map {
                    (map[b_start], map[b_end])
                } else {
                    (
                        crate::engine::usize_to_u16_sat(b_start),
                        crate::engine::usize_to_u16_sat(b_end),
                    )
                };
                out.push(HighlightSpan::new(
                    c_start,
                    c_end,
                    HighlightStyle {
                        fg: Some(self.fg),
                        bold: true,
                        ..HighlightStyle::default()
                    },
                    0,
                ));
                offset = b_end;
            }
        }
    }

    #[test]
    fn sample_minimap_caches_by_generation_and_captures_color_and_occupancy() {
        let mut engine = TerminalEngine::new(TerminalSize::new(64, 8), 200);
        engine.process_bytes(b"\x1b[31mERROR: boom\x1b[0m\r\n        indented line\r\n");

        let snap1 = engine.sample_minimap(128);
        assert_eq!(snap1.total_lines, 8);
        assert_eq!(snap1.buckets.len(), 8);
        assert!(snap1.buckets[0].has_content);
        assert_ne!(snap1.buckets[0].occupancy_mask, 0);
        assert_eq!(
            snap1.buckets[0].dominant_color,
            Some(RgbColor::new(224, 108, 117))
        );
        // Second line starts at col 8 (bit 8 in 64-col grid), low bits 0..8 remain clear.
        assert!(snap1.buckets[1].has_content);
        assert_eq!(snap1.buckets[1].occupancy_mask & 0xFF, 0);
        assert_eq!(snap1.buckets[1].dominant_color, None);
        // Empty bottom row has no content.
        assert!(!snap1.buckets[7].has_content);
        assert_eq!(snap1.buckets[7].occupancy_mask, 0);

        // Second call at same content_generation hits cache (pointer-equal Arc).
        let snap2 = engine.sample_minimap(128);
        assert!(Arc::ptr_eq(&snap1, &snap2));

        // Mutation invalidates cache cleanly.
        engine.process_bytes(b"\x1b[38;2;10;200;50mgreen\x1b[0m\r\n");
        let snap3 = engine.sample_minimap(128);
        assert!(!Arc::ptr_eq(&snap1, &snap3));
        assert_eq!(snap3.generation, engine.generation());
    }

    #[test]
    fn sample_minimap_caps_buckets_on_large_scrollback() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 5_000);
        let mut payload = String::with_capacity(64 * 1024);
        for i in 0..3_000 {
            let _ = write!(payload, "row {i:04}: payload data 0123456789\r\n");
        }
        engine.process_bytes(payload.as_bytes());

        let snap = engine.sample_minimap(10_000);
        assert_eq!(snap.buckets.len(), MAX_MINIMAP_BUCKETS);
        assert_eq!(snap.total_lines, engine.history_len() + 24);
        assert_eq!(snap.buckets[0].abs_line, snap.abs_top_history_line);
        // Abs lines increase monotonically across strided buckets.
        for pair in snap.buckets.windows(2) {
            assert!(pair[1].abs_line > pair[0].abs_line);
        }
    }

    #[test]
    fn summarize_row_preserves_multi_color_runs_without_bridging_across_colors() {
        let mut engine = TerminalEngine::new(TerminalSize::new(64, 4), 100);
        // Red (0..5) + space (5) + default (6..12) + space (12) + cyan (13..18)
        engine.process_bytes(b"\x1b[31mERROR\x1b[0m middle \x1b[36mINFO!\x1b[0m");

        let snap = engine.sample_minimap(64);
        let runs = snap.buckets[0].runs();
        assert_eq!(runs.len(), 3, "expected 3 distinct runs, got {runs:?}");
        assert_eq!(runs[0].color, PackedColor::indexed(1));
        assert_eq!((runs[0].start_bin, runs[0].end_bin), (0, 5));
        assert_eq!(runs[1].color, PackedColor::DEFAULT_FG);
        assert_eq!((runs[1].start_bin, runs[1].end_bin), (6, 12));
        assert_eq!(runs[2].color, PackedColor::indexed(6));
        assert_eq!((runs[2].start_bin, runs[2].end_bin), (13, 18));
    }

    #[test]
    fn summarize_row_handles_bold_dim_256_truecolor_inverse_badges_and_neutral_bg() {
        let mut engine = TerminalEngine::new(TerminalSize::new(64, 8), 100);
        engine.process_bytes(
            concat!(
                "\x1b[1;31mBOLD\x1b[0m\r\n",
                "\x1b[2;32mDIM\x1b[0m\r\n",
                "\x1b[38;5;208m256!\x1b[0m\r\n",
                "\x1b[38;2;10;200;50mRGB!\x1b[0m\r\n",
                "\x1b[7;34mINV!\x1b[0m\r\n",
                "\x1b[30;42mPASS\x1b[0m\r\n",
                "hi\x1b[48;2;30;30;30m                    \x1b[0m",
            )
            .as_bytes(),
        );

        let snap = engine.sample_minimap(64);

        // Bold red
        let r0 = snap.buckets[0].runs();
        assert_eq!(r0[0].color, PackedColor::indexed(1));
        assert!(r0[0].is_bold());

        // Dim green
        let r1 = snap.buckets[1].runs();
        assert_eq!(r1[0].color, PackedColor::indexed(2));
        assert!(r1[0].is_dim());

        // xterm-256 indexed 208
        let r2 = snap.buckets[2].runs();
        assert_eq!(r2[0].color, PackedColor::indexed(208));

        // 24-bit truecolor RGB
        let r3 = snap.buckets[3].runs();
        assert_eq!(r3[0].color, PackedColor::rgb(RgbColor::new(10, 200, 50)));

        // Inverse video preserves fg color
        let r4 = snap.buckets[4].runs();
        assert_eq!(r4[0].color, PackedColor::indexed(4));

        // Chromatic badge (black text on green bg) surfaces green bg color
        let r5 = snap.buckets[5].runs();
        assert_eq!(r5[0].color, PackedColor::indexed(2));
        assert!(!r5[0].is_bg_only());

        // Neutral TUI background on trailing spaces does NOT pollute occupancy mask
        let r6 = snap.buckets[6].runs();
        assert_eq!(r6.len(), 1);
        assert_eq!((r6[0].start_bin, r6[0].end_bin), (0, 2));
        assert_eq!(snap.buckets[6].occupancy_mask, 0b11);
    }

    #[test]
    fn sample_minimap_integrates_highlighter_ascii_cjk_and_revision_cache() {
        let mut engine = TerminalEngine::new(TerminalSize::new(64, 4), 100);
        engine.process_bytes("status ERROR ok\r\n中文 ERROR 文本".as_bytes());

        let hl_red = TestHighlighter {
            rev: 1,
            enabled: true,
            needle: "ERROR",
            fg: RgbColor::new(248, 113, 113),
        };
        let snap1 = engine.sample_minimap_with_highlighter(64, Some(&hl_red));
        // ASCII row: "status " (0..7) + "ERROR" (7..12) + " ok" (13..15)
        let ascii_runs = snap1.buckets[0].runs();
        assert!(
            ascii_runs.iter().any(
                |r| r.color == PackedColor::rgb(RgbColor::new(248, 113, 113))
                    && r.start_bin == 7
                    && r.end_bin == 12
                    && r.is_bold()
            ),
            "expected highlighted ASCII ERROR run, got {ascii_runs:?}"
        );
        // CJK row: "中文" occupies cols 0..4, " " col 4, "ERROR" occupies cols 5..10
        let cjk_runs = snap1.buckets[1].runs();
        assert!(
            cjk_runs.iter().any(
                |r| r.color == PackedColor::rgb(RgbColor::new(248, 113, 113))
                    && r.start_bin == 5
                    && r.end_bin == 10
                    && r.is_bold()
            ),
            "expected highlighted CJK ERROR run at cols 5..10, got {cjk_runs:?}"
        );

        // Same revision hits cache.
        let snap2 = engine.sample_minimap_with_highlighter(64, Some(&hl_red));
        assert!(Arc::ptr_eq(&snap1, &snap2));

        // Bumping highlighter revision invalidates cache and reflects the new color.
        let hl_blue = TestHighlighter {
            rev: 2,
            enabled: true,
            needle: "ERROR",
            fg: RgbColor::new(56, 189, 248),
        };
        let snap3 = engine.sample_minimap_with_highlighter(64, Some(&hl_blue));
        assert!(!Arc::ptr_eq(&snap1, &snap3));
        assert!(
            snap3.buckets[0]
                .runs()
                .iter()
                .any(|r| r.color == PackedColor::rgb(RgbColor::new(56, 189, 248)))
        );
    }

    #[test]
    fn sample_minimap_scroll_preserves_cached_arc() {
        let mut engine = TerminalEngine::new(TerminalSize::new(64, 4), 200);
        for i in 0..40 {
            engine.process_bytes(format!("line {i:02}\r\n").as_bytes());
        }
        let before = engine.sample_minimap(64);
        engine.scroll_lines(10);
        assert_eq!(engine.display_offset(), 10);
        let after = engine.sample_minimap(64);
        assert!(Arc::ptr_eq(&before, &after));
    }

    #[test]
    fn build_minimap_runs_coalesces_rainbow_row_without_truncating_right_edge() {
        let mut engine = TerminalEngine::new(TerminalSize::new(64, 2), 50);
        let mut line = String::new();
        for i in 0..32 {
            let color = 31 + (i % 6);
            let _ = write!(line, "\x1b[{color}mAB");
        }
        line.push_str("\x1b[0m");
        engine.process_bytes(line.as_bytes());

        let snap = engine.sample_minimap(64);
        let runs = snap.buckets[0].runs();
        assert_ne!(runs, []);
        assert!(runs.len() <= MAX_MINIMAP_RUNS);
        assert_eq!(runs[0].start_bin, 0);
        assert_eq!(runs.last().unwrap().end_bin, 64);
    }

    #[test]
    fn incremental_minimap_matches_cold_compute_across_appends_stride_wraps_and_invalidation() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 16), 2_000);
        let mut seed = String::with_capacity(96 * 1024);
        for i in 0..2_100 {
            let color = if i % 7 == 0 {
                "\x1b[31m"
            } else if i % 5 == 0 {
                "\x1b[32m"
            } else {
                ""
            };
            let _ = write!(seed, "{color}line {i:05} payload abcdef\x1b[0m\r\n");
        }
        engine.process_bytes(seed.as_bytes());

        // Prime cache on saturated ring buffer.
        let initial = engine.sample_minimap(128);
        assert_eq!(*initial, engine.compute_minimap(128));

        // Append across multiple stride boundaries and verify bit-for-bit equality with cold compute.
        for step in 0..40 {
            let msg = format!("\x1b[36mappend step {step:02}\x1b[0m\r\n");
            engine.process_bytes(msg.as_bytes());
            let inc = engine.sample_minimap(128);
            let cold = engine.compute_minimap(128);
            assert_eq!(
                *inc, cold,
                "incremental minimap diverged from cold compute at step {step}"
            );
        }

        // In-place live screen edit updates live viewport bucket cleanly.
        engine.process_bytes(b"\r\x1b[33mLIVE_OVERWRITE_MARKER\x1b[0m");
        assert_eq!(*engine.sample_minimap(128), engine.compute_minimap(128));

        // Resize bumps layout_epoch and recomputes cleanly.
        engine.resize(TerminalSize::new(60, 16));
        assert_eq!(*engine.sample_minimap(128), engine.compute_minimap(128));

        // Alt-screen enter/exit and clear scrollback never serve stale scrollback buckets.
        engine.process_bytes(b"\x1b[?1049h\x1b[35mALT_SCREEN\x1b[0m");
        assert_eq!(*engine.sample_minimap(128), engine.compute_minimap(128));
        engine.process_bytes(b"\x1b[?1049l");
        assert_eq!(*engine.sample_minimap(128), engine.compute_minimap(128));
        engine.clear_scrollback();
        assert_eq!(*engine.sample_minimap(128), engine.compute_minimap(128));
    }

    #[test]
    fn incremental_minimap_never_reuses_blank_or_overwritten_live_screen_rows_scrolled_into_history()
     {
        // Exact reproduction of the blank-gap bug:
        // 1. Live screen has 40 rows; only the top 12 rows have text while rows 12..40 are empty.
        // 2. Minimap is sampled, caching empty buckets for live-screen rows 12..40.
        // 3. A burst of output fills rows 12..40 and scrolls them into scrollback.
        // 4. Subsequent incremental minimap MUST NOT reuse those old blank live-screen buckets!
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 40), 2_000);
        let mut initial = String::new();
        for i in 0..12 {
            let _ = write!(initial, "initial line {i:02} payload\r\n");
        }
        engine.process_bytes(initial.as_bytes());

        let primed = engine.sample_minimap(256);
        assert_eq!(primed.history_size, 0);
        assert_eq!(primed.buckets.len(), 40);
        assert!(primed.buckets[0..12].iter().all(|b| b.has_content));
        assert!(primed.buckets[12..40].iter().all(|b| !b.has_content));

        // Now burst 80 dense lines so rows 12..40 get written AND scrolled into history.
        let mut burst = String::new();
        for i in 0..80 {
            let _ = write!(
                burst,
                "\x1b[32mburst output line {i:03} ##########\x1b[0m\r\n"
            );
        }
        engine.process_bytes(burst.as_bytes());

        let inc = engine.sample_minimap(256);
        let cold = engine.compute_minimap(256);
        assert_eq!(
            *inc, cold,
            "incremental minimap must match cold compute after live rows scroll into history"
        );
        // Every line 0..92 (all written lines before the final blank cursor row) must have content;
        // zero blank gap in the middle!
        let written_rows = 12 + 80;
        assert!(
            inc.buckets[..written_rows].iter().all(|b| b.has_content),
            "unexpected blank gap in middle of minimap: empty indices = {:?}",
            inc.buckets[..written_rows]
                .iter()
                .enumerate()
                .filter(|(_, b)| !b.has_content)
                .map(|(i, _)| i)
                .collect::<Vec<_>>()
        );

        // Overwrite a live-screen row in-place (e.g. progress bar) BEFORE scrolling it into history.
        let mut engine2 = TerminalEngine::new(TerminalSize::new(64, 8), 200);
        engine2.process_bytes(b"row0\r\n\x1b[31mOLD_RED_SPINNER\x1b[0m");
        let _ = engine2.sample_minimap(64);
        // Overwrite row 1 with green text, then scroll past the viewport so row 1 enters scrollback.
        engine2.process_bytes(b"\r\x1b[2K\x1b[32mFINAL_GREEN_DONE\x1b[0m\r\n");
        for i in 0..16 {
            engine2.process_bytes(format!("tail {i:02}\r\n").as_bytes());
        }
        let inc2 = engine2.sample_minimap(64);
        let cold2 = engine2.compute_minimap(64);
        assert_eq!(*inc2, cold2);
        assert_eq!(
            inc2.buckets[1].runs()[0].color,
            PackedColor::indexed(2),
            "scrolled-in row must reflect its overwritten green ink, not stale cached red"
        );
    }

    #[test]
    fn incremental_minimap_invalidates_across_vt_ris_reset_and_csi_clear_sequences() {
        let mut engine = TerminalEngine::new(TerminalSize::new(64, 10), 500);
        let mut red_payload = String::new();
        for i in 0..80 {
            let _ = write!(red_payload, "\x1b[31mPRE_RESET_RED_{i:03}\x1b[0m\r\n");
        }
        engine.process_bytes(red_payload.as_bytes());
        let before = engine.sample_minimap(256);
        assert!(before.history_size >= 70);

        // VT RIS (`\x1bc`) followed immediately by more lines than before in a single burst:
        // layout_epoch must bump so pre-reset red scrollback buckets are never reused.
        let mut post_ris = String::from("\x1bc");
        for i in 0..100 {
            let _ = write!(post_ris, "\x1b[32mPOST_RIS_GREEN_{i:03}\x1b[0m\r\n");
        }
        engine.process_bytes(post_ris.as_bytes());
        let after_ris = engine.sample_minimap(256);
        assert_eq!(*after_ris, engine.compute_minimap(256));
        assert!(
            after_ris.buckets[..99]
                .iter()
                .all(|b| b.has_content && b.runs()[0].color == PackedColor::indexed(2)),
            "pre-RIS red buckets leaked into post-RIS minimap"
        );

        // CSI 3 J (clear scrollback) + burst in a single packet must invalidate cleanly.
        let mut post_3j = String::from("\x1b[3J\x1b[H\x1b[2J");
        for i in 0..120 {
            let _ = write!(post_3j, "\x1b[36mPOST_3J_CYAN_{i:03}\x1b[0m\r\n");
        }
        engine.process_bytes(post_3j.as_bytes());
        let after_3j = engine.sample_minimap(256);
        assert_eq!(*after_3j, engine.compute_minimap(256));
        assert!(
            after_3j.buckets[..after_3j.buckets.len().saturating_sub(2)]
                .iter()
                .all(|b| b.has_content),
            "blank gap after CSI 3J + CSI 2J clear burst"
        );

        // CSI 2 J (`Ctrl+L` viewport clear) followed by new output must keep exact parity.
        let mut post_2j = String::from("\x1b[2J\x1b[H");
        for i in 0..40 {
            let _ = write!(post_2j, "\x1b[33mPOST_2J_YELLOW_{i:03}\x1b[0m\r\n");
        }
        engine.process_bytes(post_2j.as_bytes());
        assert_eq!(*engine.sample_minimap(256), engine.compute_minimap(256));

        // Same RIS reset inside DEC Mode 2026 synchronized update flushed via force_flush.
        let mut sync_ris = String::from("\x1b[?2026h\x1bc");
        for i in 0..60 {
            let _ = write!(sync_ris, "\x1b[34mSYNC_BLUE_{i:03}\x1b[0m\r\n");
        }
        engine.process_bytes(sync_ris.as_bytes());
        assert!(engine.force_flush_sync_update());
        let after_sync = engine.sample_minimap(256);
        assert_eq!(*after_sync, engine.compute_minimap(256));
        assert!(
            after_sync.buckets[..59]
                .iter()
                .all(|b| b.has_content && b.runs()[0].color == PackedColor::indexed(4))
        );
    }

    #[test]
    fn strided_minimap_avoids_blank_aliasing_on_alternating_lines_with_exact_cache_parity() {
        // Every even line is blank and every odd line has text: pure point-sampling at even
        // stride multiples would render the entire region completely blank!
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 20), 2_000);
        let mut alternating = String::with_capacity(64 * 1024);
        for i in 0..500 {
            let _ = write!(alternating, "\r\nodd content row {i:04} ########\r\n");
        }
        engine.process_bytes(alternating.as_bytes());

        // Test mixed 1..2 line spans (stride == 1) and strided downsampling (stride == 2, 3, 4, 8).
        for max_buckets in [600usize, 500, 400, 300, 250, 128] {
            let inc = engine.sample_minimap(max_buckets);
            let cold = engine.compute_minimap(max_buckets);
            assert_eq!(
                *inc, cold,
                "incremental vs cold mismatch at max_buckets={max_buckets}"
            );
            // Exclude the very last cursor row (always empty after trailing \r\n).
            let check_len = inc.buckets.len().saturating_sub(2);
            let empty_count = inc.buckets[..check_len]
                .iter()
                .filter(|b| !b.has_content)
                .count();
            if inc.total_lines >= inc.buckets.len() * 2 {
                // Every bucket spans >= 2 lines, so every bucket covers at least one odd text row.
                assert_eq!(
                    empty_count, 0,
                    "expected zero aliased blank buckets for alternating content at max_buckets={max_buckets}, got {empty_count}"
                );
            } else {
                // When `buckets < total_lines < 2 * buckets`, only single-line buckets that land
                // strictly on an isolated blank line may remain empty; every 2-line bucket must
                // surface its non-empty neighbor.
                let single_line_buckets = inc.buckets.len() * 2 - inc.total_lines;
                assert!(
                    empty_count <= single_line_buckets,
                    "expected at most {single_line_buckets} isolated single-blank buckets at max_buckets={max_buckets}, got {empty_count}"
                );
            }
        }

        // Incremental appends across stride boundaries & ring-buffer eviction remain bit-exact.
        let mut evict_engine = TerminalEngine::new(TerminalSize::new(80, 16), 300);
        for step in 0..360 {
            if step % 2 == 0 {
                evict_engine.process_bytes(b"\r\n");
            } else {
                evict_engine.process_bytes(format!("alt step {step:04}\r\n").as_bytes());
            }
            if step % 7 == 0 {
                let inc = evict_engine.sample_minimap(100);
                let cold = evict_engine.compute_minimap(100);
                assert_eq!(*inc, cold, "diverged during eviction wrap at step {step}");
            }
        }
    }

    #[test]
    fn narrow_pane_horizontal_binning_fills_contiguous_bars_without_dotted_gaps() {
        let mut engine = TerminalEngine::new(TerminalSize::new(20, 4), 100);
        engine.process_bytes("HELLO WORLD\r\n中文AB".as_bytes());

        let snap = engine.sample_minimap(64);
        // "HELLO" (cols 0..5) spans bins 0..16 continuously with zero dotted gaps.
        let runs0 = snap.buckets[0].runs();
        assert_eq!(runs0.len(), 2, "expected 2 solid word runs, got {runs0:?}");
        assert_eq!((runs0[0].start_bin, runs0[0].end_bin), (0, 16));
        assert_eq!(snap.buckets[0].occupancy_mask & 0xFFFF, 0xFFFF);

        // Wide CJK + ASCII on row 1 ("中文AB" = cols 0..6) fills bins 0..19 solidly.
        let runs1 = snap.buckets[1].runs();
        assert_eq!(runs1.len(), 1, "expected 1 contiguous run, got {runs1:?}");
        assert_eq!((runs1[0].start_bin, runs1[0].end_bin), (0, 19));
    }

    #[test]
    fn collapsed_command_block_keeps_minimap_consistent_and_gap_free() {
        let mut engine = TerminalEngine::new(TerminalSize::new(64, 12), 400);
        let mut payload = String::from("\x1b]133;A\x07$ \x1b]133;B\x07seq 1 40\r\n\x1b]133;C\x07");
        for i in 1..=40 {
            let _ = write!(payload, "block output {i:02}\r\n");
        }
        payload.push_str("\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07");
        engine.process_bytes(payload.as_bytes());

        let before = engine.sample_minimap(128);
        assert_eq!(*before, engine.compute_minimap(128));
        assert!(before.buckets[..41].iter().all(|b| b.has_content));

        let block_id = engine.command_blocks()[0].id;
        assert!(engine.toggle_block_collapsed(block_id));
        let collapsed = engine.sample_minimap(128);
        assert_eq!(*collapsed, engine.compute_minimap(128));
        assert!(collapsed.buckets[..41].iter().all(|b| b.has_content));
    }
}
