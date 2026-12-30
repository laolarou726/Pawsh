use std::cmp;
use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{BidirectionalIterator, Dimensions, GridCell};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags as AlacFlags;
use alacritty_terminal::vte::ansi::{
    Attr, CharsetIndex, ClearMode, CursorShape as AnsiCursorShape, CursorStyle as AnsiCursorStyle,
    Handler, Hyperlink, KeyboardModes, KeyboardModesApplyBehavior, LineClearMode, Mode,
    ModifyOtherKeys, NamedPrivateMode, PrivateMode, Rgb, ScpCharPath, ScpUpdateMode,
    StandardCharset, TabulationClearMode,
};
use pawsh_core::CapturedPromptCommand;

use super::heuristics::{
    extract_cwd_hint_from_prompt_prefix, find_heuristic_prompt_split,
    looks_like_masked_secret_input,
};
use super::parser::{
    KeyboardProtocolState, convert_vte_keyboard_modes, convert_vte_modify_other_keys,
};
use super::reflow::PreAltPrimaryState;
use super::tracker::CommandBlockTracker;
use crate::engine::line_timestamps::LineTimestampStore;

/// Maximum time an armed non-OSC-133 prompt submission waits for its remote/local PTY echo
/// linefeed before expiring cleanly without capturing anything.
const PENDING_PROMPT_CAPTURE_TTL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
struct PendingPromptCapture {
    prompt_start_abs_line: u64,
    cwd_hint: Option<String>,
    input_started_with_space: bool,
    armed_at: Instant,
}

/// Echo-verified non-OSC-133 prompt command capture state.
///
/// Armed on interactive `Enter` ONLY when the cursor rests on a verified shell prompt (never
/// on password, confirmation, or REPL prompts, and never on alternate screen), then committed
/// inside [`TermProxy`] right as the PTY echoes the line and advances via `linefeed` / `newline`
/// (or immediately before screen clear / alt-screen swap). Because command text is extracted
/// strictly from echoed terminal grid cells, `stty -echo` / `read -s` / `sudo` passwords are
/// physically impossible to capture.
#[derive(Default)]
pub(crate) struct PromptCommandCaptureState {
    pending: Option<PendingPromptCapture>,
    captured: Vec<CapturedPromptCommand>,
}

impl PromptCommandCaptureState {
    #[inline(always)]
    pub(crate) fn is_armed(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn arm(
        &mut self,
        prompt_start_abs_line: u64,
        cwd_hint: Option<String>,
        input_started_with_space: bool,
    ) {
        self.pending = Some(PendingPromptCapture {
            prompt_start_abs_line,
            cwd_hint,
            input_started_with_space,
            armed_at: Instant::now(),
        });
    }

    #[inline]
    pub(crate) fn cancel(&mut self) {
        self.pending = None;
    }

    pub(crate) fn clear_all(&mut self) {
        self.pending = None;
        self.captured.clear();
    }

    pub(crate) fn take_captured(&mut self) -> Vec<CapturedPromptCommand> {
        if self.captured.is_empty() {
            Vec::new()
        } else {
            std::mem::take(&mut self.captured)
        }
    }

    #[inline(never)]
    pub(crate) fn commit_on_linefeed<T: EventListener>(
        &mut self,
        term: &Term<T>,
        tracker: &AbsLineTracker,
    ) {
        self.commit_impl(term, tracker, true);
    }

    #[inline(never)]
    pub(crate) fn commit_before_erase<T: EventListener>(
        &mut self,
        term: &Term<T>,
        tracker: &AbsLineTracker,
    ) {
        self.commit_impl(term, tracker, false);
    }

    #[inline(never)]
    pub(crate) fn commit_if_erasing_prompt<T: EventListener>(
        &mut self,
        term: &Term<T>,
        tracker: &AbsLineTracker,
        erased_from_abs: u64,
    ) {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| erased_from_abs <= p.prompt_start_abs_line)
        {
            self.commit_impl(term, tracker, false);
        }
    }

    #[inline(never)]
    fn commit_impl<T: EventListener>(
        &mut self,
        term: &Term<T>,
        tracker: &AbsLineTracker,
        require_cursor_on_prompt: bool,
    ) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        if pending.armed_at.elapsed() > PENDING_PROMPT_CAPTURE_TTL {
            return;
        }

        let grid = term.grid();
        let cols = grid.columns();
        if cols == 0 {
            return;
        }
        let min_line = -super::super::usize_to_i32_sat(grid.history_size());
        let max_line = super::super::usize_to_i32_sat(grid.screen_lines()) - 1;

        let start_abs = pending.prompt_start_abs_line;
        let walk_from = if require_cursor_on_prompt {
            let cursor = grid.cursor.point;
            let cur_abs = tracker.line_to_abs(cursor.line);
            if cur_abs < start_abs {
                return;
            }
            if cur_abs > start_abs {
                if cur_abs - start_abs > 16 {
                    return;
                }
                for abs in start_abs..cur_abs {
                    let Some(gl) = tracker.abs_to_line(abs) else {
                        return;
                    };
                    if gl.0 < min_line
                        || gl.0 > max_line
                        || !grid[gl][Column(cols - 1)]
                            .flags
                            .contains(AlacFlags::WRAPLINE)
                    {
                        return;
                    }
                }
            }
            cur_abs
        } else {
            start_abs
        };

        // Walk forward across any remaining soft-wrapped continuation rows of the command line.
        let max_abs = tracker.abs_line_zero + grid.screen_lines().saturating_sub(1) as u64;
        let max_walk = (start_abs + 16).min(max_abs);
        let mut end_abs = walk_from;
        while end_abs < max_walk {
            let Some(gl) = tracker.abs_to_line(end_abs) else {
                break;
            };
            if gl.0 < min_line
                || gl.0 > max_line
                || !grid[gl][Column(cols - 1)]
                    .flags
                    .contains(AlacFlags::WRAPLINE)
            {
                break;
            }
            end_abs += 1;
        }

        // Extract the full echoed logical line from `(start_abs, 0)` through `end_abs`.
        let mut full_line = String::new();
        for abs in start_abs..=end_abs {
            let Some(gl) = tracker.abs_to_line(abs) else {
                continue;
            };
            if gl.0 < min_line || gl.0 > max_line {
                continue;
            }
            let row = &grid[gl];
            let mut row_text = String::with_capacity(cols);
            for col in 0..cols {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                row_text.push(cell.c);
                if let Some(zerowidth) = cell.zerowidth() {
                    for &zw in zerowidth {
                        row_text.push(zw);
                    }
                }
            }
            let wrapped =
                abs < end_abs && row[Column(cols - 1)].flags.contains(AlacFlags::WRAPLINE);
            if wrapped {
                full_line.push_str(&row_text);
            } else {
                full_line.push_str(row_text.trim_end_matches(' '));
            }
        }

        let Some((delim, after)) = find_heuristic_prompt_split(&full_line) else {
            return;
        };

        let mut after_prompt = &full_line[after..];

        // On a single non-wrapped row, strip any right-aligned RPROMPT text flush against the
        // right margin separated by >= 4 blank cells so RPROMPT clocks/status never leak into
        // captured commands (and blank Enter with RPROMPT stays empty).
        if end_abs == start_abs
            && let Some(gl) = tracker.abs_to_line(start_abs)
            && gl.0 >= min_line
            && gl.0 <= max_line
        {
            let row = &grid[gl];
            let mut last_non_blank_col = None;
            for col in (0..cols).rev() {
                let cell = &row[Column(col)];
                if cell.c != ' '
                    && !cell.flags.intersects(
                        AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER,
                    )
                {
                    last_non_blank_col = Some(col);
                    break;
                }
            }
            if last_non_blank_col.is_some_and(|c| c + 2 >= cols)
                && let Some(gap_idx) = after_prompt.find("    ")
            {
                after_prompt = &after_prompt[..gap_idx];
            }
        }

        let started_with_space = after_prompt.starts_with(' ') || pending.input_started_with_space;
        let trimmed = after_prompt.trim();
        if trimmed.is_empty() || looks_like_masked_secret_input(trimmed) {
            return;
        }

        let cwd = extract_cwd_hint_from_prompt_prefix(&full_line[..delim]).or(pending.cwd_hint);
        self.captured.push(CapturedPromptCommand {
            command: trimmed.to_string(),
            started_with_space,
            cwd,
        });
    }
}

