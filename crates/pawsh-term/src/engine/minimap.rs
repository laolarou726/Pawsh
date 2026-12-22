//! Strided `O(max_buckets <= 512)` terminal scrollback & viewport minimap sampler.
//!
//! Zero work is performed unless minimap mode is explicitly enabled. When active, even a
//! 250,000-line scrollback buffer touches at most 512 sampled rows (< 50 us), producing a
//! compact `Arc<MinimapSnapshot>` cached by `(content_generation, max_buckets, highlight_rev)`
//! so scrolling and dragging hit the cache in O(1).

use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags as AlacFlags, LineLength};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor};
use pawsh_core::{
    HighlightSpan, HighlightStyle, MAX_MINIMAP_RUNS, MINIMAP_RUN_BG_ONLY, MINIMAP_RUN_BOLD,
    MINIMAP_RUN_DIM, MinimapBucket, MinimapRun, MinimapSnapshot, PackedColor, RgbColor,
    RowHighlighter,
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

#[derive(Clone, Copy, Default)]
struct BinSample {
    occupied: bool,
    priority: u8,
    color: PackedColor,
    flags: u8,
}

impl BinSample {
    #[inline]
    fn record(&mut self, color: PackedColor, flags: u8, priority: u8) {
        if !self.occupied || priority > self.priority {
            self.occupied = true;
            self.priority = priority;
            self.color = color;
            self.flags = flags;
        }
    }
}

impl TerminalEngine {
    /// Returns a cached strided [`MinimapSnapshot`] covering retained scrollback + live grid.
    ///
    /// Cache key is `(self.content_generation, max_buckets.clamp(1, MAX_MINIMAP_BUCKETS), 0)`,
    /// so repeated UI frames or viewport scrolling return an `Arc::clone` in O(1).
    pub fn sample_minimap(&mut self, max_buckets: usize) -> Arc<MinimapSnapshot> {
        self.sample_minimap_with_highlighter(max_buckets, None)
    }

    /// Returns a cached strided [`MinimapSnapshot`] incorporating an optional active
    /// [`RowHighlighter`]. Cache key is `(content_generation, clamped_max_buckets, highlight_rev)`.
    pub fn sample_minimap_with_highlighter(
        &mut self,
        max_buckets: usize,
        highlighter: Option<&dyn RowHighlighter>,
    ) -> Arc<MinimapSnapshot> {
        let clamped = max_buckets.clamp(1, MAX_MINIMAP_BUCKETS);
        let active_hl = highlighter.filter(|h| h.is_enabled());
        let highlight_rev = active_hl.map_or(0, |h| h.revision().max(1));

        if let Some((cached_content_gen, cached_max, cached_hl_rev, ref snap)) = self.cached_minimap
            && cached_content_gen == self.content_generation
            && cached_max == clamped
            && cached_hl_rev == highlight_rev
        {
            return Arc::clone(snap);
        }
        let snap = Arc::new(self.compute_minimap_with_highlighter(clamped, active_hl));
        self.cached_minimap = Some((
            self.content_generation,
            clamped,
            highlight_rev,
            Arc::clone(&snap),
        ));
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
        let grid = self.term.grid();
        let history_size = grid.history_size();
        let screen_rows = grid.screen_lines();
        let total_lines = history_size.saturating_add(screen_rows);
        let cols = grid.columns().max(1);
        let abs_top_history_line = self.abs_tracker.oldest_retained_abs_line(history_size);

        if total_lines == 0 {
            return MinimapSnapshot {
                total_lines: 0,
                history_size,
                screen_rows,
                abs_top_history_line,
                buckets: Arc::from([]),
                generation: self.generation,
            };
        }

        let active_hl = highlighter.filter(|h| h.is_enabled());
        let mut scratch = active_hl.map(|_| HighlightScratch::new(cols));

        let bucket_count = total_lines.min(clamped);
        let mut buckets = Vec::with_capacity(bucket_count);
        let history_i32 = super::usize_to_i32_sat(history_size);

        for b in 0..bucket_count {
            let line_offset = if total_lines <= bucket_count {
                b
            } else {
                // Distribute sampled rows evenly across `[0, total_lines)`.
                (b * total_lines) / bucket_count
            };
            let grid_line = Line(super::usize_to_i32_sat(line_offset) - history_i32);
            let abs_line = abs_top_history_line.saturating_add(line_offset as u64);
            let row = &grid[grid_line];
            buckets.push(summarize_row(
                row,
                cols,
                abs_line,
                active_hl,
                scratch.as_mut(),
            ));
        }

        MinimapSnapshot {
            total_lines,
            history_size,
            screen_rows,
            abs_top_history_line,
            buckets: Arc::from(buckets),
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

        let bit = ((col * MINIMAP_BINS) / cols).min(MINIMAP_BINS - 1);
        mask |= 1u64 << bit;
        bins[bit].record(sample_color, sample_flags, priority);

        if cell.flags.contains(AlacFlags::WIDE_CHAR) && col + 1 < cols {
            let bit2 = (((col + 1) * MINIMAP_BINS) / cols).min(MINIMAP_BINS - 1);
            mask |= 1u64 << bit2;
            bins[bit2].record(sample_color, sample_flags, priority);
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
    let mut eff = *bins;
    for b in 1..(MINIMAP_BINS - 1) {
        if !eff[b].occupied
            && eff[b - 1].occupied
            && eff[b + 1].occupied
            && eff[b - 1].color == eff[b + 1].color
            && eff[b - 1].flags == eff[b + 1].flags
        {
            eff[b] = eff[b - 1];
        }
    }

    let mut raw = [MinimapRun::default(); MINIMAP_BINS];
    let mut raw_len = 0usize;
    let mut i = 0usize;
    while i < MINIMAP_BINS {
        if !eff[i].occupied {
            i += 1;
            continue;
        }
        let color = eff[i].color;
        let flags = eff[i].flags;
        let start = i;
        i += 1;
        while i < MINIMAP_BINS && eff[i].occupied && eff[i].color == color && eff[i].flags == flags
        {
            i += 1;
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
}
