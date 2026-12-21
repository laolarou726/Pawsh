//! Strided `O(max_buckets <= 512)` terminal scrollback & viewport minimap sampler.
//!
//! Zero work is performed unless minimap mode is explicitly enabled. When active, even a
//! 250,000-line scrollback buffer touches at most 512 sampled rows (< 50 us), producing a
//! compact `Arc<MinimapSnapshot>` (~12 KiB) cached by `(engine_generation, max_buckets)`.

use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags as AlacFlags, LineLength};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor};
use pawsh_core::{MinimapBucket, MinimapSnapshot, RgbColor};

use super::TerminalEngine;

/// Hard upper bound on sampled vertical buckets per minimap snapshot.
pub const MAX_MINIMAP_BUCKETS: usize = 512;

impl TerminalEngine {
    /// Returns a cached strided [`MinimapSnapshot`] covering retained scrollback + live grid.
    ///
    /// Cache key is `(self.generation, max_buckets.clamp(1, MAX_MINIMAP_BUCKETS))`, so
    /// repeated UI frames without terminal mutations return an `Arc::clone` in O(1).
    pub fn sample_minimap(&mut self, max_buckets: usize) -> Arc<MinimapSnapshot> {
        let clamped = max_buckets.clamp(1, MAX_MINIMAP_BUCKETS);
        if let Some((cached_gen, cached_max, ref snap)) = self.cached_minimap
            && cached_gen == self.generation
            && cached_max == clamped
        {
            return Arc::clone(snap);
        }
        let snap = Arc::new(self.compute_minimap(clamped));
        self.cached_minimap = Some((self.generation, clamped, Arc::clone(&snap)));
        snap
    }

    /// Computes a fresh strided [`MinimapSnapshot`] without mutating the engine cache.
    pub fn compute_minimap(&self, max_buckets: usize) -> MinimapSnapshot {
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

        let bucket_count = total_lines.min(clamped);
        let mut buckets = Vec::with_capacity(bucket_count);

        for b in 0..bucket_count {
            let line_offset = if total_lines <= bucket_count {
                b
            } else {
                // Distribute sampled rows evenly across `[0, total_lines)`.
                (b * total_lines) / bucket_count
            };
            let grid_line = Line(line_offset as i32 - history_size as i32);
            let abs_line = abs_top_history_line.saturating_add(line_offset as u64);
            let row = &grid[grid_line];
            buckets.push(summarize_row(row, cols, abs_line));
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

/// Compresses a single terminal row into a 64-bit column occupancy mask and Boyer-Moore
/// dominant accent foreground color (0 heap allocations).
fn summarize_row(row: &Row<Cell>, cols: usize, abs_line: u64) -> MinimapBucket {
    let occupied = row.line_length().0.min(cols);
    if occupied == 0 {
        return MinimapBucket {
            abs_line,
            occupancy_mask: 0,
            dominant_color: None,
            has_content: false,
        };
    }

    let mut mask = 0u64;
    let mut dom_color: Option<RgbColor> = None;
    let mut dom_votes: u32 = 0;

    for col in 0..occupied {
        let cell = &row[Column(col)];
        if cell
            .flags
            .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }

        let has_bg = !matches!(cell.bg, AnsiColor::Named(NamedColor::Background));
        let has_glyph = cell.c != ' ' && cell.c != '\0';
        if !has_glyph && !has_bg {
            continue;
        }

        let bit = ((col * 64) / cols).min(63);
        mask |= 1u64 << bit;
        if cell.flags.contains(AlacFlags::WIDE_CHAR) && col + 1 < cols {
            let bit2 = (((col + 1) * 64) / cols).min(63);
            mask |= 1u64 << bit2;
        }

        let sample_color = if has_glyph {
            ansi_color_to_minimap_rgb(cell.fg).or_else(|| ansi_color_to_minimap_rgb(cell.bg))
        } else {
            ansi_color_to_minimap_rgb(cell.bg)
        };

        if let Some(rgb) = sample_color {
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

    MinimapBucket {
        abs_line,
        occupancy_mask: mask,
        dominant_color: dom_color,
        has_content: mask != 0,
    }
}

/// Maps non-neutral ANSI/indexed/RGB colors into representative [`RgbColor`] accents for the
/// minimap. Default/neutral grayscale cells return `None` so the minimap renderer adapts
/// them seamlessly to the active light/dark theme foreground.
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

        // Second call at same generation hits cache (pointer-equal Arc).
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
}