/// Sentinel origin value in [`ViewportScrollTracker::row_origin`] indicating a viewport row
/// was mutated or newly blanked since the last synchronized snapshot and must be rebuilt.
pub(crate) const DIRTY_VIEWPORT_ROW: u16 = u16::MAX;

/// Exact per-row origin & dirty tracker for `display_offset == 0` live viewports (including
/// alternate-screen TUI scrolling via `DECSTBM`, `scroll_up`, `scroll_down`, `reverse_index`,
/// `insert_blank_lines`, and `delete_lines`).
///
/// Each slot `row_origin[r]` stores either:
/// - `src < rows`: live row `r` is byte-for-byte identical to row `src` from the previous
///   synchronized snapshot and its `Arc<TerminalRow>` can be reused verbatim, or
/// - [`DIRTY_VIEWPORT_ROW`]: row `r` was mutated or freshly blanked and must be rebuilt.
#[derive(Clone, Debug)]
pub(crate) struct ViewportScrollTracker {
    pub(crate) row_origin: Vec<u16>,
    pub(crate) valid: bool,
    pub(crate) any_shifted: bool,
}

impl ViewportScrollTracker {
    pub(crate) fn new(screen_lines: usize) -> Self {
        Self {
            row_origin: Vec::with_capacity(screen_lines),
            valid: false,
            any_shifted: false,
        }
    }

    #[inline]
    pub(crate) fn is_valid_for(&self, rows: usize) -> bool {
        self.valid && self.row_origin.len() == rows
    }

    #[inline]
    pub(crate) fn invalidate(&mut self) {
        self.valid = false;
        self.any_shifted = false;
    }

    #[inline]
    pub(crate) fn reset(&mut self, rows: usize) {
        if rows >= usize::from(DIRTY_VIEWPORT_ROW) {
            self.row_origin.clear();
            self.valid = false;
            self.any_shifted = false;
            return;
        }
        self.row_origin.clear();
        self.row_origin.reserve(rows);
        for r in 0..rows {
            self.row_origin
                .push(u16::try_from(r).unwrap_or(DIRTY_VIEWPORT_ROW));
        }
        self.valid = true;
        self.any_shifted = false;
    }

    #[inline(always)]
    pub(crate) fn mark_row_dirty(&mut self, line: i32) {
        if !self.valid {
            return;
        }
        if let Ok(r) = usize::try_from(line)
            && let Some(slot) = self.row_origin.get_mut(r)
        {
            *slot = DIRTY_VIEWPORT_ROW;
        }
    }

    #[inline]
    pub(crate) fn mark_range_dirty(&mut self, start: i32, end_excl: i32) {
        if !self.valid {
            return;
        }
        let len = self.row_origin.len();
        let s = usize::try_from(start.max(0)).unwrap_or(0).min(len);
        let e = usize::try_from(end_excl.max(0)).unwrap_or(0).min(len);
        if s < e {
            self.row_origin[s..e].fill(DIRTY_VIEWPORT_ROW);
        }
    }

    #[inline]
    pub(crate) fn scroll_region_up(&mut self, top: i32, bottom: i32, count: usize) {
        if !self.valid || count == 0 {
            return;
        }
        let len = self.row_origin.len();
        let (Ok(t), Ok(b)) = (usize::try_from(top), usize::try_from(bottom)) else {
            self.invalidate();
            return;
        };
        if t >= b || b > len {
            self.invalidate();
            return;
        }
        let region_len = b - t;
        let shift = count.min(region_len);
        self.any_shifted = true;
        if shift == region_len {
            self.row_origin[t..b].fill(DIRTY_VIEWPORT_ROW);
            return;
        }
        self.row_origin[t..b].rotate_left(shift);
        self.row_origin[(b - shift)..b].fill(DIRTY_VIEWPORT_ROW);
    }

    #[inline]
    pub(crate) fn scroll_region_down(&mut self, top: i32, bottom: i32, count: usize) {
        if !self.valid || count == 0 {
            return;
        }
        let len = self.row_origin.len();
        let (Ok(t), Ok(b)) = (usize::try_from(top), usize::try_from(bottom)) else {
            self.invalidate();
            return;
        };
        if t >= b || b > len {
            self.invalidate();
            return;
        }
        let region_len = b - t;
        let shift = count.min(region_len);
        self.any_shifted = true;
        if shift == region_len {
            self.row_origin[t..b].fill(DIRTY_VIEWPORT_ROW);
            return;
        }
        self.row_origin[t..b].rotate_right(shift);
        self.row_origin[t..(t + shift)].fill(DIRTY_VIEWPORT_ROW);
    }
}

/// Exact scroll-region and scroll-off tracking state synchronized with `alacritty_terminal::Term`.
#[derive(Clone, Debug)]
pub(crate) struct AbsLineTracker {
    /// Monotonic absolute line coordinate of grid `Line(0)` (top of active viewport).
    pub(crate) abs_line_zero: u64,
    /// Current scrolling region `[scroll_region_top, scroll_region_bottom)` in grid lines.
    pub(crate) scroll_region_top: i32,
    pub(crate) scroll_region_bottom: i32,
    /// Set when `reset_state()` was triggered via VT RIS escape inside `process_bytes`.
    pub(crate) saw_reset: bool,
    /// Set when `clear_screen(ClearMode::Saved)` was triggered via CSI 3 J.
    pub(crate) saw_clear_saved: bool,
    /// Set when `clear_screen(ClearMode::All)` was triggered on primary screen (e.g. `Ctrl+L`).
    pub(crate) saw_clear_all: bool,
    /// Set when `clear_screen(ClearMode::All)` was triggered on the alternate screen.
    pub(crate) saw_alt_clear_all: bool,
    /// Minimum monotonic absolute line touched since the last synchronized snapshot
    /// (seeded to the cursor's absolute line on snapshot sync and lowered whenever cursor
    /// motion moves upward, enabling exact O(dirty) live scroll-up row rotation).
    pub(crate) min_dirty_abs_line: u64,
    /// Set whenever a non-monotonic or partial-region grid mutation (DECSTBM, `scroll_down`,
    /// `reverse_index`, `insert_blank_lines`, `delete_lines`, `clear_screen`, `decaln`,
    /// alt-screen swap, reset, or resize) prevents safe live scroll-up row rotation.
    pub(crate) live_scroll_invalidated: bool,
    /// Exact row-permutation and dirty tracker covering both primary and alternate screens
    /// (including `DECSTBM` scroll regions, `scroll_down`, `reverse_index`, `IL`, and `DL`).
    pub(crate) viewport: ViewportScrollTracker,
}

impl AbsLineTracker {
    pub(crate) fn new(screen_lines: usize) -> Self {
        Self {
            abs_line_zero: 0,
            scroll_region_top: 0,
            scroll_region_bottom: super::super::usize_to_i32_sat(screen_lines),
            saw_reset: false,
            saw_clear_saved: false,
            saw_clear_all: false,
            saw_alt_clear_all: false,
            min_dirty_abs_line: 0,
            live_scroll_invalidated: true,
            viewport: ViewportScrollTracker::new(screen_lines),
        }
    }

    #[inline]
    pub(crate) fn on_vertical_resize(
        &mut self,
        old_rows: usize,
        new_rows: usize,
        old_hist: usize,
        old_cursor_line: usize,
    ) {
        if new_rows > old_rows {
            let from_history = old_hist.min(new_rows - old_rows);
            self.abs_line_zero = self.abs_line_zero.saturating_sub(from_history as u64);
        } else if new_rows < old_rows {
            let required_scrolling = old_cursor_line.saturating_add(1).saturating_sub(new_rows);
            self.abs_line_zero = self.abs_line_zero.saturating_add(required_scrolling as u64);
        }
        self.scroll_region_top = 0;
        self.scroll_region_bottom = super::super::usize_to_i32_sat(new_rows);
        self.live_scroll_invalidated = true;
        self.viewport.invalidate();
    }

    #[inline]
    pub(crate) fn on_resize_viewport_only(&mut self, new_screen_lines: usize) {
        self.scroll_region_top = 0;
        self.scroll_region_bottom = super::super::usize_to_i32_sat(new_screen_lines);
        self.live_scroll_invalidated = true;
        self.viewport.invalidate();
    }

    #[inline]
    pub(crate) fn on_reset(&mut self, screen_lines: usize) {
        self.abs_line_zero = 0;
        self.scroll_region_top = 0;
        self.scroll_region_bottom = super::super::usize_to_i32_sat(screen_lines);
        self.saw_reset = false;
        self.saw_clear_saved = false;
        self.saw_clear_all = false;
        self.saw_alt_clear_all = false;
        self.min_dirty_abs_line = 0;
        self.live_scroll_invalidated = true;
        self.viewport.invalidate();
    }

    #[inline]
    pub(crate) fn reset_live_scroll_tracking(&mut self, cursor_abs_line: u64, screen_lines: usize) {
        self.min_dirty_abs_line = cursor_abs_line;
        self.live_scroll_invalidated = self.scroll_region_top != 0
            || self.scroll_region_bottom != super::super::usize_to_i32_sat(screen_lines);
    }

    #[inline]
    pub(crate) fn note_cursor_line(&mut self, line: Line) {
        let abs = self.line_to_abs(line);
        if abs < self.min_dirty_abs_line {
            self.min_dirty_abs_line = abs;
        }
    }

    /// Converts a grid `Line` (`-history_size .. screen_lines`) into its monotonic `abs_line`.
    #[inline]
    pub(crate) fn line_to_abs(&self, line: Line) -> u64 {
        if line.0 >= 0 {
            self.abs_line_zero
                .saturating_add(u64::from(line.0.cast_unsigned()))
        } else {
            self.abs_line_zero
                .saturating_sub(u64::from(line.0.unsigned_abs()))
        }
    }

    /// Converts a monotonic `abs_line` back into a grid `Line` if it lies within `i32` bounds.
    #[inline]
    pub(crate) fn abs_to_line(&self, abs_line: u64) -> Option<Line> {
        let diff = i128::from(abs_line) - i128::from(self.abs_line_zero);
        i32::try_from(diff).ok().map(Line)
    }

    /// Returns the oldest retained absolute line coordinate in the grid (`Line(-history_size)`).
    #[inline]
    pub(crate) fn oldest_retained_abs_line(&self, history_size: usize) -> u64 {
        self.abs_line_zero.saturating_sub(history_size as u64)
    }
}

/// Sorted inclusive Unicode 15.1 UAX #11 `East_Asian_Width=Ambiguous (A)` code point ranges
/// (excluding zero-width combining/format/control/surrogate/private-use categories).
const EAST_ASIAN_AMBIGUOUS_RANGES: &[(u32, u32)] = &[
    (0x00A1, 0x00A1),
    (0x00A4, 0x00A4),
    (0x00A7, 0x00A8),
    (0x00AA, 0x00AA),
    (0x00AE, 0x00AE),
    (0x00B0, 0x00B4),
    (0x00B6, 0x00BA),
    (0x00BC, 0x00BF),
    (0x00C6, 0x00C6),
    (0x00D0, 0x00D0),
    (0x00D7, 0x00D8),
    (0x00DE, 0x00E1),
    (0x00E6, 0x00E6),
    (0x00E8, 0x00EA),
    (0x00EC, 0x00ED),
    (0x00F0, 0x00F0),
    (0x00F2, 0x00F3),
    (0x00F7, 0x00FA),
    (0x00FC, 0x00FC),
    (0x00FE, 0x00FE),
    (0x0101, 0x0101),
    (0x0111, 0x0111),
    (0x0113, 0x0113),
    (0x011B, 0x011B),
    (0x0126, 0x0127),
    (0x012B, 0x012B),
    (0x0131, 0x0133),
    (0x0138, 0x0138),
    (0x013F, 0x0142),
    (0x0144, 0x0144),
    (0x0148, 0x014B),
    (0x014D, 0x014D),
    (0x0152, 0x0153),
    (0x0166, 0x0167),
    (0x016B, 0x016B),
    (0x01CE, 0x01CE),
    (0x01D0, 0x01D0),
    (0x01D2, 0x01D2),
    (0x01D4, 0x01D4),
    (0x01D6, 0x01D6),
    (0x01D8, 0x01D8),
    (0x01DA, 0x01DA),
    (0x01DC, 0x01DC),
    (0x0251, 0x0251),
    (0x0261, 0x0261),
    (0x02C4, 0x02C4),
    (0x02C7, 0x02C7),
    (0x02C9, 0x02CB),
    (0x02CD, 0x02CD),
    (0x02D0, 0x02D0),
    (0x02D8, 0x02DB),
    (0x02DD, 0x02DD),
    (0x02DF, 0x02DF),
    (0x0391, 0x03A1),
    (0x03A3, 0x03A9),
    (0x03B1, 0x03C1),
    (0x03C3, 0x03C9),
    (0x0401, 0x0401),
    (0x0410, 0x044F),
    (0x0451, 0x0451),
    (0x2010, 0x2010),
    (0x2013, 0x2016),
    (0x2018, 0x2019),
    (0x201C, 0x201D),
    (0x2020, 0x2022),
    (0x2024, 0x2027),
    (0x2030, 0x2030),
    (0x2032, 0x2033),
    (0x2035, 0x2035),
    (0x203B, 0x203B),
    (0x203E, 0x203E),
    (0x2074, 0x2074),
    (0x207F, 0x207F),
    (0x2081, 0x2084),
    (0x20AC, 0x20AC),
    (0x2103, 0x2103),
    (0x2105, 0x2105),
    (0x2109, 0x2109),
    (0x2113, 0x2113),
    (0x2116, 0x2116),
    (0x2121, 0x2122),
    (0x2126, 0x2126),
    (0x212B, 0x212B),
    (0x2153, 0x2154),
    (0x215B, 0x215E),
    (0x2160, 0x216B),
    (0x2170, 0x2179),
    (0x2189, 0x2189),
    (0x2190, 0x2199),
    (0x21B8, 0x21B9),
    (0x21D2, 0x21D2),
    (0x21D4, 0x21D4),
    (0x21E7, 0x21E7),
    (0x2200, 0x2200),
    (0x2202, 0x2203),
    (0x2207, 0x2208),
    (0x220B, 0x220B),
    (0x220F, 0x220F),
    (0x2211, 0x2211),
    (0x2215, 0x2215),
    (0x221A, 0x221A),
    (0x221D, 0x2220),
    (0x2223, 0x2223),
    (0x2225, 0x2225),
    (0x2227, 0x222C),
    (0x222E, 0x222E),
    (0x2234, 0x2237),
    (0x223C, 0x223D),
    (0x2248, 0x2248),
    (0x224C, 0x224C),
    (0x2252, 0x2252),
    (0x2260, 0x2261),
    (0x2264, 0x2267),
    (0x226A, 0x226B),
    (0x226E, 0x226F),
    (0x2282, 0x2283),
    (0x2286, 0x2287),
    (0x2295, 0x2295),
    (0x2299, 0x2299),
    (0x22A5, 0x22A5),
    (0x22BF, 0x22BF),
    (0x2312, 0x2312),
    (0x2460, 0x24E9),
    (0x24EB, 0x254B),
    (0x2550, 0x2573),
    (0x2580, 0x258F),
    (0x2592, 0x2595),
    (0x25A0, 0x25A1),
    (0x25A3, 0x25A9),
    (0x25B2, 0x25B3),
    (0x25B6, 0x25B7),
    (0x25BC, 0x25BD),
    (0x25C0, 0x25C1),
    (0x25C6, 0x25C8),
    (0x25CB, 0x25CB),
    (0x25CE, 0x25D1),
    (0x25E2, 0x25E5),
    (0x25EF, 0x25EF),
    (0x2605, 0x2606),
    (0x2609, 0x2609),
    (0x260E, 0x260F),
    (0x261C, 0x261C),
    (0x261E, 0x261E),
    (0x2640, 0x2640),
    (0x2642, 0x2642),
    (0x2660, 0x2661),
    (0x2663, 0x2665),
    (0x2667, 0x266A),
    (0x266C, 0x266D),
    (0x266F, 0x266F),
    (0x269E, 0x269F),
    (0x26BF, 0x26BF),
    (0x26C6, 0x26CD),
    (0x26CF, 0x26D3),
    (0x26D5, 0x26E1),
    (0x26E3, 0x26E3),
    (0x26E8, 0x26E9),
    (0x26EB, 0x26F1),
    (0x26F4, 0x26F4),
    (0x26F6, 0x26F9),
    (0x26FB, 0x26FC),
    (0x26FE, 0x26FF),
    (0x273D, 0x273D),
    (0x2776, 0x277F),
    (0x2B56, 0x2B59),
    (0x3248, 0x324F),
    (0xFFFD, 0xFFFD),
    (0x1F100, 0x1F10A),
    (0x1F110, 0x1F12D),
    (0x1F130, 0x1F169),
    (0x1F170, 0x1F18D),
    (0x1F18F, 0x1F190),
    (0x1F19B, 0x1F1AC),
];

/// Returns `true` when `c` has Unicode East Asian Ambiguous width (1 column in standard Western
/// mode, 2 columns under `AmbiguousWidth::Wide`, e.g. `α`, `─`, `★`, `…`).
#[inline]
pub fn is_ambiguous_wide_char(c: char) -> bool {
    let cp = c as u32;
    if cp < 0x00A1 {
        return false;
    }
    EAST_ASIAN_AMBIGUOUS_RANGES
        .binary_search_by(|&(lo, hi)| {
            if cp < lo {
                cmp::Ordering::Greater
            } else if cp > hi {
                cmp::Ordering::Less
            } else {
                cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// Computes display cell width of `c` under the configured [`pawsh_core::AmbiguousWidth`] policy.
#[inline]
pub fn char_display_width(c: char, mode: pawsh_core::AmbiguousWidth) -> Option<usize> {
    use unicode_width::UnicodeWidthChar as _;
    if mode.is_wide() && is_ambiguous_wide_char(c) {
        Some(2)
    } else {
        c.width()
    }
}

/// Zero-overhead `vte::ansi::Handler` wrapper forwarding every method to `alacritty_terminal::Term`
/// while maintaining exact monotonic [`AbsLineTracker::abs_line_zero`], Kitty Keyboard Protocol
/// and `modifyOtherKeys` state, legacy alt-screen (`47`/`1047`/`1048`), extra mouse modes
/// (`9`/`1015`/`1016`), East Asian Ambiguous width, and accurate DEC 2026 DECRQM responses.
pub(crate) struct TermProxy<'a, T: EventListener> {
    pub(crate) term: &'a mut Term<T>,
    pub(crate) tracker: &'a mut AbsLineTracker,
    pub(crate) blocks: &'a mut CommandBlockTracker,
    pub(crate) prompt_capture: &'a mut PromptCommandCaptureState,
    pub(crate) line_timestamps: &'a mut LineTimestampStore,
    pub(crate) pre_alt_primary: &'a mut Option<PreAltPrimaryState>,
    pub(crate) kbd: &'a mut KeyboardProtocolState,
    pub(crate) event_proxy: &'a super::super::EngineEventProxy,
    pub(crate) sync_update_active: bool,
    pub(crate) extra_mouse: &'a mut super::super::input::ExtraMouseModes,
    pub(crate) ambiguous_width: pawsh_core::AmbiguousWidth,
    chunk_now_ms: u64,
    in_alt_screen: bool,
    last_stamped_abs: u64,
    cols: usize,
}

impl<'a, T: EventListener> TermProxy<'a, T> {
    #[inline]
    #[allow(
        clippy::too_many_arguments,
        reason = "TermProxy borrows engine state slices directly for zero-overhead VTE Handler forwarding"
    )]
    pub(crate) fn new(
        term: &'a mut Term<T>,
        tracker: &'a mut AbsLineTracker,
        blocks: &'a mut CommandBlockTracker,
        prompt_capture: &'a mut PromptCommandCaptureState,
        line_timestamps: &'a mut LineTimestampStore,
        pre_alt_primary: &'a mut Option<PreAltPrimaryState>,
        kbd: &'a mut KeyboardProtocolState,
        event_proxy: &'a super::super::EngineEventProxy,
        sync_update_active: bool,
        extra_mouse: &'a mut super::super::input::ExtraMouseModes,
        ambiguous_width: pawsh_core::AmbiguousWidth,
        chunk_now_ms: u64,
    ) -> Self {
        let cols = term.columns();
        let in_alt_screen = term.mode().contains(TermMode::ALT_SCREEN);
        Self {
            term,
            tracker,
            blocks,
            prompt_capture,
            line_timestamps,
            pre_alt_primary,
            kbd,
            event_proxy,
            sync_update_active,
            extra_mouse,
            ambiguous_width,
            chunk_now_ms,
            in_alt_screen,
            last_stamped_abs: u64::MAX,
            cols,
        }
    }

    #[inline]
    fn enter_alt_screen(&mut self) {
        if !self.term.mode().contains(TermMode::ALT_SCREEN) {
            if self.prompt_capture.is_armed() {
                self.prompt_capture
                    .commit_before_erase(self.term, self.tracker);
            }
            if !self.blocks.blocks().is_empty() || !self.line_timestamps.is_empty() {
                *self.pre_alt_primary = Some(PreAltPrimaryState::capture(
                    self.term.grid(),
                    self.tracker.abs_line_zero,
                    self.blocks.blocks(),
                    self.line_timestamps,
                ));
            }
        }
        self.kbd.set_alt_screen(true);
        self.tracker.live_scroll_invalidated = true;
        self.tracker.viewport.invalidate();
        self.term.set_private_mode(PrivateMode::Named(
            NamedPrivateMode::SwapScreenAndSetRestoreCursor,
        ));
        let now_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        if now_alt != self.in_alt_screen {
            self.in_alt_screen = now_alt;
            self.last_stamped_abs = u64::MAX;
        }
    }

    #[inline]
    fn leave_alt_screen(&mut self) {
        let leaving_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        self.kbd.set_alt_screen(false);
        self.tracker.live_scroll_invalidated = true;
        self.tracker.viewport.invalidate();
        self.term.unset_private_mode(PrivateMode::Named(
            NamedPrivateMode::SwapScreenAndSetRestoreCursor,
        ));
        self.in_alt_screen = self.term.mode().contains(TermMode::ALT_SCREEN);
        self.last_stamped_abs = u64::MAX;
        if leaving_alt && let Some(pre_alt) = self.pre_alt_primary.take() {
            pre_alt.restore_after_alt_exit(
                self.term.grid(),
                self.tracker,
                self.blocks,
                self.line_timestamps,
            );
        }
    }

    #[inline(always)]
    fn stamp_cursor_line(&mut self) {
        if self.in_alt_screen || self.chunk_now_ms == 0 {
            return;
        }
        let abs = self.tracker.line_to_abs(self.term.grid().cursor.point.line);
        if abs != self.last_stamped_abs {
            self.last_stamped_abs = abs;
            self.line_timestamps.stamp(abs, self.chunk_now_ms);
        }
    }

    #[inline]
    fn stamp_line_if_unset(&mut self, abs_line: u64) {
        if self.in_alt_screen || self.chunk_now_ms == 0 {
            return;
        }
        self.line_timestamps
            .stamp_if_unset(abs_line, self.chunk_now_ms);
    }

    #[inline(never)]
    fn input_ambiguous_wide(&mut self, c: char) {
        if self.cols < 2 {
            self.input_slow(c);
            return;
        }
        let prev_line_wrap = self.term.mode().contains(TermMode::LINE_WRAP);
        let prev_needs_wrap = self.term.grid().cursor.input_needs_wrap;
        let prev_col = self.term.grid().cursor.point.column.0;
        let will_skip_write = !prev_line_wrap && !prev_needs_wrap && prev_col + 1 >= self.cols;

        // Delegate full wrapline / leading-spacer / insert-mode / damage semantics to alacritty
        // using an always-width-2 placeholder (`U+3000`), then patch the written wide cell's char.
        self.input_slow('\u{3000}');

        if !will_skip_write {
            let grid = self.term.grid_mut();
            let line = grid.cursor.point.line;
            let col = grid.cursor.point.column.0;
            let wide_col = if grid.cursor.input_needs_wrap {
                Some(self.cols - 2)
            } else if col >= 2 {
                Some(col - 2)
            } else {
                None
            };
            if let Some(wc) = wide_col {
                let cell = &mut grid[line][Column(wc)];
                if cell.c == '\u{3000}'
                    && cell
                        .flags
                        .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR)
                {
                    cell.c = c;
                }
            }
        }
    }

    #[inline(always)]
    fn mark_input_cursor_dirty(&mut self, may_be_wide: bool) {
        if !self.tracker.viewport.valid {
            return;
        }
        let point = self.term.grid().cursor.point;
        let line = point.line.0;
        self.tracker.viewport.mark_row_dirty(line);
        // `alacritty_terminal::Term::write_at_cursor` clears `LEADING_WIDE_CHAR_SPACER` on
        // `(line - 1, last_col)` when overwriting a wide char or spacer at column 0 or 1.
        if point.column.0 <= 1 && line > 0 {
            let row = &self.term.grid()[point.line];
            let overwrites_wide = row[point.column]
                .flags
                .intersects(AlacFlags::WIDE_CHAR | AlacFlags::WIDE_CHAR_SPACER)
                || (may_be_wide
                    && point.column.0 == 0
                    && self.cols > 1
                    && row[Column(1)]
                        .flags
                        .intersects(AlacFlags::WIDE_CHAR | AlacFlags::WIDE_CHAR_SPACER));
            if overwrites_wide {
                self.tracker.viewport.mark_row_dirty(line - 1);
            }
        }
    }

    #[inline(never)]
    fn input_slow(&mut self, c: char) {
        let in_primary = !self.term.mode().contains(TermMode::ALT_SCREEN);
        let prev_line = self.term.grid().cursor.point.line.0;
        let prev_hist = self.term.grid().history_size();
        let prev_needs_wrap = self.term.grid().cursor.input_needs_wrap;
        let prev_col = self.term.grid().cursor.point.column.0;
        let line_wrap = self.term.mode().contains(TermMode::LINE_WRAP);
        let char_width = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        let will_wrap = line_wrap
            && char_width > 0
            && (prev_needs_wrap || (char_width == 2 && prev_col + 1 >= self.cols));
        let region_will_scroll = will_wrap && prev_line + 1 == self.tracker.scroll_region_bottom;
        let at_primary_scroll_bottom = in_primary
            && self.tracker.scroll_region_top == 0
            && prev_line + 1 == self.tracker.scroll_region_bottom;

        if will_wrap {
            self.tracker.viewport.mark_row_dirty(prev_line);
            if region_will_scroll {
                self.tracker.viewport.scroll_region_up(
                    self.tracker.scroll_region_top,
                    self.tracker.scroll_region_bottom,
                    1,
                );
            } else if prev_line > 0
                && prev_line + 1 >= super::super::usize_to_i32_sat(self.term.screen_lines())
            {
                // Cursor wrapped at the last screen line below a scroll region, resetting col to 0
                // on the same row; overwriting a wide char at col 0/1 clears `prev_line - 1`'s
                // `LEADING_WIDE_CHAR_SPACER`.
                self.tracker.viewport.mark_row_dirty(prev_line - 1);
            }
        } else {
            self.mark_input_cursor_dirty(char_width > 1);
        }

        self.term.input(c);

        let post_line = self.term.grid().cursor.point.line.0;
        self.tracker.viewport.mark_row_dirty(post_line);
        if !will_wrap && post_line != prev_line {
            self.tracker.viewport.invalidate();
        }

        if at_primary_scroll_bottom {
            let new_hist = self.term.grid().history_size();
            if new_hist > prev_hist {
                self.tracker.abs_line_zero = self
                    .tracker
                    .abs_line_zero
                    .saturating_add((new_hist - prev_hist) as u64);
            } else if will_wrap {
                // Scrollback ring is at capacity (or max_scroll_limit == 0): advance directly on wrap.
                self.tracker.abs_line_zero = self.tracker.abs_line_zero.saturating_add(1);
            }
        }
        self.stamp_cursor_line();
    }

    #[inline]
    fn record_primary_scroll_up(&mut self, positions: usize) {
        if positions > 0 && !self.term.mode().contains(TermMode::ALT_SCREEN) {
            self.tracker.abs_line_zero =
                self.tracker.abs_line_zero.saturating_add(positions as u64);
        }
    }
}

impl<T: EventListener> Handler for TermProxy<'_, T> {
    #[inline(always)]
    fn set_title(&mut self, title: Option<String>) {
        self.term.set_title(title);
    }

    #[inline(always)]
    fn set_cursor_style(&mut self, style: Option<AnsiCursorStyle>) {
        self.term.set_cursor_style(style);
    }

    #[inline(always)]
    fn set_cursor_shape(&mut self, shape: AnsiCursorShape) {
        self.term.set_cursor_shape(shape);
    }

    #[inline(always)]
    fn input(&mut self, c: char) {
        // Fast path: 99% of terminal bytes are non-wrapping ASCII chars.
        if c.is_ascii() {
            if self.term.grid().cursor.input_needs_wrap {
                self.input_slow(c);
                return;
            }
            self.mark_input_cursor_dirty(false);
            self.term.input(c);
            self.stamp_cursor_line();
            return;
        }
        if self.ambiguous_width.is_wide() && is_ambiguous_wide_char(c) {
            self.input_ambiguous_wide(c);
            return;
        }
        let cursor = &self.term.grid().cursor;
        if cursor.input_needs_wrap || cursor.point.column.0 + 1 >= self.cols {
            self.input_slow(c);
            return;
        }
        self.mark_input_cursor_dirty(true);
        self.term.input(c);
        self.stamp_cursor_line();
    }

    #[inline(always)]
    fn goto(&mut self, line: i32, col: usize) {
        self.term.goto(line, col);
        self.tracker
            .note_cursor_line(self.term.grid().cursor.point.line);
    }

    #[inline(always)]
    fn goto_line(&mut self, line: i32) {
        self.term.goto_line(line);
        self.tracker
            .note_cursor_line(self.term.grid().cursor.point.line);
    }

    #[inline(always)]
    fn goto_col(&mut self, col: usize) {
        self.term.goto_col(col);
    }

    #[inline(always)]
    fn insert_blank(&mut self, count: usize) {
        self.tracker
            .viewport
            .mark_row_dirty(self.term.grid().cursor.point.line.0);
        self.term.insert_blank(count);
    }

    #[inline(always)]
    fn move_up(&mut self, rows: usize) {
        self.term.move_up(rows);
        self.tracker
            .note_cursor_line(self.term.grid().cursor.point.line);
    }

    #[inline(always)]
    fn move_down(&mut self, rows: usize) {
        self.term.move_down(rows);
    }

    #[inline(always)]
    fn identify_terminal(&mut self, intermediate: Option<char>) {
        self.term.identify_terminal(intermediate);
    }

    #[inline(always)]
    fn device_status(&mut self, arg: usize) {
        self.term.device_status(arg);
    }

    #[inline(always)]
    fn move_forward(&mut self, cols: usize) {
        self.term.move_forward(cols);
    }

    #[inline(always)]
    fn move_backward(&mut self, cols: usize) {
        self.term.move_backward(cols);
    }

    #[inline(always)]
    fn move_down_and_cr(&mut self, rows: usize) {
        self.term.move_down_and_cr(rows);
    }

    #[inline(always)]
    fn move_up_and_cr(&mut self, rows: usize) {
        self.term.move_up_and_cr(rows);
        self.tracker
            .note_cursor_line(self.term.grid().cursor.point.line);
    }

    #[inline(always)]
    fn put_tab(&mut self, count: u16) {
        let prev_line = self.term.grid().cursor.point.line.0;
        let prev_needs_wrap = self.term.grid().cursor.input_needs_wrap;
        let line_wrap = self.term.mode().contains(TermMode::LINE_WRAP);
        self.tracker.viewport.mark_row_dirty(prev_line);
        if prev_needs_wrap && line_wrap && prev_line + 1 == self.tracker.scroll_region_bottom {
            self.tracker.viewport.scroll_region_up(
                self.tracker.scroll_region_top,
                self.tracker.scroll_region_bottom,
                1,
            );
        }
        self.term.put_tab(count);
        self.tracker
            .viewport
            .mark_row_dirty(self.term.grid().cursor.point.line.0);
    }

    #[inline(always)]
    fn backspace(&mut self) {
        self.term.backspace();
    }

    #[inline(always)]
    fn carriage_return(&mut self) {
        self.term.carriage_return();
    }

    #[inline(always)]
    fn linefeed(&mut self) {
        if self.prompt_capture.is_armed() {
            self.prompt_capture
                .commit_on_linefeed(self.term, self.tracker);
        }
        let cursor_line = self.term.grid().cursor.point.line;
        let prev_abs = self.tracker.line_to_abs(cursor_line);
        self.stamp_line_if_unset(prev_abs);
        let region_will_scroll = cursor_line.0 + 1 == self.tracker.scroll_region_bottom;
        let will_scroll = self.tracker.scroll_region_top == 0 && region_will_scroll;
        self.term.linefeed();
        if region_will_scroll {
            self.tracker.viewport.scroll_region_up(
                self.tracker.scroll_region_top,
                self.tracker.scroll_region_bottom,
                1,
            );
        }
        if will_scroll {
            self.record_primary_scroll_up(1);
        }
    }

    #[inline(always)]
    fn bell(&mut self) {
        self.term.bell();
    }

    #[inline(always)]
    fn substitute(&mut self) {
        self.term.substitute();
    }

    #[inline(always)]
    fn newline(&mut self) {
        if self.prompt_capture.is_armed() {
            self.prompt_capture
                .commit_on_linefeed(self.term, self.tracker);
        }
        let cursor_line = self.term.grid().cursor.point.line;
        let prev_abs = self.tracker.line_to_abs(cursor_line);
        self.stamp_line_if_unset(prev_abs);
        let region_will_scroll = cursor_line.0 + 1 == self.tracker.scroll_region_bottom;
        let will_scroll = self.tracker.scroll_region_top == 0 && region_will_scroll;
        self.term.newline();
        if region_will_scroll {
            self.tracker.viewport.scroll_region_up(
                self.tracker.scroll_region_top,
                self.tracker.scroll_region_bottom,
                1,
            );
        }
        if will_scroll {
            self.record_primary_scroll_up(1);
        }
    }

    #[inline(always)]
    fn set_horizontal_tabstop(&mut self) {
        self.term.set_horizontal_tabstop();
    }

    #[inline(always)]
    fn scroll_up(&mut self, lines: usize) {
        let positions = if self.tracker.scroll_region_top == 0 {
            let region_len =
                usize::try_from(self.tracker.scroll_region_bottom - self.tracker.scroll_region_top)
                    .unwrap_or(0);
            cmp::min(lines, region_len)
        } else {
            0
        };
        self.term.scroll_up(lines);
        self.tracker.viewport.scroll_region_up(
            self.tracker.scroll_region_top,
            self.tracker.scroll_region_bottom,
            lines,
        );
        if positions > 0 {
            self.record_primary_scroll_up(positions);
        } else if !self.in_alt_screen && lines > 0 && self.tracker.scroll_region_top > 0 {
            let top = self
                .tracker
                .line_to_abs(Line(self.tracker.scroll_region_top));
            let bottom = self
                .tracker
                .line_to_abs(Line(self.tracker.scroll_region_bottom));
            self.line_timestamps.shift_region_up(top, bottom, lines);
            self.last_stamped_abs = u64::MAX;
        }
    }

    #[inline(always)]
    fn scroll_down(&mut self, lines: usize) {
        self.tracker.live_scroll_invalidated = true;
        self.term.scroll_down(lines);
        self.tracker.viewport.scroll_region_down(
            self.tracker.scroll_region_top,
            self.tracker.scroll_region_bottom,
            lines,
        );
        if !self.in_alt_screen && lines > 0 {
            let top = self
                .tracker
                .line_to_abs(Line(self.tracker.scroll_region_top));
            let bottom = self
                .tracker
                .line_to_abs(Line(self.tracker.scroll_region_bottom));
            self.line_timestamps.shift_region_down(top, bottom, lines);
            self.last_stamped_abs = u64::MAX;
        }
    }

    #[inline(always)]
    fn insert_blank_lines(&mut self, lines: usize) {
        self.tracker.live_scroll_invalidated = true;
        let origin = self.term.grid().cursor.point.line.0;
        self.term.insert_blank_lines(lines);
        if lines > 0
            && origin >= self.tracker.scroll_region_top
            && origin < self.tracker.scroll_region_bottom
        {
            self.tracker.viewport.scroll_region_down(
                origin,
                self.tracker.scroll_region_bottom,
                lines,
            );
            if !self.in_alt_screen {
                let top = self.tracker.line_to_abs(Line(origin));
                let bottom = self
                    .tracker
                    .line_to_abs(Line(self.tracker.scroll_region_bottom));
                self.line_timestamps.shift_region_down(top, bottom, lines);
                self.last_stamped_abs = u64::MAX;
            }
        }
    }

    #[inline(always)]
    fn delete_lines(&mut self, lines: usize) {
        self.tracker.live_scroll_invalidated = true;
        let origin = self.term.grid().cursor.point.line.0;
        let positions = if lines > 0
            && origin == 0
            && self.tracker.scroll_region_top == 0
            && origin < self.tracker.scroll_region_bottom
        {
            cmp::min(
                lines,
                usize::try_from(self.tracker.scroll_region_bottom).unwrap_or(0),
            )
        } else {
            0
        };
        self.term.delete_lines(lines);
        if lines > 0
            && origin >= self.tracker.scroll_region_top
            && origin < self.tracker.scroll_region_bottom
        {
            self.tracker.viewport.scroll_region_up(
                origin,
                self.tracker.scroll_region_bottom,
                lines,
            );
        }
        if positions > 0 {
            self.record_primary_scroll_up(positions);
        } else if !self.in_alt_screen
            && lines > 0
            && origin >= self.tracker.scroll_region_top
            && origin < self.tracker.scroll_region_bottom
        {
            let top = self.tracker.line_to_abs(Line(origin));
            let bottom = self
                .tracker
                .line_to_abs(Line(self.tracker.scroll_region_bottom));
            self.line_timestamps.shift_region_up(top, bottom, lines);
            self.last_stamped_abs = u64::MAX;
        }
    }

    #[inline(always)]
    fn erase_chars(&mut self, count: usize) {
        self.tracker
            .viewport
            .mark_row_dirty(self.term.grid().cursor.point.line.0);
        self.term.erase_chars(count);
    }

    #[inline(always)]
    fn delete_chars(&mut self, count: usize) {
        self.tracker
            .viewport
            .mark_row_dirty(self.term.grid().cursor.point.line.0);
        self.term.delete_chars(count);
    }

    #[inline(always)]
    fn move_backward_tabs(&mut self, count: u16) {
        self.term.move_backward_tabs(count);
    }

    #[inline(always)]
    fn move_forward_tabs(&mut self, count: u16) {
        self.term.move_forward_tabs(count);
    }

    #[inline(always)]
    fn save_cursor_position(&mut self) {
        self.term.save_cursor_position();
    }

    #[inline(always)]
    fn restore_cursor_position(&mut self) {
        self.term.restore_cursor_position();
        self.tracker
            .note_cursor_line(self.term.grid().cursor.point.line);
    }

    #[inline(always)]
    fn clear_line(&mut self, mode: LineClearMode) {
        let cursor = self.term.grid().cursor.point;
        self.tracker.viewport.mark_row_dirty(cursor.line.0);
        let full_row_cleared = !self.in_alt_screen
            && (matches!(mode, LineClearMode::All)
                || (matches!(mode, LineClearMode::Right) && cursor.column.0 == 0)
                || (matches!(mode, LineClearMode::Left)
                    && cursor.column.0.saturating_add(1) >= self.cols));
        self.term.clear_line(mode);
        if full_row_cleared {
            let abs = self.tracker.line_to_abs(cursor.line);
            self.line_timestamps.clear_line(abs);
            if self.last_stamped_abs == abs {
                self.last_stamped_abs = u64::MAX;
            }
        }
    }

    #[inline(always)]
    fn clear_screen(&mut self, mode: ClearMode) {
        self.tracker.live_scroll_invalidated = true;
        let in_primary = !self.term.mode().contains(TermMode::ALT_SCREEN);
        match mode {
            ClearMode::All | ClearMode::Saved => {
                self.tracker.viewport.invalidate();
            }
            ClearMode::Above => {
                let cursor_line = self.term.grid().cursor.point.line.0;
                self.tracker
                    .viewport
                    .mark_range_dirty(0, cursor_line.saturating_add(1));
            }
            ClearMode::Below => {
                let cursor_line = self.term.grid().cursor.point.line.0;
                let screen_i32 = super::super::usize_to_i32_sat(self.term.screen_lines());
                self.tracker
                    .viewport
                    .mark_range_dirty(cursor_line, screen_i32);
            }
        }
        match mode {
            ClearMode::All if in_primary => {
                if self.prompt_capture.is_armed() {
                    self.prompt_capture
                        .commit_before_erase(self.term, self.tracker);
                }
                // Mirror `alacritty_terminal::Grid::clear_viewport` exact scroll line count.
                let grid = self.term.grid();
                let screen_lines = grid.screen_lines();
                let end = Point::new(
                    Line(super::super::usize_to_i32_sat(screen_lines) - 1),
                    Column(grid.columns()),
                );
                let mut iter = grid.iter_from(end);
                while let Some(cell) = iter.prev() {
                    if !cell.is_empty() || cell.point.line < 0 {
                        break;
                    }
                }
                let positions = usize::try_from(iter.point().line.0 + 1).unwrap_or(0);
                self.term.clear_screen(mode);
                self.record_primary_scroll_up(positions);
                self.blocks.on_clear_all(self.tracker.abs_line_zero);
                self.line_timestamps.clear_from(self.tracker.abs_line_zero);
                self.last_stamped_abs = u64::MAX;
                self.tracker.saw_clear_all = true;
            }
            ClearMode::All => {
                self.term.clear_screen(mode);
                self.tracker.saw_alt_clear_all = true;
            }
            ClearMode::Saved => {
                self.term.clear_screen(mode);
                let oldest = self
                    .tracker
                    .oldest_retained_abs_line(self.term.grid().history_size());
                self.blocks.prune_before(oldest);
                self.line_timestamps.prune_before(oldest);
                self.tracker.saw_clear_saved = true;
            }
            ClearMode::Below if in_primary => {
                let cursor = self.term.grid().cursor.point;
                let cursor_abs = self.tracker.line_to_abs(cursor.line);
                let erased_from = if cursor.column.0 == 0 {
                    cursor_abs
                } else {
                    cursor_abs.saturating_add(1)
                };
                if self.prompt_capture.is_armed() {
                    self.prompt_capture.commit_if_erasing_prompt(
                        self.term,
                        self.tracker,
                        erased_from,
                    );
                }
                self.term.clear_screen(mode);
                self.blocks.on_clear_below(erased_from);
                self.line_timestamps.clear_from(erased_from);
                self.last_stamped_abs = u64::MAX;
            }
            ClearMode::Above if in_primary => {
                let cursor = self.term.grid().cursor.point;
                let cursor_abs = self.tracker.line_to_abs(cursor.line);
                let line_fully_erased = cursor.column.0.saturating_add(1) >= self.cols;
                self.term.clear_screen(mode);
                let end_excl = if line_fully_erased {
                    cursor_abs.saturating_add(1)
                } else {
                    cursor_abs
                };
                self.line_timestamps
                    .clear_range(self.tracker.abs_line_zero, end_excl);
                self.last_stamped_abs = u64::MAX;
                if cursor.line.0 > 1 {
                    self.blocks
                        .on_clear_above(self.tracker.abs_line_zero, end_excl);
                } else if line_fully_erased {
                    self.blocks
                        .on_clear_above(cursor_abs, cursor_abs.saturating_add(1));
                }
            }
            _ => {
                self.term.clear_screen(mode);
            }
        }
    }

    #[inline(always)]
    fn clear_tabs(&mut self, mode: TabulationClearMode) {
        self.term.clear_tabs(mode);
    }

    #[inline(always)]
    fn set_tabs(&mut self, interval: u16) {
        self.term.set_tabs(interval);
    }

    #[inline(always)]
    fn reset_state(&mut self) {
        self.term.reset_state();
        let screen_lines = self.term.screen_lines();
        self.tracker.on_reset(screen_lines);
        self.tracker.saw_reset = true;
        self.blocks.clear();
        self.prompt_capture.cancel();
        self.line_timestamps.clear();
        self.last_stamped_abs = u64::MAX;
        self.in_alt_screen = false;
        *self.pre_alt_primary = None;
        self.kbd.reset();
        *self.extra_mouse = super::super::input::ExtraMouseModes::default();
    }

    #[inline(always)]
    fn reverse_index(&mut self) {
        self.tracker.live_scroll_invalidated = true;
        let at_region_top = self.term.grid().cursor.point.line.0 == self.tracker.scroll_region_top;
        self.term.reverse_index();
        if at_region_top {
            self.tracker.viewport.scroll_region_down(
                self.tracker.scroll_region_top,
                self.tracker.scroll_region_bottom,
                1,
            );
            if !self.in_alt_screen {
                let top = self
                    .tracker
                    .line_to_abs(Line(self.tracker.scroll_region_top));
                let bottom = self
                    .tracker
                    .line_to_abs(Line(self.tracker.scroll_region_bottom));
                self.line_timestamps.shift_region_down(top, bottom, 1);
                self.last_stamped_abs = u64::MAX;
            }
        }
    }

    #[inline(always)]
    fn terminal_attribute(&mut self, attr: Attr) {
        self.term.terminal_attribute(attr);
    }

    #[inline(always)]
    fn set_mode(&mut self, mode: Mode) {
        self.term.set_mode(mode);
    }

    #[inline(always)]
    fn unset_mode(&mut self, mode: Mode) {
        self.term.unset_mode(mode);
    }

    #[inline(always)]
    fn report_mode(&mut self, mode: Mode) {
        self.term.report_mode(mode);
    }

    #[inline(always)]
    fn set_private_mode(&mut self, mode: PrivateMode) {
        match mode {
            PrivateMode::Named(NamedPrivateMode::ColumnMode) => {
                let in_primary = !self.term.mode().contains(TermMode::ALT_SCREEN);
                self.tracker.scroll_region_top = 0;
                self.tracker.scroll_region_bottom =
                    super::super::usize_to_i32_sat(self.term.screen_lines());
                self.tracker.live_scroll_invalidated = true;
                self.tracker.viewport.invalidate();
                self.term.set_private_mode(mode);
                if in_primary {
                    self.blocks.on_clear_below(self.tracker.abs_line_zero);
                    self.line_timestamps.clear_from(self.tracker.abs_line_zero);
                    self.last_stamped_abs = u64::MAX;
                }
                return;
            }
            PrivateMode::Named(NamedPrivateMode::SwapScreenAndSetRestoreCursor)
            | PrivateMode::Unknown(47 | 1047) => {
                self.enter_alt_screen();
                return;
            }
            PrivateMode::Unknown(1048) => {
                self.term.save_cursor_position();
                return;
            }
            PrivateMode::Named(NamedPrivateMode::Origin) => {
                self.tracker.live_scroll_invalidated = true;
            }
            PrivateMode::Named(NamedPrivateMode::SyncUpdate) => {
                self.sync_update_active = true;
            }
            PrivateMode::Named(
                NamedPrivateMode::ReportMouseClicks
                | NamedPrivateMode::ReportCellMouseMotion
                | NamedPrivateMode::ReportAllMouseMotion,
            ) => {
                self.extra_mouse.x10_compat = false;
            }
            PrivateMode::Unknown(9) => {
                // Legacy X10 press-only mouse tracking (mutually exclusive with 1000/1002/1003).
                self.extra_mouse.x10_compat = true;
                self.term
                    .set_private_mode(PrivateMode::Named(NamedPrivateMode::ReportMouseClicks));
                return;
            }
            PrivateMode::Named(NamedPrivateMode::SgrMouse | NamedPrivateMode::Utf8Mouse) => {
                self.extra_mouse.sgr_pixel = false;
                self.extra_mouse.urxvt = false;
            }
            PrivateMode::Unknown(1015) => {
                // Mouse coordinate encodings (1005/1006/1015/1016) are mutually exclusive per xterm spec.
                self.extra_mouse.urxvt = true;
                self.extra_mouse.sgr_pixel = false;
                self.term
                    .unset_private_mode(PrivateMode::Named(NamedPrivateMode::SgrMouse));
                self.term
                    .unset_private_mode(PrivateMode::Named(NamedPrivateMode::Utf8Mouse));
                return;
            }
            PrivateMode::Unknown(1016) => {
                // Mouse coordinate encodings (1005/1006/1015/1016) are mutually exclusive per xterm spec.
                self.extra_mouse.sgr_pixel = true;
                self.extra_mouse.urxvt = false;
                self.term
                    .unset_private_mode(PrivateMode::Named(NamedPrivateMode::SgrMouse));
                self.term
                    .unset_private_mode(PrivateMode::Named(NamedPrivateMode::Utf8Mouse));
                return;
            }
            _ => {}
        }
        self.term.set_private_mode(mode);
        let now_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        if now_alt != self.in_alt_screen {
            self.in_alt_screen = now_alt;
            self.last_stamped_abs = u64::MAX;
        }
    }

    #[inline(always)]
    fn unset_private_mode(&mut self, mode: PrivateMode) {
        match mode {
            PrivateMode::Named(NamedPrivateMode::ColumnMode) => {
                let in_primary = !self.term.mode().contains(TermMode::ALT_SCREEN);
                self.tracker.scroll_region_top = 0;
                self.tracker.scroll_region_bottom =
                    super::super::usize_to_i32_sat(self.term.screen_lines());
                self.tracker.live_scroll_invalidated = true;
                self.tracker.viewport.invalidate();
                self.term.unset_private_mode(mode);
                if in_primary {
                    self.blocks.on_clear_below(self.tracker.abs_line_zero);
                    self.line_timestamps.clear_from(self.tracker.abs_line_zero);
                    self.last_stamped_abs = u64::MAX;
                }
                return;
            }
            PrivateMode::Named(NamedPrivateMode::SwapScreenAndSetRestoreCursor)
            | PrivateMode::Unknown(47 | 1047) => {
                self.leave_alt_screen();
                return;
            }
            PrivateMode::Unknown(1048) => {
                self.term.restore_cursor_position();
                return;
            }
            PrivateMode::Named(NamedPrivateMode::Origin) => {
                self.tracker.live_scroll_invalidated = true;
            }
            PrivateMode::Named(NamedPrivateMode::SyncUpdate) => {
                self.sync_update_active = false;
            }
            PrivateMode::Named(NamedPrivateMode::ReportMouseClicks) => {
                self.extra_mouse.x10_compat = false;
            }
            PrivateMode::Unknown(9) => {
                if self.extra_mouse.x10_compat {
                    self.extra_mouse.x10_compat = false;
                    self.term.unset_private_mode(PrivateMode::Named(
                        NamedPrivateMode::ReportMouseClicks,
                    ));
                }
                return;
            }
            PrivateMode::Unknown(1015) => {
                self.extra_mouse.urxvt = false;
                return;
            }
            PrivateMode::Unknown(1016) => {
                self.extra_mouse.sgr_pixel = false;
                return;
            }
            _ => {}
        }
        self.term.unset_private_mode(mode);
        let now_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        if now_alt != self.in_alt_screen {
            self.in_alt_screen = now_alt;
            self.last_stamped_abs = u64::MAX;
        }
    }

    #[inline(always)]
    fn report_private_mode(&mut self, mode: PrivateMode) {
        if matches!(mode, PrivateMode::Named(NamedPrivateMode::SyncUpdate)) {
            let state = if self.sync_update_active { 1u8 } else { 2u8 };
            self.event_proxy
                .push_raw_reply(format!("\x1b[?2026;{state}$y").into_bytes());
            return;
        }
        if let PrivateMode::Unknown(raw) = mode {
            match raw {
                47 | 1047 => {
                    let state = if self.term.mode().contains(TermMode::ALT_SCREEN) {
                        1u8
                    } else {
                        2u8
                    };
                    self.event_proxy
                        .push_raw_reply(format!("\x1b[?{raw};{state}$y").into_bytes());
                    return;
                }
                9 => {
                    let state = if self.extra_mouse.x10_compat {
                        1u8
                    } else {
                        2u8
                    };
                    self.event_proxy
                        .push_raw_reply(format!("\x1b[?9;{state}$y").into_bytes());
                    return;
                }
                1015 => {
                    let state = if self.extra_mouse.urxvt { 1u8 } else { 2u8 };
                    self.event_proxy
                        .push_raw_reply(format!("\x1b[?1015;{state}$y").into_bytes());
                    return;
                }
                1016 => {
                    let state = if self.extra_mouse.sgr_pixel { 1u8 } else { 2u8 };
                    self.event_proxy
                        .push_raw_reply(format!("\x1b[?1016;{state}$y").into_bytes());
                    return;
                }
                _ => {}
            }
        }
        self.term.report_private_mode(mode);
    }

    #[inline(always)]
    fn set_scrolling_region(&mut self, top: usize, bottom: Option<usize>) {
        self.tracker.live_scroll_invalidated = true;
        let screen_lines = self.term.screen_lines();
        let resolved_bottom = bottom.unwrap_or(screen_lines);
        if top < resolved_bottom {
            let screen_i32 = super::super::usize_to_i32_sat(screen_lines);
            let start = super::super::usize_to_i32_sat(top.saturating_sub(1)).min(screen_i32);
            let end = super::super::usize_to_i32_sat(resolved_bottom).min(screen_i32);
            self.tracker.scroll_region_top = start;
            self.tracker.scroll_region_bottom = end;
        }
        self.term.set_scrolling_region(top, bottom);
    }

    #[inline(always)]
    fn set_keypad_application_mode(&mut self) {
        self.term.set_keypad_application_mode();
    }

    #[inline(always)]
    fn unset_keypad_application_mode(&mut self) {
        self.term.unset_keypad_application_mode();
    }

    #[inline(always)]
    fn set_active_charset(&mut self, index: CharsetIndex) {
        self.term.set_active_charset(index);
    }

    #[inline(always)]
    fn configure_charset(&mut self, index: CharsetIndex, charset: StandardCharset) {
        self.term.configure_charset(index, charset);
    }

    #[inline(always)]
    fn set_color(&mut self, index: usize, color: Rgb) {
        self.tracker.viewport.invalidate();
        self.term.set_color(index, color);
    }

    #[inline(always)]
    fn dynamic_color_sequence(&mut self, prefix: String, index: usize, terminator: &str) {
        self.term.dynamic_color_sequence(prefix, index, terminator);
    }

    #[inline(always)]
    fn reset_color(&mut self, index: usize) {
        self.tracker.viewport.invalidate();
        self.term.reset_color(index);
    }

    #[inline(always)]
    fn clipboard_store(&mut self, clipboard: u8, base64: &[u8]) {
        self.term.clipboard_store(clipboard, base64);
    }

    #[inline(always)]
    fn clipboard_load(&mut self, clipboard: u8, terminator: &str) {
        self.term.clipboard_load(clipboard, terminator);
    }

    #[inline(always)]
    fn decaln(&mut self) {
        self.tracker.live_scroll_invalidated = true;
        self.tracker.viewport.invalidate();
        self.term.decaln();
    }

    #[inline(always)]
    fn push_title(&mut self) {
        self.term.push_title();
    }

    #[inline(always)]
    fn pop_title(&mut self) {
        self.term.pop_title();
    }

    #[inline(always)]
    fn text_area_size_pixels(&mut self) {
        self.term.text_area_size_pixels();
    }

    #[inline(always)]
    fn text_area_size_chars(&mut self) {
        self.term.text_area_size_chars();
    }

    #[inline(always)]
    fn set_hyperlink(&mut self, hyperlink: Option<Hyperlink>) {
        self.term.set_hyperlink(hyperlink);
    }

    #[inline(always)]
    fn report_keyboard_mode(&mut self) {
        self.event_proxy
            .push_raw_reply(self.kbd.query_kitty_reply());
    }

    #[inline(always)]
    fn push_keyboard_mode(&mut self, mode: KeyboardModes) {
        self.kbd.push_kitty(convert_vte_keyboard_modes(mode));
        self.term.push_keyboard_mode(mode);
    }

    #[inline(always)]
    fn pop_keyboard_modes(&mut self, to_pop: u16) {
        self.kbd.pop_kitty(to_pop);
        self.term.pop_keyboard_modes(to_pop);
    }

    #[inline(always)]
    fn set_keyboard_mode(&mut self, mode: KeyboardModes, behavior: KeyboardModesApplyBehavior) {
        self.kbd
            .set_kitty(convert_vte_keyboard_modes(mode), behavior);
        self.term.set_keyboard_mode(mode, behavior);
    }

    #[inline(always)]
    fn set_modify_other_keys(&mut self, mode: ModifyOtherKeys) {
        self.kbd
            .set_modify_other_keys(convert_vte_modify_other_keys(mode));
        self.term.set_modify_other_keys(mode);
    }

    #[inline(always)]
    fn report_modify_other_keys(&mut self) {
        self.event_proxy
            .push_raw_reply(self.kbd.query_modify_other_keys_reply());
    }

    #[inline(always)]
    fn set_scp(&mut self, char_path: ScpCharPath, update_mode: ScpUpdateMode) {
        self.term.set_scp(char_path, update_mode);
    }
}
