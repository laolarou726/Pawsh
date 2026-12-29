//! Full-buffer Vi / Copy Mode state machine over the live terminal grid and entire scrollback.
//!
//! Supports full keyboard navigation across scrollback history and the active screen:
//! - Motions: `h/j/k/l`, arrows, `w/b/e`, `W/B/E`, `ge/gE`, `0/^/$`, `gg`/`[N]gg`, `G`/`[N]G`,
//!   `H/M/L`, `{`/`}` paragraphs, `%` matching bracket, `f/F/t/T/;`, `,` character find,
//!   `Ctrl+u`/`Ctrl+d` half-page, `Ctrl+b`/`Ctrl+f`/`PageUp`/`PageDown` full-page,
//!   `Ctrl+y`/`Ctrl+e` viewport scroll, `zz`/`zt`/`zb` viewport alignment, and numeric counts.
//! - Full-buffer search: `/`, `?`, `n`, `N`, `*`, `#` with Vim smart-case, soft-wrapped
//!   (`WRAPLINE`) logical-line matching, wrap-around, auto-centering viewport scroll, and live
//!   [`SearchMatchSnapshot`] highlights across scrollback + scrollbar ticks.
//! - Full-buffer visual selection (`v` charwise, `V` linewise, `Ctrl+v` blockwise, `o` swap
//!   ends) anchored in monotonic absolute buffer coordinates (resilient to live PTY output and
//!   multi-screen scrolling), plus `y` / `Enter` yank and `yy` / `Y` line yank.
//! - Clean exit (`Esc` / `q` / `Ctrl+c`) restoring the pre-Vi viewport cleanly.

use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Flags as AlacFlags, LineLength};
use alacritty_terminal::vi_mode::ViMotion;
use memchr::memmem;
use pawsh_core::{
    KeyCode, Modifiers, SearchMatch, SearchMatchSnapshot, SearchQuery, SelectionPoint,
};

use super::TerminalEngine;
use super::search::MAX_SEARCH_MATCHES;

const WIDE_OR_SPACER: AlacFlags = AlacFlags::WIDE_CHAR
    .union(AlacFlags::WIDE_CHAR_SPACER)
    .union(AlacFlags::LEADING_WIDE_CHAR_SPACER);

/// Active visual selection mode inside Vi / Copy Mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ViSelectionMode {
    #[default]
    None,
    /// Character-wise visual selection (`v`).
    Char,
    /// Line-wise visual selection (`V`).
    Line,
    /// Rectangular block visual selection (`Ctrl+v`).
    Block,
}

/// Direction of Vi incremental/pattern search (`/` vs `?`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ViSearchDirection {
    #[default]
    Forward,
    Backward,
}

impl ViSearchDirection {
    #[inline]
    pub const fn opposite(self) -> Self {
        match self {
            Self::Forward => Self::Backward,
            Self::Backward => Self::Forward,
        }
    }

    #[inline]
    pub const fn prefix_char(self) -> char {
        match self {
            Self::Forward => '/',
            Self::Backward => '?',
        }
    }
}

/// Logical Vi cursor motion primitive over viewport and full scrollback history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ViMotionKind {
    Left,
    Down,
    Up,
    Right,
    WordForward,
    WordBackward,
    WordEnd,
    WordBackwardEnd,
    BigWordForward,
    BigWordBackward,
    BigWordEnd,
    BigWordBackwardEnd,
    LineStart,
    LineEnd,
    FirstNonBlank,
    TopOfHistory,
    BottomOfGrid,
    HalfPageUp,
    HalfPageDown,
    PageUp,
    PageDown,
    ViewportHigh,
    ViewportMiddle,
    ViewportLow,
    ParagraphUp,
    ParagraphDown,
    MatchingBracket,
    ScrollViewportUp,
    ScrollViewportDown,
    ViewportCenterCursor,
    ViewportTopCursor,
    ViewportBottomCursor,
}

/// Result of dispatching a keystroke to [`TerminalEngine::vi_handle_key`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViKeyOutcome {
    /// Key was consumed by Vi mode (motion, count, pending operator, mode switch, search edit).
    Handled,
    /// Active selection (or line via `yy`/`Y`) was yanked and Vi mode exited cleanly.
    Yanked(String),
    /// Vi mode exited cleanly (`Esc` with no selection, `q`, or `Ctrl+c`).
    Exited,
    /// Entered interactive `/` or `?` search prompt.
    SearchPromptOpened(ViSearchDirection),
    /// Search executed or stepped (`Enter`, `n`, `N`, `*`, `#`).
    SearchExecuted { found: bool, match_count: usize },
    /// Key was not bound in the current Vi state.
    Ignored,
}

/// Read-only snapshot of the engine's current Vi / Copy Mode state (for status bar / HUD rendering).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViModeState {
    pub active: bool,
    pub cursor: SelectionPoint,
    /// 1-based cursor line across the full retained buffer (`1..=total_lines`).
    pub buffer_line: usize,
    /// Total retained buffer lines (`history_size + screen_lines`).
    pub total_lines: usize,
    /// Retained scrollback lines above the live viewport (`0` in alt screen).
    pub history_size: usize,
    /// Current viewport scroll offset (`0` = live bottom, `history_size` = top of scrollback).
    pub display_offset: usize,
    pub selection_mode: ViSelectionMode,
    pub search_input_active: bool,
    pub search_direction: ViSearchDirection,
    pub search_query: String,
    /// Active 0-based match index inside the full-buffer search results, if any.
    pub search_match_index: Option<usize>,
    /// Total matches found across the full buffer for the active search query.
    pub search_match_count: usize,
    /// True when the latest search step wrapped around the top or bottom of the buffer.
    pub search_wrapped: bool,
    pub count_prefix: Option<usize>,
    /// Short badge for a pending multi-key sequence (`"g"`, `"y"`, `"z"`, `"f"`, `"F"`, `"t"`, `"T"`).
    pub pending_operator: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViPendingOp {
    Goto,
    Yank,
    View,
    FindChar { forward: bool, till: bool },
}

impl ViPendingOp {
    #[inline]
    const fn badge(self) -> &'static str {
        match self {
            Self::Goto => "g",
            Self::Yank => "y",
            Self::View => "z",
            Self::FindChar {
                forward: true,
                till: false,
            } => "f",
            Self::FindChar {
                forward: false,
                till: false,
            } => "F",
            Self::FindChar {
                forward: true,
                till: true,
            } => "t",
            Self::FindChar {
                forward: false,
                till: true,
            } => "T",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ViCharFind {
    ch: char,
    forward: bool,
    till: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewportAlign {
    Top,
    Center,
    Bottom,
}

/// Visual selection anchor tracked in monotonic absolute buffer coordinates so it remains
/// rock-solid across viewport scrolling and incoming PTY output bursts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ViSelectionAnchor {
    abs_line: u64,
    alt_grid_line: i32,
    col: usize,
    in_alt_screen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ViSearchMatch {
    start_line: i32,
    start_col: usize,
    end_line: i32,
    end_col: usize,
    start_abs_line: u64,
    end_abs_line: u64,
}

impl ViSearchMatch {
    #[inline]
    const fn start_point(self) -> SelectionPoint {
        SelectionPoint {
            line: self.start_line,
            col: self.start_col,
        }
    }
}

/// Internal Vi / Copy Mode controller embedded inside [`TerminalEngine`].
#[derive(Clone, Debug, Default)]
pub(crate) struct ViController {
    selection_mode: ViSelectionMode,
    selection_anchor: Option<ViSelectionAnchor>,
    search_input_active: bool,
    search_highlights_active: bool,
    search_direction: ViSearchDirection,
    search_query: String,
    saved_search: Option<(String, ViSearchDirection, bool, Option<usize>)>,
    search_matches: Vec<ViSearchMatch>,
    search_match_index: Option<usize>,
    search_wrapped: bool,
    search_matches_content_gen: u64,
    search_matches_query: String,
    cached_search_snapshot: Option<Arc<SearchMatchSnapshot>>,
    count_prefix: Option<usize>,
    pending_op: Option<ViPendingOp>,
    last_char_find: Option<ViCharFind>,
    entry_display_offset: usize,
    entry_abs_top_line: Option<u64>,
    entry_in_alt_screen: bool,
}

impl ViController {
    pub(crate) fn clear_selection(&mut self) {
        self.selection_mode = ViSelectionMode::None;
        self.selection_anchor = None;
    }

    pub(crate) fn clear_search_highlights(&mut self) {
        self.search_highlights_active = false;
        self.search_matches.clear();
        self.search_match_index = None;
        self.search_wrapped = false;
        self.search_matches_query.clear();
        self.cached_search_snapshot = None;
    }

    pub(crate) fn reset(&mut self) {
        self.clear_selection();
        self.clear_search_highlights();
        self.search_input_active = false;
        self.saved_search = None;
        self.count_prefix = None;
        self.pending_op = None;
    }

    pub(crate) fn clear_all(&mut self) {
        self.reset();
        self.search_direction = ViSearchDirection::Forward;
        self.search_query.clear();
        self.last_char_find = None;
        self.entry_display_offset = 0;
        self.entry_abs_top_line = None;
        self.entry_in_alt_screen = false;
    }
}

const MAX_VI_COUNT: usize = 10_000;

impl TerminalEngine {
    /// Returns `true` when Vi / Copy Mode is currently active.
    #[inline]
    pub fn is_vi_mode(&self) -> bool {
        self.term.mode().contains(TermMode::VI)
    }

    /// Returns a snapshot of the current Vi / Copy Mode cursor, buffer position, visual selection,
    /// and search state.
    pub fn vi_state(&self) -> ViModeState {
        let grid = self.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let history_size = grid.history_size();
        let total_lines = history_size.saturating_add(rows);
        let display_offset = grid.display_offset().min(history_size);
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let pt = self.term.vi_mode_cursor.point;
        let clamped_line = pt.line.0.clamp(topmost, bottommost);
        let clamped_col = pt.column.0.min(cols.saturating_sub(1));
        let buffer_line = usize::try_from(clamped_line.saturating_sub(topmost))
            .unwrap_or(0)
            .saturating_add(1)
            .min(total_lines.max(1));

        ViModeState {
            active: self.is_vi_mode(),
            cursor: SelectionPoint {
                line: clamped_line,
                col: clamped_col,
            },
            buffer_line,
            total_lines,
            history_size,
            display_offset,
            selection_mode: self.vi.selection_mode,
            search_input_active: self.vi.search_input_active,
            search_direction: self.vi.search_direction,
            search_query: self.vi.search_query.clone(),
            search_match_index: self.vi.search_match_index,
            search_match_count: self.vi.search_matches.len(),
            search_wrapped: self.vi.search_wrapped,
            count_prefix: self.vi.count_prefix,
            pending_operator: self.vi.pending_op.map(ViPendingOp::badge),
        }
    }

    /// Returns a [`SearchMatchSnapshot`] for the active Vi mode search so the terminal canvas
    /// can paint full-buffer match highlights, active match focus, and scrollbar ticks.
    ///
    /// Returns `None` until search is invoked in the current Vi session (preventing stale
    /// previous-session highlights from resurfacing on re-entry), lazily refreshes if live PTY
    /// output mutated the grid, and returns an O(1) cached `Arc::clone` during steady motions.
    pub fn vi_search_matches_snapshot(&mut self) -> Option<Arc<SearchMatchSnapshot>> {
        if !self.is_vi_mode()
            || !self.vi.search_highlights_active
            || self.vi.search_query.is_empty()
        {
            return None;
        }
        self.ensure_vi_search_matches_fresh();
        if self.vi.search_matches.is_empty() {
            self.vi.cached_search_snapshot = None;
            return None;
        }
        if let Some(cached) = &self.vi.cached_search_snapshot {
            return Some(Arc::clone(cached));
        }

        let case_sensitive = self.vi.search_query.chars().any(char::is_uppercase);
        let matches: Vec<SearchMatch> = self
            .vi
            .search_matches
            .iter()
            .map(|m| {
                SearchMatch::spanning(
                    m.start_abs_line,
                    super::usize_to_u16_sat(m.start_col),
                    m.end_abs_line,
                    super::usize_to_u16_sat(m.end_col),
                )
            })
            .collect();
        let active_index = self
            .vi
            .search_match_index
            .filter(|&idx| idx < matches.len());
        let capped = matches.len() >= MAX_SEARCH_MATCHES;

        let snap = Arc::new(SearchMatchSnapshot {
            query: SearchQuery {
                pattern: self.vi.search_query.clone(),
                case_sensitive,
                whole_word: false,
                use_regex: false,
            },
            matches: Arc::from(matches),
            active_index,
            capped,
            generation: self.content_generation,
            error: None,
        });
        self.vi.cached_search_snapshot = Some(Arc::clone(&snap));
        Some(snap)
    }

    /// Enters Vi / Copy Mode (no-op if already active), capturing the entry viewport scroll state
    /// so exiting Vi mode restores cleanly and clearing any pre-existing mouse selection.
    pub fn enter_vi_mode(&mut self) {
        if self.is_vi_mode() {
            return;
        }
        let in_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        let entry_offset = self
            .term
            .grid()
            .display_offset()
            .min(self.term.grid().history_size());
        let entry_abs_top = (!in_alt && entry_offset > 0).then(|| {
            self.abs_tracker
                .abs_line_zero
                .saturating_sub(entry_offset as u64)
        });

        self.vi.reset();
        self.term.selection = None;
        self.vi.entry_display_offset = entry_offset;
        self.vi.entry_abs_top_line = entry_abs_top;
        self.vi.entry_in_alt_screen = in_alt;

        self.term.toggle_vi_mode();
        self.sanitize_vi_cursor();
        if !in_alt && self.blocks.collapsed_count() > 0 {
            self.force_full_damage = true;
        }
        self.flush_events();
        self.bump_generation();
    }

    /// Exits Vi / Copy Mode, clearing any Vi visual selection, search highlights, and pending
    /// operators, and cleanly restoring the pre-Vi viewport position.
    pub fn exit_vi_mode(&mut self) {
        if !self.is_vi_mode() {
            return;
        }
        let restore_offset = self.vi.entry_display_offset;
        let restore_abs_top = self.vi.entry_abs_top_line;
        let entered_in_alt = self.vi.entry_in_alt_screen;

        self.vi.reset();
        self.term.selection = None;
        self.term.toggle_vi_mode();

        let now_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        if !now_alt && !entered_in_alt {
            if restore_offset == 0 {
                self.term.scroll_display(Scroll::Bottom);
            } else if let Some(saved_top) = restore_abs_top {
                let target =
                    usize::try_from(self.abs_tracker.abs_line_zero.saturating_sub(saved_top))
                        .unwrap_or(usize::MAX)
                        .min(self.term.grid().history_size());
                let current = self.term.grid().display_offset();
                if target != current {
                    let delta = i64::try_from(target).unwrap_or(i64::MAX)
                        - i64::try_from(current).unwrap_or(i64::MAX);
                    let delta_i32 =
                        i32::try_from(delta).unwrap_or(if delta < 0 { i32::MIN } else { i32::MAX });
                    self.term.scroll_display(Scroll::Delta(delta_i32));
                }
            }
        }

        if !now_alt && self.blocks.collapsed_count() > 0 {
            self.force_full_damage = true;
        }
        self.flush_events();
        self.bump_generation();
    }

    /// Toggles Vi / Copy Mode and returns the new active state.
    pub fn toggle_vi_mode(&mut self) -> bool {
        if self.is_vi_mode() {
            self.exit_vi_mode();
            false
        } else {
            self.enter_vi_mode();
            true
        }
    }

    /// Executes a single Vi cursor motion `count` times (`count == 0` treated as `1`),
    /// auto-scrolling the viewport whenever the cursor crosses top or bottom viewport edges.
    pub fn vi_motion_repeat(&mut self, motion: ViMotionKind, count: usize) {
        if !self.is_vi_mode() {
            return;
        }
        self.sanitize_vi_cursor();
        let repeat = count.clamp(1, MAX_VI_COUNT);
        match motion {
            ViMotionKind::Left => {
                self.run_alac_motion(ViMotion::Left, repeat);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::Right => {
                self.run_alac_motion(ViMotion::Right, repeat);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::Up => {
                let grid = self.term.grid();
                let topmost = grid.topmost_line().0;
                let cur = self.term.vi_mode_cursor.point;
                let step = super::usize_to_i32_sat(repeat);
                let next_line = cur.line.0.saturating_sub(step).max(topmost);
                self.term.vi_mode_cursor.point = Point::new(Line(next_line), cur.column);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::Down => {
                let grid = self.term.grid();
                let bottommost = grid.bottommost_line().0;
                let cur = self.term.vi_mode_cursor.point;
                let step = super::usize_to_i32_sat(repeat);
                let next_line = cur.line.0.saturating_add(step).min(bottommost);
                self.term.vi_mode_cursor.point = Point::new(Line(next_line), cur.column);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::WordForward => {
                self.run_alac_motion(ViMotion::SemanticRight, repeat);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::WordBackward => {
                self.run_alac_motion(ViMotion::SemanticLeft, repeat);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::WordEnd => {
                self.run_alac_motion(ViMotion::SemanticRightEnd, repeat);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::WordBackwardEnd => {
                self.run_alac_motion(ViMotion::SemanticLeftEnd, repeat);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::BigWordForward => {
                self.run_alac_motion(ViMotion::WordRight, repeat);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::BigWordBackward => {
                self.run_alac_motion(ViMotion::WordLeft, repeat);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::BigWordEnd => {
                self.run_alac_motion(ViMotion::WordRightEnd, repeat);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::BigWordBackwardEnd => {
                self.run_alac_motion(ViMotion::WordLeftEnd, repeat);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::LineStart => {
                self.run_alac_motion(ViMotion::First, 1);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::LineEnd => {
                self.run_alac_motion(ViMotion::Last, 1);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::FirstNonBlank => {
                self.run_alac_motion(ViMotion::FirstOccupied, 1);
                self.ensure_vi_cursor_in_viewport();
            }
            ViMotionKind::ViewportHigh => {
                self.move_to_viewport_anchor(ViewportAlign::Top, repeat);
            }
            ViMotionKind::ViewportMiddle => {
                self.move_to_viewport_anchor(ViewportAlign::Center, 1);
            }
            ViMotionKind::ViewportLow => {
                self.move_to_viewport_anchor(ViewportAlign::Bottom, repeat);
            }
            ViMotionKind::TopOfHistory => {
                let target = Point::new(self.term.grid().topmost_line(), Column(0));
                let history = self.term.grid().history_size();
                self.term.vi_mode_cursor.point = target;
                self.set_vi_display_offset(history);
            }
            ViMotionKind::BottomOfGrid => {
                let target = Point::new(self.term.grid().bottommost_line(), Column(0));
                self.term.vi_mode_cursor.point = target;
                self.set_vi_display_offset(0);
            }
            ViMotionKind::HalfPageUp => {
                let half = super::usize_to_i32_sat((self.term.screen_lines() / 2).max(1));
                let lines = half.saturating_mul(super::usize_to_i32_sat(repeat.min(1000)));
                self.vi_scroll_delta(lines);
            }
            ViMotionKind::HalfPageDown => {
                let half = super::usize_to_i32_sat((self.term.screen_lines() / 2).max(1));
                let lines = half.saturating_mul(super::usize_to_i32_sat(repeat.min(1000)));
                self.vi_scroll_delta(-lines);
            }
            ViMotionKind::PageUp => {
                let page = super::usize_to_i32_sat(self.term.screen_lines().max(1));
                let lines = page.saturating_mul(super::usize_to_i32_sat(repeat.min(1000)));
                self.vi_scroll_delta(lines);
            }
            ViMotionKind::PageDown => {
                let page = super::usize_to_i32_sat(self.term.screen_lines().max(1));
                let lines = page.saturating_mul(super::usize_to_i32_sat(repeat.min(1000)));
                self.vi_scroll_delta(-lines);
            }
            ViMotionKind::ParagraphUp => {
                self.vi_move_paragraph(true, repeat);
            }
            ViMotionKind::ParagraphDown => {
                self.vi_move_paragraph(false, repeat);
            }
            ViMotionKind::MatchingBracket => {
                let cur = self.term.vi_mode_cursor.point;
                if let Some(matched) = self.term.bracket_search(cur) {
                    self.term.vi_mode_cursor.point = self.clamp_point(matched);
                    self.center_vi_cursor_if_offscreen();
                }
            }
            ViMotionKind::ScrollViewportUp => {
                let delta = super::usize_to_i32_sat(repeat.min(1000));
                self.vi_scroll_viewport_only(delta);
            }
            ViMotionKind::ScrollViewportDown => {
                let delta = super::usize_to_i32_sat(repeat.min(1000));
                self.vi_scroll_viewport_only(-delta);
            }
            ViMotionKind::ViewportCenterCursor => {
                self.vi_align_viewport(ViewportAlign::Center);
            }
            ViMotionKind::ViewportTopCursor => {
                self.vi_align_viewport(ViewportAlign::Top);
            }
            ViMotionKind::ViewportBottomCursor => {
                self.vi_align_viewport(ViewportAlign::Bottom);
            }
        }
        self.sync_vi_selection();
        self.flush_events();
        self.bump_generation();
    }

    /// Executes a single Vi cursor motion once.
    pub fn vi_motion(&mut self, motion: ViMotionKind) {
        self.vi_motion_repeat(motion, 1);
    }

    /// Moves the Vi cursor directly to `point` (clamped to retained scrollback + screen bounds)
    /// and auto-scrolls the viewport to keep it visible.
    pub fn vi_goto_point(&mut self, point: SelectionPoint) {
        if !self.is_vi_mode() {
            return;
        }
        self.sanitize_vi_cursor();
        let clamped = self.clamp_selection_point(point);
        self.term.vi_mode_cursor.point = clamped;
        self.ensure_vi_cursor_in_viewport();
        self.sync_vi_selection();
        self.flush_events();
        self.bump_generation();
    }

    /// Moves the Vi cursor to the cell at visible viewport coordinate `(col, row)`.
    pub fn vi_goto_viewport(&mut self, col: usize, row: usize) {
        if !self.is_vi_mode() {
            return;
        }
        let pt = self.viewport_to_point(col, row);
        self.vi_goto_point(pt);
    }

    /// Moves the Vi cursor to 1-based buffer line `line_1based` across the full scrollback +
    /// active screen (`1` = oldest scrollback line, `total_lines` = bottom active line),
    /// centering the viewport when jumping off-screen.
    pub fn vi_goto_buffer_line(&mut self, line_1based: usize) {
        if !self.is_vi_mode() {
            return;
        }
        self.sanitize_vi_cursor();
        let grid = self.term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let offset = super::usize_to_i32_sat(line_1based.saturating_sub(1));
        let target_line = topmost.saturating_add(offset).clamp(topmost, bottommost);
        self.term.vi_mode_cursor.point = Point::new(Line(target_line), Column(0));
        self.center_vi_cursor_if_offscreen();
        self.sync_vi_selection();
        self.flush_events();
        self.bump_generation();
    }

    /// Sets or toggles the active Vi visual selection mode (`v`, `V`, `Ctrl+v`).
    ///
    /// Passing the currently active mode clears visual selection; switching between
    /// `Char`, `Line`, and `Block` preserves the existing absolute buffer anchor.
    pub fn vi_set_selection_mode(&mut self, mode: ViSelectionMode) {
        if !self.is_vi_mode() {
            return;
        }
        self.sanitize_vi_cursor();
        if mode == ViSelectionMode::None || self.vi.selection_mode == mode {
            self.vi.clear_selection();
            self.term.selection = None;
        } else {
            if self.vi.selection_anchor.is_none() {
                let pt = self.term.vi_mode_cursor.point;
                self.vi.selection_anchor = Some(self.make_vi_anchor(pt));
            }
            self.vi.selection_mode = mode;
            self.sync_vi_selection();
        }
        self.bump_generation();
    }

    /// Yanks the active Vi selection text, clears the selection, and exits Vi mode.
    ///
    /// Returns `None` if Vi mode is inactive or no visual selection is active.
    pub fn vi_yank(&mut self) -> Option<String> {
        if !self.is_vi_mode() || self.vi.selection_mode == ViSelectionMode::None {
            return None;
        }
        self.sanitize_vi_cursor();
        self.sync_vi_selection();
        let text = self.vi_extract_selection_text()?;
        self.exit_vi_mode();
        Some(text)
    }

    /// Yanks `count` logical lines starting at the Vi cursor (`yy` / `Y`), handling soft-wrapped
    /// continuation lines (`WRAPLINE`), and exits Vi mode cleanly.
    pub fn vi_yank_lines(&mut self, count: usize) -> Option<String> {
        if !self.is_vi_mode() {
            return None;
        }
        self.sanitize_vi_cursor();
        let repeat = count.clamp(1, MAX_VI_COUNT);
        let grid = self.term.grid();
        let bottommost = grid.bottommost_line().0;
        let start = self.term.vi_mode_cursor.point;
        let end_line = start
            .line
            .0
            .saturating_add(super::usize_to_i32_sat(repeat.saturating_sub(1)))
            .min(bottommost);
        let end = Point::new(Line(end_line), Column(0));

        let mut selection = Selection::new(SelectionType::Lines, start, Side::Left);
        selection.update(end, Side::Right);
        selection.include_all();
        self.term.selection = Some(selection);

        let text = self.vi_extract_selection_text()?;
        self.exit_vi_mode();
        Some(text)
    }

    /// Opens the interactive Vi search prompt in `direction` (`/` or `?`), saving any previous
    /// search query so `Esc` cancellation restores it cleanly.
    pub fn vi_start_search(&mut self, direction: ViSearchDirection) {
        if !self.is_vi_mode() {
            return;
        }
        if !self.vi.search_input_active {
            self.vi.saved_search = (!self.vi.search_query.is_empty()).then(|| {
                (
                    self.vi.search_query.clone(),
                    self.vi.search_direction,
                    self.vi.search_highlights_active,
                    self.vi.search_match_index,
                )
            });
        }
        self.vi.search_input_active = true;
        self.vi.search_direction = direction;
        self.vi.search_query.clear();
        self.vi.clear_search_highlights();
        self.vi.count_prefix = None;
        self.vi.pending_op = None;
        self.bump_generation();
    }

    /// Appends a character to the active Vi search prompt buffer and refreshes live highlights.
    pub fn vi_search_push_char(&mut self, ch: char) {
        if self.is_vi_mode() && self.vi.search_input_active {
            self.vi.search_query.push(ch);
            self.refresh_vi_search_preview();
            self.bump_generation();
        }
    }

    /// Removes the trailing character from the active Vi search prompt buffer.
    pub fn vi_search_pop_char(&mut self) {
        if self.is_vi_mode() && self.vi.search_input_active {
            self.vi.search_query.pop();
            self.refresh_vi_search_preview();
            self.bump_generation();
        }
    }

    /// Cancels interactive Vi search input without changing the cursor position, restoring any
    /// previous committed search query and highlight state.
    pub fn vi_search_cancel(&mut self) {
        if self.vi.search_input_active {
            self.vi.search_input_active = false;
            if let Some((prev_query, prev_dir, prev_hl_active, prev_idx)) =
                self.vi.saved_search.take()
            {
                self.vi.search_query = prev_query;
                self.vi.search_direction = prev_dir;
                if prev_hl_active {
                    self.refresh_vi_search_preview();
                    self.vi.search_match_index =
                        prev_idx.filter(|&i| i < self.vi.search_matches.len());
                    self.vi.cached_search_snapshot = None;
                } else {
                    self.vi.clear_search_highlights();
                }
            } else {
                self.vi.search_query.clear();
                self.vi.clear_search_highlights();
            }
            self.bump_generation();
        }
    }

    /// Executes a full-buffer Vi search across scrollback + active screen in `direction`,
    /// jumping the Vi cursor to the nearest match in that direction (wrapping around the entire
    /// buffer) and centering off-screen matches cleanly in the viewport.
    ///
    /// Uses Vim-style smart-case matching (case-insensitive when `query` is all lowercase,
    /// case-sensitive if `query` contains any uppercase character) and matches across
    /// soft-wrapped (`WRAPLINE`) continuation rows.
    pub fn vi_search_execute(
        &mut self,
        query: &str,
        direction: ViSearchDirection,
    ) -> Option<SelectionPoint> {
        if !self.is_vi_mode() {
            return None;
        }
        self.sanitize_vi_cursor();
        self.vi.search_input_active = false;
        self.vi.saved_search = None;
        self.vi.search_direction = direction;
        self.vi.search_query = query.to_string();
        if query.is_empty() {
            self.vi.clear_search_highlights();
            self.bump_generation();
            return None;
        }
        let (found, _) = self.jump_to_vi_search_match(direction, 1);
        found
    }

    /// Jumps to the next match in the active search direction (`n`).
    pub fn vi_search_next(&mut self) -> Option<SelectionPoint> {
        if !self.is_vi_mode() || self.vi.search_query.is_empty() {
            return None;
        }
        self.sanitize_vi_cursor();
        let dir = self.vi.search_direction;
        self.jump_to_vi_search_match(dir, 1).0
    }

    /// Jumps to the previous match in the opposite search direction (`N`).
    pub fn vi_search_prev(&mut self) -> Option<SelectionPoint> {
        if !self.is_vi_mode() || self.vi.search_query.is_empty() {
            return None;
        }
        self.sanitize_vi_cursor();
        let dir = self.vi.search_direction.opposite();
        self.jump_to_vi_search_match(dir, 1).0
    }

    /// Full Vi / Copy Mode key dispatcher handling motions, counts, multi-key sequences
    /// (`gg`, `ge`, `gE`, `yy`, `zz`, `zt`, `zb`, `f`/`F`/`t`/`T`), full-buffer search
    /// (`/`, `?`, `n`, `N`, `*`, `#`), visual modes (`v`, `V`, `Ctrl+v`, `o`), yank (`y`, `yy`, `Y`),
    /// and clean exit (`Esc`, `q`, `Ctrl+c`).
    pub fn vi_handle_key(&mut self, code: KeyCode, modifiers: Modifiers) -> ViKeyOutcome {
        if !self.is_vi_mode() {
            return ViKeyOutcome::Ignored;
        }
        self.sanitize_vi_cursor();

        // 1. Interactive search prompt input mode (`/` or `?`).
        if self.vi.search_input_active {
            return self.handle_vi_search_prompt_key(code, modifiers);
        }

        let ctrl = modifiers.contains(Modifiers::CTRL);
        let shift = modifiers.contains(Modifiers::SHIFT);
        let alt_or_super = modifiers.intersects(Modifiers::ALT | Modifiers::SUPER);
        if alt_or_super {
            return ViKeyOutcome::Ignored;
        }

        // 2. Pending character-find (`f`, `F`, `t`, `T`) consumes the next printable char.
        if let Some(ViPendingOp::FindChar { forward, till }) = self.vi.pending_op {
            if code == KeyCode::Escape || (ctrl && matches!(code, KeyCode::Char('c' | 'C'))) {
                self.vi.pending_op = None;
                self.vi.count_prefix = None;
                self.bump_generation();
                return ViKeyOutcome::Handled;
            }
            if !ctrl && let KeyCode::Char(raw_ch) = code {
                let target = resolve_shifted_ascii(raw_ch, shift);
                self.vi.pending_op = None;
                let count = self.vi.count_prefix.take().unwrap_or(1);
                let find = ViCharFind {
                    ch: target,
                    forward,
                    till,
                };
                self.vi.last_char_find = Some(find);
                self.execute_vi_char_find(find, count);
                return ViKeyOutcome::Handled;
            }
            self.vi.pending_op = None;
            self.vi.count_prefix = None;
            self.bump_generation();
            return ViKeyOutcome::Ignored;
        }

        // 3. Ctrl-prefixed bindings (`Ctrl+u`, `Ctrl+d`, `Ctrl+b`, `Ctrl+f`, `Ctrl+y`, `Ctrl+e`, `Ctrl+v`, `Ctrl+c`).
        if ctrl {
            self.vi.pending_op = None;
            let count = self.vi.count_prefix.take().unwrap_or(1);
            return match code {
                KeyCode::Char('u' | 'U') => {
                    self.vi_motion_repeat(ViMotionKind::HalfPageUp, count);
                    ViKeyOutcome::Handled
                }
                KeyCode::Char('d' | 'D') => {
                    self.vi_motion_repeat(ViMotionKind::HalfPageDown, count);
                    ViKeyOutcome::Handled
                }
                KeyCode::Char('b' | 'B') => {
                    self.vi_motion_repeat(ViMotionKind::PageUp, count);
                    ViKeyOutcome::Handled
                }
                KeyCode::Char('f' | 'F') => {
                    self.vi_motion_repeat(ViMotionKind::PageDown, count);
                    ViKeyOutcome::Handled
                }
                KeyCode::Char('y' | 'Y') => {
                    self.vi_motion_repeat(ViMotionKind::ScrollViewportUp, count);
                    ViKeyOutcome::Handled
                }
                KeyCode::Char('e' | 'E') => {
                    self.vi_motion_repeat(ViMotionKind::ScrollViewportDown, count);
                    ViKeyOutcome::Handled
                }
                KeyCode::Char('v' | 'V') => {
                    self.vi_set_selection_mode(ViSelectionMode::Block);
                    ViKeyOutcome::Handled
                }
                KeyCode::Char('c' | 'C') => {
                    self.exit_vi_mode();
                    ViKeyOutcome::Exited
                }
                _ => ViKeyOutcome::Ignored,
            };
        }

        // 4. Pending multi-key operators (`g`, `y`, `z`).
        if let Some(op) = self.vi.pending_op {
            if code == KeyCode::Escape {
                self.vi.pending_op = None;
                self.vi.count_prefix = None;
                self.bump_generation();
                return ViKeyOutcome::Handled;
            }
            if let KeyCode::Char(raw_ch) = code {
                let ch = resolve_shifted_ascii(raw_ch, shift);
                return self.handle_vi_pending_op(op, ch);
            }
            self.vi.pending_op = None;
            self.vi.count_prefix = None;
            self.bump_generation();
        }

        match code {
            KeyCode::Escape => {
                self.vi.pending_op = None;
                if self.vi.count_prefix.take().is_some() {
                    self.bump_generation();
                    return ViKeyOutcome::Handled;
                }
                if self.vi.selection_mode == ViSelectionMode::None {
                    self.exit_vi_mode();
                    ViKeyOutcome::Exited
                } else {
                    self.vi_set_selection_mode(ViSelectionMode::None);
                    ViKeyOutcome::Handled
                }
            }
            KeyCode::Enter => {
                self.vi.count_prefix = None;
                if let Some(yanked) = self.vi_yank() {
                    ViKeyOutcome::Yanked(yanked)
                } else {
                    self.vi_motion(ViMotionKind::Down);
                    ViKeyOutcome::Handled
                }
            }
            KeyCode::Left => {
                let c = self.vi.count_prefix.take().unwrap_or(1);
                self.vi_motion_repeat(ViMotionKind::Left, c);
                ViKeyOutcome::Handled
            }
            KeyCode::Down => {
                let c = self.vi.count_prefix.take().unwrap_or(1);
                self.vi_motion_repeat(ViMotionKind::Down, c);
                ViKeyOutcome::Handled
            }
            KeyCode::Up => {
                let c = self.vi.count_prefix.take().unwrap_or(1);
                self.vi_motion_repeat(ViMotionKind::Up, c);
                ViKeyOutcome::Handled
            }
            KeyCode::Right => {
                let c = self.vi.count_prefix.take().unwrap_or(1);
                self.vi_motion_repeat(ViMotionKind::Right, c);
                ViKeyOutcome::Handled
            }
            KeyCode::Home => {
                self.vi.count_prefix = None;
                self.vi_motion(ViMotionKind::LineStart);
                ViKeyOutcome::Handled
            }
            KeyCode::End => {
                self.vi.count_prefix = None;
                self.vi_motion(ViMotionKind::LineEnd);
                ViKeyOutcome::Handled
            }
            KeyCode::PageUp => {
                let c = self.vi.count_prefix.take().unwrap_or(1);
                self.vi_motion_repeat(ViMotionKind::PageUp, c);
                ViKeyOutcome::Handled
            }
            KeyCode::PageDown => {
                let c = self.vi.count_prefix.take().unwrap_or(1);
                self.vi_motion_repeat(ViMotionKind::PageDown, c);
                ViKeyOutcome::Handled
            }
            KeyCode::Char(raw_ch) => {
                let ch = resolve_shifted_ascii(raw_ch, shift);

                // Numeric count prefix (`1..=9`, or `0` continuing an existing count).
                if let Some(digit) = ch.to_digit(10)
                    && (digit > 0 || self.vi.count_prefix.is_some())
                {
                    let prev = self.vi.count_prefix.unwrap_or(0);
                    let next = prev
                        .saturating_mul(10)
                        .saturating_add(digit as usize)
                        .min(MAX_VI_COUNT);
                    self.vi.count_prefix = Some(next);
                    self.bump_generation();
                    return ViKeyOutcome::Handled;
                }

                let explicit_count = self.vi.count_prefix.take();
                let count = explicit_count.unwrap_or(1);
                match ch {
                    'h' => {
                        self.vi_motion_repeat(ViMotionKind::Left, count);
                        ViKeyOutcome::Handled
                    }
                    'j' => {
                        self.vi_motion_repeat(ViMotionKind::Down, count);
                        ViKeyOutcome::Handled
                    }
                    'k' => {
                        self.vi_motion_repeat(ViMotionKind::Up, count);
                        ViKeyOutcome::Handled
                    }
                    'l' => {
                        self.vi_motion_repeat(ViMotionKind::Right, count);
                        ViKeyOutcome::Handled
                    }
                    'w' => {
                        self.vi_motion_repeat(ViMotionKind::WordForward, count);
                        ViKeyOutcome::Handled
                    }
                    'b' => {
                        self.vi_motion_repeat(ViMotionKind::WordBackward, count);
                        ViKeyOutcome::Handled
                    }
                    'e' => {
                        self.vi_motion_repeat(ViMotionKind::WordEnd, count);
                        ViKeyOutcome::Handled
                    }
                    'W' => {
                        self.vi_motion_repeat(ViMotionKind::BigWordForward, count);
                        ViKeyOutcome::Handled
                    }
                    'B' => {
                        self.vi_motion_repeat(ViMotionKind::BigWordBackward, count);
                        ViKeyOutcome::Handled
                    }
                    'E' => {
                        self.vi_motion_repeat(ViMotionKind::BigWordEnd, count);
                        ViKeyOutcome::Handled
                    }
                    '0' => {
                        self.vi_motion(ViMotionKind::LineStart);
                        ViKeyOutcome::Handled
                    }
                    '$' => {
                        self.vi_motion(ViMotionKind::LineEnd);
                        ViKeyOutcome::Handled
                    }
                    '^' => {
                        self.vi_motion(ViMotionKind::FirstNonBlank);
                        ViKeyOutcome::Handled
                    }
                    '{' => {
                        self.vi_motion_repeat(ViMotionKind::ParagraphUp, count);
                        ViKeyOutcome::Handled
                    }
                    '}' => {
                        self.vi_motion_repeat(ViMotionKind::ParagraphDown, count);
                        ViKeyOutcome::Handled
                    }
                    '%' => {
                        self.vi_motion(ViMotionKind::MatchingBracket);
                        ViKeyOutcome::Handled
                    }
                    'g' => {
                        self.vi.count_prefix = explicit_count;
                        self.vi.pending_op = Some(ViPendingOp::Goto);
                        self.bump_generation();
                        ViKeyOutcome::Handled
                    }
                    'G' => {
                        if let Some(target_line) = explicit_count {
                            self.vi_goto_buffer_line(target_line);
                        } else {
                            self.vi_motion(ViMotionKind::BottomOfGrid);
                        }
                        ViKeyOutcome::Handled
                    }
                    'z' => {
                        self.vi.pending_op = Some(ViPendingOp::View);
                        self.bump_generation();
                        ViKeyOutcome::Handled
                    }
                    'f' => {
                        self.vi.count_prefix = explicit_count;
                        self.vi.pending_op = Some(ViPendingOp::FindChar {
                            forward: true,
                            till: false,
                        });
                        self.bump_generation();
                        ViKeyOutcome::Handled
                    }
                    'F' => {
                        self.vi.count_prefix = explicit_count;
                        self.vi.pending_op = Some(ViPendingOp::FindChar {
                            forward: false,
                            till: false,
                        });
                        self.bump_generation();
                        ViKeyOutcome::Handled
                    }
                    't' => {
                        self.vi.count_prefix = explicit_count;
                        self.vi.pending_op = Some(ViPendingOp::FindChar {
                            forward: true,
                            till: true,
                        });
                        self.bump_generation();
                        ViKeyOutcome::Handled
                    }
                    'T' => {
                        self.vi.count_prefix = explicit_count;
                        self.vi.pending_op = Some(ViPendingOp::FindChar {
                            forward: false,
                            till: true,
                        });
                        self.bump_generation();
                        ViKeyOutcome::Handled
                    }
                    ';' => {
                        if let Some(find) = self.vi.last_char_find {
                            self.execute_vi_char_find(find, count);
                        }
                        ViKeyOutcome::Handled
                    }
                    ',' => {
                        if let Some(mut find) = self.vi.last_char_find {
                            find.forward = !find.forward;
                            self.execute_vi_char_find(find, count);
                        }
                        ViKeyOutcome::Handled
                    }
                    'H' => {
                        self.vi_motion_repeat(ViMotionKind::ViewportHigh, count);
                        ViKeyOutcome::Handled
                    }
                    'M' => {
                        self.vi_motion(ViMotionKind::ViewportMiddle);
                        ViKeyOutcome::Handled
                    }
                    'L' => {
                        self.vi_motion_repeat(ViMotionKind::ViewportLow, count);
                        ViKeyOutcome::Handled
                    }
                    'v' => {
                        self.vi_set_selection_mode(ViSelectionMode::Char);
                        ViKeyOutcome::Handled
                    }
                    'V' => {
                        self.vi_set_selection_mode(ViSelectionMode::Line);
                        ViKeyOutcome::Handled
                    }
                    'o' | 'O' if self.vi.selection_mode != ViSelectionMode::None => {
                        self.swap_vi_selection_ends();
                        ViKeyOutcome::Handled
                    }
                    'y' => {
                        if self.vi.selection_mode == ViSelectionMode::None {
                            self.vi.count_prefix = explicit_count;
                            self.vi.pending_op = Some(ViPendingOp::Yank);
                            self.bump_generation();
                            ViKeyOutcome::Handled
                        } else {
                            match self.vi_yank() {
                                Some(text) => ViKeyOutcome::Yanked(text),
                                None => ViKeyOutcome::Ignored,
                            }
                        }
                    }
                    'Y' => {
                        if self.vi.selection_mode == ViSelectionMode::None {
                            match self.vi_yank_lines(count) {
                                Some(text) => ViKeyOutcome::Yanked(text),
                                None => ViKeyOutcome::Ignored,
                            }
                        } else {
                            match self.vi_yank() {
                                Some(text) => ViKeyOutcome::Yanked(text),
                                None => ViKeyOutcome::Ignored,
                            }
                        }
                    }
                    '/' => {
                        self.vi_start_search(ViSearchDirection::Forward);
                        ViKeyOutcome::SearchPromptOpened(ViSearchDirection::Forward)
                    }
                    '?' => {
                        self.vi_start_search(ViSearchDirection::Backward);
                        ViKeyOutcome::SearchPromptOpened(ViSearchDirection::Backward)
                    }
                    'n' => {
                        if self.vi.search_query.is_empty() {
                            return ViKeyOutcome::Handled;
                        }
                        let dir = self.vi.search_direction;
                        let (found, match_count) = self.jump_to_vi_search_match(dir, count);
                        ViKeyOutcome::SearchExecuted {
                            found: found.is_some(),
                            match_count,
                        }
                    }
                    'N' => {
                        if self.vi.search_query.is_empty() {
                            return ViKeyOutcome::Handled;
                        }
                        let dir = self.vi.search_direction.opposite();
                        let (found, match_count) = self.jump_to_vi_search_match(dir, count);
                        ViKeyOutcome::SearchExecuted {
                            found: found.is_some(),
                            match_count,
                        }
                    }
                    '*' | '#' => {
                        let dir = if ch == '*' {
                            ViSearchDirection::Forward
                        } else {
                            ViSearchDirection::Backward
                        };
                        if let Some(word) = self.extract_word_under_vi_cursor() {
                            self.vi.search_direction = dir;
                            self.vi.search_query = word;
                            self.vi.saved_search = None;
                            let (found, match_count) = self.jump_to_vi_search_match(dir, count);
                            ViKeyOutcome::SearchExecuted {
                                found: found.is_some(),
                                match_count,
                            }
                        } else {
                            ViKeyOutcome::Handled
                        }
                    }
                    'q' => {
                        self.exit_vi_mode();
                        ViKeyOutcome::Exited
                    }
                    _ => ViKeyOutcome::Ignored,
                }
            }
            _ => ViKeyOutcome::Ignored,
        }
    }

    fn handle_vi_search_prompt_key(&mut self, code: KeyCode, modifiers: Modifiers) -> ViKeyOutcome {
        let ctrl = modifiers.contains(Modifiers::CTRL);
        let shift = modifiers.contains(Modifiers::SHIFT);
        match code {
            KeyCode::Escape => {
                self.vi_search_cancel();
                ViKeyOutcome::Handled
            }
            KeyCode::Backspace => {
                self.vi_search_pop_char();
                ViKeyOutcome::Handled
            }
            KeyCode::Char('c' | 'C') if ctrl => {
                self.vi_search_cancel();
                ViKeyOutcome::Handled
            }
            KeyCode::Char('u' | 'U') if ctrl => {
                self.vi.search_query.clear();
                self.vi.clear_search_highlights();
                self.bump_generation();
                ViKeyOutcome::Handled
            }
            KeyCode::Char('w' | 'W') if ctrl => {
                pop_trailing_word(&mut self.vi.search_query);
                self.refresh_vi_search_preview();
                self.bump_generation();
                ViKeyOutcome::Handled
            }
            KeyCode::Enter => {
                let dir = self.vi.search_direction;
                self.vi.search_input_active = false;
                if self.vi.search_query.is_empty()
                    && let Some((prev_query, _, _, _)) = self.vi.saved_search.take()
                {
                    self.vi.search_query = prev_query;
                } else {
                    self.vi.saved_search = None;
                }
                if self.vi.search_query.is_empty() {
                    self.vi.clear_search_highlights();
                    self.bump_generation();
                    return ViKeyOutcome::SearchExecuted {
                        found: false,
                        match_count: 0,
                    };
                }
                let (found, count) = self.jump_to_vi_search_match(dir, 1);
                ViKeyOutcome::SearchExecuted {
                    found: found.is_some(),
                    match_count: count,
                }
            }
            KeyCode::Char(c) if !modifiers.intersects(Modifiers::CTRL | Modifiers::ALT) => {
                let resolved = resolve_shifted_ascii(c, shift);
                self.vi_search_push_char(resolved);
                ViKeyOutcome::Handled
            }
            _ => ViKeyOutcome::Ignored,
        }
    }

    fn handle_vi_pending_op(&mut self, op: ViPendingOp, ch: char) -> ViKeyOutcome {
        self.vi.pending_op = None;
        let explicit_count = self.vi.count_prefix.take();
        let count = explicit_count.unwrap_or(1);
        match (op, ch) {
            (ViPendingOp::Goto, 'g') => {
                if let Some(target_line) = explicit_count {
                    self.vi_goto_buffer_line(target_line);
                } else {
                    self.vi_motion(ViMotionKind::TopOfHistory);
                }
                ViKeyOutcome::Handled
            }
            (ViPendingOp::Goto, 'e') => {
                self.vi_motion_repeat(ViMotionKind::WordBackwardEnd, count);
                ViKeyOutcome::Handled
            }
            (ViPendingOp::Goto, 'E') => {
                self.vi_motion_repeat(ViMotionKind::BigWordBackwardEnd, count);
                ViKeyOutcome::Handled
            }
            (ViPendingOp::Goto, '0') => {
                self.vi_motion(ViMotionKind::LineStart);
                ViKeyOutcome::Handled
            }
            (ViPendingOp::Goto, '$') => {
                self.vi_motion(ViMotionKind::LineEnd);
                ViKeyOutcome::Handled
            }
            (ViPendingOp::Yank, 'y') => match self.vi_yank_lines(count) {
                Some(text) => ViKeyOutcome::Yanked(text),
                None => ViKeyOutcome::Ignored,
            },
            (ViPendingOp::View, 'z') => {
                self.vi_motion(ViMotionKind::ViewportCenterCursor);
                ViKeyOutcome::Handled
            }
            (ViPendingOp::View, 't') => {
                self.vi_motion(ViMotionKind::ViewportTopCursor);
                ViKeyOutcome::Handled
            }
            (ViPendingOp::View, 'b') => {
                self.vi_motion(ViMotionKind::ViewportBottomCursor);
                ViKeyOutcome::Handled
            }
            _ => {
                self.bump_generation();
                ViKeyOutcome::Ignored
            }
        }
    }

    fn sanitize_vi_cursor(&mut self) {
        let clamped = self.clamp_point(self.term.vi_mode_cursor.point);
        self.term.vi_mode_cursor.point = clamped;
        let in_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        if self
            .vi
            .selection_anchor
            .is_some_and(|a| a.in_alt_screen != in_alt)
        {
            self.vi.clear_selection();
            self.term.selection = None;
        }
    }

    fn clamp_point(&self, pt: Point) -> Point {
        let grid = self.term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let last_col = grid.columns().saturating_sub(1);
        Point::new(
            Line(pt.line.0.clamp(topmost, bottommost)),
            Column(pt.column.0.min(last_col)),
        )
    }

    fn make_vi_anchor(&self, pt: Point) -> ViSelectionAnchor {
        let in_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        ViSelectionAnchor {
            abs_line: self.abs_tracker.line_to_abs(pt.line),
            alt_grid_line: pt.line.0,
            col: pt.column.0,
            in_alt_screen: in_alt,
        }
    }

    fn resolve_vi_anchor(&self, anchor: ViSelectionAnchor) -> Option<Point> {
        let in_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        if anchor.in_alt_screen != in_alt {
            return None;
        }
        let grid = self.term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let last_col = grid.columns().saturating_sub(1);
        let line = if in_alt {
            anchor.alt_grid_line.clamp(topmost, bottommost)
        } else {
            self.abs_tracker
                .abs_to_line(anchor.abs_line)
                .map_or(topmost, |l| l.0.clamp(topmost, bottommost))
        };
        Some(Point::new(Line(line), Column(anchor.col.min(last_col))))
    }

    fn run_alac_motion(&mut self, motion: ViMotion, repeat: usize) {
        for _ in 0..repeat {
            self.term.vi_motion(motion);
        }
    }

    /// Sets `display_offset` clamped to `0..=history_size` while preserving the exact
    /// full-buffer `vi_mode_cursor.point` (without letting `Term::scroll_display` overwrite it).
    fn set_vi_display_offset(&mut self, target_offset: usize) {
        let saved_cursor = self.clamp_point(self.term.vi_mode_cursor.point);
        let history = self.term.grid().history_size();
        let clamped = target_offset.min(history);
        let current = self.term.grid().display_offset();
        if clamped != current {
            let delta = i64::try_from(clamped).unwrap_or(i64::MAX)
                - i64::try_from(current).unwrap_or(i64::MAX);
            let delta_i32 =
                i32::try_from(delta).unwrap_or(if delta < 0 { i32::MIN } else { i32::MAX });
            self.term.scroll_display(Scroll::Delta(delta_i32));
        }
        self.term.vi_mode_cursor.point = saved_cursor;
    }

    /// Auto-scrolls the viewport by the minimum lines needed so `vi_mode_cursor` stays inside
    /// the visible viewport window.
    fn ensure_vi_cursor_in_viewport(&mut self) {
        let grid = self.term.grid();
        let history = grid.history_size();
        let rows = super::usize_to_i32_sat(grid.screen_lines().max(1));
        let display_offset = super::usize_to_i32_sat(grid.display_offset().min(history));
        let pt = self.clamp_point(self.term.vi_mode_cursor.point);
        self.term.vi_mode_cursor.point = pt;

        let vp_top = -display_offset;
        let vp_bottom = vp_top.saturating_add(rows.saturating_sub(1));
        if pt.line.0 < vp_top {
            let needed = usize::try_from(pt.line.0.saturating_neg()).unwrap_or(0);
            self.set_vi_display_offset(needed.min(history));
        } else if pt.line.0 > vp_bottom {
            let needed = i64::from(rows - 1) - i64::from(pt.line.0);
            let target = usize::try_from(needed.max(0)).unwrap_or(0).min(history);
            self.set_vi_display_offset(target);
        }
    }

    /// Scrolls the viewport to vertically center the Vi cursor whenever it lies outside the
    /// current visible viewport (leaving the viewport steady if already visible).
    fn center_vi_cursor_if_offscreen(&mut self) {
        let grid = self.term.grid();
        let history = grid.history_size();
        let rows = super::usize_to_i32_sat(grid.screen_lines().max(1));
        let display_offset = super::usize_to_i32_sat(grid.display_offset().min(history));
        let pt = self.clamp_point(self.term.vi_mode_cursor.point);
        self.term.vi_mode_cursor.point = pt;

        let vp_top = -display_offset;
        let vp_bottom = vp_top.saturating_add(rows.saturating_sub(1));
        if pt.line.0 >= vp_top && pt.line.0 <= vp_bottom {
            return;
        }
        self.vi_align_viewport(ViewportAlign::Center);
    }

    fn vi_align_viewport(&mut self, align: ViewportAlign) {
        let grid = self.term.grid();
        let history = grid.history_size();
        let rows = i64::try_from(grid.screen_lines().max(1)).unwrap_or(1);
        let cur_line = i64::from(self.clamp_point(self.term.vi_mode_cursor.point).line.0);
        let desired_vp_top = match align {
            ViewportAlign::Top => cur_line,
            ViewportAlign::Center => cur_line - (rows / 2),
            ViewportAlign::Bottom => cur_line - (rows - 1),
        };
        let target_offset = usize::try_from((-desired_vp_top).max(0))
            .unwrap_or(usize::MAX)
            .min(history);
        self.set_vi_display_offset(target_offset);
    }

    fn vi_scroll_delta(&mut self, delta: i32) {
        let grid = self.term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let history = grid.history_size();
        let cur_offset = grid.display_offset().min(history);
        let cur = self.clamp_point(self.term.vi_mode_cursor.point);

        let target_line = cur.line.0.saturating_sub(delta).clamp(topmost, bottommost);
        let next_offset_i64 = i64::try_from(cur_offset)
            .unwrap_or(i64::MAX)
            .saturating_add(i64::from(delta))
            .clamp(0, i64::try_from(history).unwrap_or(i64::MAX));
        let target_offset = usize::try_from(next_offset_i64).unwrap_or(0);

        self.term.vi_mode_cursor.point = Point::new(Line(target_line), cur.column);
        self.set_vi_display_offset(target_offset);
        self.ensure_vi_cursor_in_viewport();
    }

    fn vi_scroll_viewport_only(&mut self, delta: i32) {
        let grid = self.term.grid();
        let history = grid.history_size();
        let rows = super::usize_to_i32_sat(grid.screen_lines().max(1));
        let cur_offset = grid.display_offset().min(history);
        let next_offset_i64 = i64::try_from(cur_offset)
            .unwrap_or(i64::MAX)
            .saturating_add(i64::from(delta))
            .clamp(0, i64::try_from(history).unwrap_or(i64::MAX));
        let target_offset = usize::try_from(next_offset_i64).unwrap_or(0);

        self.set_vi_display_offset(target_offset);

        let vp_top = -super::usize_to_i32_sat(target_offset);
        let vp_bottom = vp_top
            .saturating_add(rows.saturating_sub(1))
            .min(self.term.grid().bottommost_line().0);
        let cur = self.term.vi_mode_cursor.point;
        let clamped_line = cur.line.0.clamp(vp_top, vp_bottom);
        self.term.vi_mode_cursor.point = Point::new(Line(clamped_line), cur.column);
    }

    fn move_to_viewport_anchor(&mut self, align: ViewportAlign, count: usize) {
        let grid = self.term.grid();
        let history = grid.history_size();
        let rows = super::usize_to_i32_sat(grid.screen_lines().max(1));
        let display_offset = super::usize_to_i32_sat(grid.display_offset().min(history));
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;

        let vp_top = (-display_offset).max(topmost);
        let vp_bottom = vp_top
            .saturating_add(rows.saturating_sub(1))
            .min(bottommost);
        let margin = super::usize_to_i32_sat(count.saturating_sub(1));

        let target_line = match align {
            ViewportAlign::Top => vp_top.saturating_add(margin).min(vp_bottom),
            ViewportAlign::Center => vp_top.saturating_add((vp_bottom - vp_top) / 2),
            ViewportAlign::Bottom => vp_bottom.saturating_sub(margin).max(vp_top),
        };
        let col = self.first_non_blank_col(Line(target_line));
        self.term.vi_mode_cursor.point = Point::new(Line(target_line), Column(col));
    }

    fn first_non_blank_col(&self, line: Line) -> usize {
        let grid = self.term.grid();
        let cols = grid.columns();
        let row = &grid[line];
        for col in 0..cols {
            let cell = &row[Column(col)];
            if !cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
                && !matches!(cell.c, ' ' | '\t' | '\0')
            {
                return col;
            }
        }
        0
    }

    fn is_grid_line_blank(&self, line: Line) -> bool {
        let grid = self.term.grid();
        let row = &grid[line];
        let cols = grid.columns();
        for col in 0..cols {
            let cell = &row[Column(col)];
            if !cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
                && !matches!(cell.c, ' ' | '\t' | '\0')
            {
                return false;
            }
        }
        true
    }

    fn vi_move_paragraph(&mut self, upward: bool, repeat: usize) {
        let grid = self.term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let mut line = self.clamp_point(self.term.vi_mode_cursor.point).line.0;

        for _ in 0..repeat {
            if upward {
                if line <= topmost {
                    line = topmost;
                    break;
                }
                let mut cur = line - 1;
                while cur > topmost && self.is_grid_line_blank(Line(cur)) {
                    cur -= 1;
                }
                while cur > topmost && !self.is_grid_line_blank(Line(cur)) {
                    cur -= 1;
                }
                line = cur;
            } else {
                if line >= bottommost {
                    line = bottommost;
                    break;
                }
                let mut cur = line + 1;
                while cur < bottommost && self.is_grid_line_blank(Line(cur)) {
                    cur += 1;
                }
                while cur < bottommost && !self.is_grid_line_blank(Line(cur)) {
                    cur += 1;
                }
                line = cur;
            }
        }

        self.term.vi_mode_cursor.point = Point::new(Line(line), Column(0));
        self.ensure_vi_cursor_in_viewport();
    }

    fn execute_vi_char_find(&mut self, find: ViCharFind, repeat: usize) {
        let grid = self.term.grid();
        let cols = grid.columns();
        if cols == 0 {
            return;
        }
        let cur = self.clamp_point(self.term.vi_mode_cursor.point);
        let row = &grid[cur.line];
        let mut found_col: Option<usize> = None;
        let mut remaining = repeat.clamp(1, MAX_VI_COUNT);

        if find.forward {
            for col in (cur.column.0 + 1)..cols {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                if cell.c == find.ch {
                    remaining -= 1;
                    if remaining == 0 {
                        found_col = Some(col);
                        break;
                    }
                }
            }
            if let Some(col) = found_col {
                let target_col = if find.till {
                    col.saturating_sub(1)
                } else {
                    col
                };
                self.term.vi_mode_cursor.point = Point::new(cur.line, Column(target_col));
            }
        } else {
            for col in (0..cur.column.0).rev() {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                if cell.c == find.ch {
                    remaining -= 1;
                    if remaining == 0 {
                        found_col = Some(col);
                        break;
                    }
                }
            }
            if let Some(col) = found_col {
                let target_col = if find.till {
                    (col + 1).min(cols - 1)
                } else {
                    col
                };
                self.term.vi_mode_cursor.point = Point::new(cur.line, Column(target_col));
            }
        }

        self.sync_vi_selection();
        self.flush_events();
        self.bump_generation();
    }

    fn swap_vi_selection_ends(&mut self) {
        let Some(anchor_pt) = self
            .vi
            .selection_anchor
            .and_then(|a| self.resolve_vi_anchor(a))
        else {
            return;
        };
        let cur_pt = self.clamp_point(self.term.vi_mode_cursor.point);
        self.vi.selection_anchor = Some(self.make_vi_anchor(cur_pt));
        self.term.vi_mode_cursor.point = anchor_pt;
        self.ensure_vi_cursor_in_viewport();
        self.sync_vi_selection();
        self.flush_events();
        self.bump_generation();
    }

    fn sync_vi_selection(&mut self) {
        let sel_type = match self.vi.selection_mode {
            ViSelectionMode::None => return,
            ViSelectionMode::Char => SelectionType::Simple,
            ViSelectionMode::Line => SelectionType::Lines,
            ViSelectionMode::Block => SelectionType::Block,
        };
        let Some(anchor) = self
            .vi
            .selection_anchor
            .and_then(|a| self.resolve_vi_anchor(a))
        else {
            self.vi.clear_selection();
            self.term.selection = None;
            return;
        };
        let cursor = self.clamp_point(self.term.vi_mode_cursor.point);
        let mut selection = Selection::new(sel_type, anchor, Side::Left);
        selection.update(cursor, Side::Right);
        selection.include_all();
        self.term.selection = Some(selection);
    }

    fn vi_extract_selection_text(&self) -> Option<String> {
        let range = self.selection_range()?;
        let grid = self.term.grid();
        let cols = grid.columns();
        let topmost = grid.topmost_line();
        // Guard against an upstream `alacritty_terminal` quirk in `Term::line_to_string` that
        // indexes `grid[line - 1]` when `end.line == topmost` ends with `LEADING_WIDE_CHAR_SPACER`.
        if cols >= 2
            && range.end.line == topmost
            && range.end.column.0 + 1 >= cols
            && grid[topmost][Column(cols - 1)]
                .flags
                .contains(AlacFlags::LEADING_WIDE_CHAR_SPACER)
        {
            let is_lines = matches!(
                self.term.selection,
                Some(Selection {
                    ty: SelectionType::Lines,
                    ..
                })
            );
            return Some(self.extract_range_fallback(
                range.start,
                range.end,
                range.is_block,
                is_lines,
            ));
        }
        self.selected_text()
    }

    fn extract_range_fallback(
        &self,
        start: Point,
        end: Point,
        is_block: bool,
        is_lines: bool,
    ) -> String {
        let grid = self.term.grid();
        let cols = grid.columns();
        let mut out = String::new();
        for line_i32 in start.line.0..=end.line.0 {
            let line = Line(line_i32);
            let row = &grid[line];
            let c0 = if is_block || line == start.line {
                start.column.0
            } else {
                0
            };
            let c1 = if is_block || line == end.line {
                end.column.0.min(cols.saturating_sub(1))
            } else {
                cols.saturating_sub(1)
            };
            let mut row_str = String::new();
            for col in c0..=c1 {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                row_str.push(cell.c);
                if let Some(zw) = cell.zerowidth() {
                    for &zc in zw {
                        row_str.push(zc);
                    }
                }
            }
            if is_block {
                out.push_str(row_str.trim_end());
                if line_i32 < end.line.0 {
                    out.push('\n');
                }
            } else {
                let wrapped = cols > 0
                    && c1 + 1 >= cols
                    && row[Column(cols - 1)].flags.contains(AlacFlags::WRAPLINE);
                if wrapped {
                    out.push_str(&row_str);
                } else {
                    out.push_str(row_str.trim_end_matches(' '));
                    if line_i32 < end.line.0 {
                        out.push('\n');
                    }
                }
            }
        }
        if is_lines {
            out.push('\n');
        }
        out
    }

    fn extract_word_under_vi_cursor(&self) -> Option<String> {
        let grid = self.term.grid();
        let cols = grid.columns();
        if cols == 0 {
            return None;
        }
        let cur = self.clamp_point(self.term.vi_mode_cursor.point);
        let row = &grid[cur.line];
        let mut chars: Vec<(usize, char)> = Vec::with_capacity(cols);
        for col in 0..cols {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            chars.push((col, cell.c));
        }
        if chars.is_empty() {
            return None;
        }
        let mut idx = chars.partition_point(|&(col, _)| col < cur.column.0);
        if idx >= chars.len() {
            idx = chars.len() - 1;
        }
        if !is_vi_word_char(chars[idx].1) {
            let next_word = chars[idx..].iter().position(|&(_, c)| is_vi_word_char(c))?;
            idx += next_word;
        }
        let mut start = idx;
        while start > 0 && is_vi_word_char(chars[start - 1].1) {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len() && is_vi_word_char(chars[end].1) {
            end += 1;
        }
        let word: String = chars[start..end].iter().map(|&(_, c)| c).collect();
        (!word.is_empty()).then_some(word)
    }

    fn refresh_vi_search_preview(&mut self) {
        if self.vi.search_query.is_empty() {
            self.vi.clear_search_highlights();
            return;
        }
        let query = self.vi.search_query.clone();
        self.vi.search_highlights_active = true;
        self.vi.search_matches = self.find_all_vi_matches(&query);
        self.vi.search_matches_query = query;
        self.vi.search_matches_content_gen = self.content_generation;
        self.vi.search_match_index = None;
        self.vi.search_wrapped = false;
        self.vi.cached_search_snapshot = None;
    }

    fn ensure_vi_search_matches_fresh(&mut self) {
        if self.vi.search_query.is_empty() {
            self.vi.clear_search_highlights();
            return;
        }
        if self.vi.search_matches_content_gen == self.content_generation
            && self.vi.search_matches_query == self.vi.search_query
        {
            return;
        }
        let query = self.vi.search_query.clone();
        self.vi.search_matches = self.find_all_vi_matches(&query);
        self.vi.search_matches_query = query;
        self.vi.search_matches_content_gen = self.content_generation;
        self.vi.cached_search_snapshot = None;
        if let Some(idx) = self.vi.search_match_index
            && idx >= self.vi.search_matches.len()
        {
            self.vi.search_match_index = (!self.vi.search_matches.is_empty()).then_some(0);
        }
    }

    fn jump_to_vi_search_match(
        &mut self,
        direction: ViSearchDirection,
        count: usize,
    ) -> (Option<SelectionPoint>, usize) {
        self.vi.search_highlights_active = !self.vi.search_query.is_empty();
        self.ensure_vi_search_matches_fresh();
        let total = self.vi.search_matches.len();
        if total == 0 {
            self.vi.search_match_index = None;
            self.vi.search_wrapped = false;
            self.vi.cached_search_snapshot = None;
            self.bump_generation();
            return (None, 0);
        }

        let cur = self.clamp_point(self.term.vi_mode_cursor.point);
        let cur_pt = SelectionPoint {
            line: cur.line.0,
            col: cur.column.0,
        };
        let steps = count.clamp(1, MAX_VI_COUNT);

        let (first_idx, mut wrapped) = match direction {
            ViSearchDirection::Forward => {
                let pos = self
                    .vi
                    .search_matches
                    .partition_point(|m| m.start_point() <= cur_pt);
                if pos < total { (pos, false) } else { (0, true) }
            }
            ViSearchDirection::Backward => {
                let pos = self
                    .vi
                    .search_matches
                    .partition_point(|m| m.start_point() < cur_pt);
                if pos > 0 {
                    (pos - 1, false)
                } else {
                    (total - 1, true)
                }
            }
        };

        let extra = steps - 1;
        let final_idx = match direction {
            ViSearchDirection::Forward => {
                if first_idx + extra >= total {
                    wrapped = true;
                }
                (first_idx + extra) % total
            }
            ViSearchDirection::Backward => {
                if extra > first_idx {
                    wrapped = true;
                }
                let rem = extra % total;
                (first_idx + total - rem) % total
            }
        };

        let chosen = self.vi.search_matches[final_idx].start_point();
        self.vi.search_match_index = Some(final_idx);
        self.vi.search_wrapped = wrapped;
        self.vi.cached_search_snapshot = None;

        let alac_pt = self.clamp_selection_point(chosen);
        self.term.vi_mode_cursor.point = alac_pt;
        self.center_vi_cursor_if_offscreen();
        self.sync_vi_selection();
        self.flush_events();
        self.bump_generation();
        (Some(chosen), total)
    }

    /// Scans the ENTIRE retained scrollback + active screen (`topmost_line..=bottommost_line`),
    /// stitching soft-wrapped (`WRAPLINE`) continuation rows into logical lines so matches that
    /// cross line wraps are always found accurately.
    fn find_all_vi_matches(&self, query: &str) -> Vec<ViSearchMatch> {
        if query.is_empty() {
            return Vec::new();
        }
        let grid = self.term.grid();
        let cols = grid.columns();
        if cols == 0 {
            return Vec::new();
        }
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        if topmost > bottommost {
            return Vec::new();
        }

        let case_sensitive = query.chars().any(char::is_uppercase);
        let query_is_ascii = query.is_ascii();
        let ascii_needle: Vec<u8> = if query_is_ascii {
            if case_sensitive {
                query.as_bytes().to_vec()
            } else {
                query.bytes().map(|b| b.to_ascii_lowercase()).collect()
            }
        } else {
            Vec::new()
        };
        let ascii_finder = query_is_ascii.then(|| memmem::Finder::new(&ascii_needle));
        let unicode_needle = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };

        let mut out = Vec::new();
        let mut ascii_buf: Vec<u8> = Vec::with_capacity(cols);
        let mut text_buf = String::with_capacity(cols);
        let mut byte_map: Vec<(usize, i32, usize, usize)> = Vec::with_capacity(cols);

        let mut line_i32 = topmost;
        while line_i32 <= bottommost {
            let run_start = line_i32;
            let mut run_end = line_i32;
            while run_end < bottommost
                && grid[Line(run_end)][Column(cols - 1)]
                    .flags
                    .contains(AlacFlags::WRAPLINE)
            {
                run_end += 1;
            }
            line_i32 = run_end + 1;

            // Fast ASCII path (zero UTF-8/byte-map allocation on 99% of terminal lines).
            if let Some(ref finder) = ascii_finder {
                ascii_buf.clear();
                let mut pure_ascii = true;

                for cur_line in run_start..=run_end {
                    let row = &grid[Line(cur_line)];
                    let occupied = if cur_line < run_end {
                        cols
                    } else {
                        row.line_length().0.min(cols)
                    };
                    for col in 0..occupied {
                        let cell = &row[Column(col)];
                        let ch = cell.c;
                        if (ch as u32) < 0x80
                            && !cell.flags.intersects(WIDE_OR_SPACER)
                            && cell.zerowidth().is_none()
                        {
                            let raw = if ch == '\0' { b' ' } else { ch as u8 };
                            ascii_buf.push(if case_sensitive {
                                raw
                            } else {
                                raw.to_ascii_lowercase()
                            });
                        } else {
                            pure_ascii = false;
                            break;
                        }
                    }
                    if !pure_ascii {
                        break;
                    }
                }

                if pure_ascii {
                    let needle_len = ascii_needle.len();
                    let mut pos = 0usize;
                    while pos + needle_len <= ascii_buf.len() {
                        let Some(rel) = finder.find(&ascii_buf[pos..]) else {
                            break;
                        };
                        let m_start = pos + rel;
                        let m_end = m_start + needle_len;
                        let m_last = m_end - 1;

                        let start_line =
                            run_start.saturating_add(super::usize_to_i32_sat(m_start / cols));
                        let start_col = m_start % cols;
                        let end_line =
                            run_start.saturating_add(super::usize_to_i32_sat(m_last / cols));
                        let end_col = (m_last % cols) + 1;

                        out.push(ViSearchMatch {
                            start_line,
                            start_col,
                            end_line,
                            end_col,
                            start_abs_line: self.abs_tracker.line_to_abs(Line(start_line)),
                            end_abs_line: self.abs_tracker.line_to_abs(Line(end_line)),
                        });
                        if out.len() >= MAX_SEARCH_MATCHES {
                            return out;
                        }
                        pos = m_end;
                    }
                    continue;
                }
            }

            // Full Unicode / CJK / zero-width combining path across wrapped rows.
            text_buf.clear();
            byte_map.clear();
            for cur_line in run_start..=run_end {
                let row = &grid[Line(cur_line)];
                let occupied = if cur_line < run_end {
                    cols
                } else {
                    row.line_length().0.min(cols)
                };
                for col in 0..occupied {
                    let cell = &row[Column(col)];
                    if cell.flags.intersects(
                        AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER,
                    ) {
                        continue;
                    }
                    let span = if cell.flags.contains(AlacFlags::WIDE_CHAR) {
                        2
                    } else {
                        1
                    };
                    let col_end = (col + span).min(cols);
                    let ch = if cell.c == '\0' { ' ' } else { cell.c };
                    push_mapped_char(
                        &mut text_buf,
                        &mut byte_map,
                        ch,
                        cur_line,
                        col,
                        col_end,
                        case_sensitive,
                    );
                    if let Some(zw) = cell.zerowidth() {
                        for &z in zw {
                            push_mapped_char(
                                &mut text_buf,
                                &mut byte_map,
                                z,
                                cur_line,
                                col,
                                col_end,
                                case_sensitive,
                            );
                        }
                    }
                }
            }

            if text_buf.len() < unicode_needle.len() || byte_map.is_empty() {
                continue;
            }
            let mut search_pos = 0usize;
            while search_pos < text_buf.len()
                && let Some(rel) = text_buf[search_pos..].find(&unicode_needle)
            {
                let m_start = search_pos + rel;
                let m_end = m_start + unicode_needle.len();

                let s_idx = byte_map.partition_point(|&(b, _, _, _)| b < m_start);
                let &(_, start_line, start_col, _) = byte_map
                    .get(s_idx)
                    .or_else(|| byte_map.last())
                    .unwrap_or(&(0, run_start, 0, 1));

                let e_idx = byte_map
                    .partition_point(|&(b, _, _, _)| b < m_end)
                    .saturating_sub(1);
                let &(_, end_line, _, end_col) = byte_map
                    .get(e_idx)
                    .or_else(|| byte_map.last())
                    .unwrap_or(&(0, start_line, start_col, start_col + 1));

                out.push(ViSearchMatch {
                    start_line,
                    start_col,
                    end_line,
                    end_col,
                    start_abs_line: self.abs_tracker.line_to_abs(Line(start_line)),
                    end_abs_line: self.abs_tracker.line_to_abs(Line(end_line)),
                });
                if out.len() >= MAX_SEARCH_MATCHES {
                    return out;
                }
                search_pos = m_end;
            }
        }

        out
    }
}

#[inline]
fn resolve_shifted_ascii(ch: char, shift: bool) -> char {
    if shift && ch.is_ascii_lowercase() {
        ch.to_ascii_uppercase()
    } else {
        ch
    }
}

#[inline]
fn is_vi_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn pop_trailing_word(buf: &mut String) {
    while buf.chars().next_back().is_some_and(char::is_whitespace) {
        buf.pop();
    }
    while buf.chars().next_back().is_some_and(|c| !c.is_whitespace()) {
        buf.pop();
    }
}

#[inline]
fn push_mapped_char(
    text: &mut String,
    byte_map: &mut Vec<(usize, i32, usize, usize)>,
    ch: char,
    line: i32,
    col_start: usize,
    col_end: usize,
    case_sensitive: bool,
) {
    if case_sensitive {
        byte_map.push((text.len(), line, col_start, col_end));
        text.push(ch);
    } else if ch.is_ascii() {
        byte_map.push((text.len(), line, col_start, col_end));
        text.push(ch.to_ascii_lowercase());
    } else {
        for lc in ch.to_lowercase() {
            byte_map.push((text.len(), line, col_start, col_end));
            text.push(lc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::TerminalSize;

    #[test]
    fn vi_mode_motions_over_viewport_and_scrollback() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 5), 100);
        for i in 0..12 {
            engine.process_bytes(format!("  alpha{i:02} beta{i:02} gamma{i:02}\r\n").as_bytes());
        }

        engine.enter_vi_mode();
        assert!(engine.is_vi_mode());
        assert!(
            engine
                .mode_flags()
                .contains(pawsh_core::TerminalModeFlags::VI_MODE)
        );

        // gg -> top of scrollback history
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('g'), Modifiers::empty()),
            ViKeyOutcome::Handled
        );
        assert_eq!(engine.vi_state().pending_operator, Some("g"));
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('g'), Modifiers::empty()),
            ViKeyOutcome::Handled
        );
        let top_line = engine.term.grid().topmost_line().0;
        let top_state = engine.vi_state();
        assert_eq!(
            top_state.cursor,
            SelectionPoint {
                line: top_line,
                col: 0
            }
        );
        assert_eq!(top_state.buffer_line, 1);
        assert_eq!(top_state.total_lines, engine.history_len() + 5);
        assert_eq!(engine.display_offset(), engine.history_len());

        // ^ -> first non-blank cell ("alpha00" starts at col 2)
        engine.vi_handle_key(KeyCode::Char('^'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 2);

        // w -> start of "beta00" (col 10)
        engine.vi_handle_key(KeyCode::Char('w'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 10);

        // e -> end of "beta00" (col 15)
        engine.vi_handle_key(KeyCode::Char('e'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 15);

        // b -> back to start of "beta00" (col 10)
        engine.vi_handle_key(KeyCode::Char('b'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 10);

        // ge -> end of previous word ("alpha00" ends at col 8)
        engine.vi_handle_key(KeyCode::Char('g'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('e'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 8);

        // 0 -> col 0, $ -> last occupied col on line
        engine.vi_handle_key(KeyCode::Char('0'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 0);
        engine.vi_handle_key(KeyCode::Char('$'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 23);

        // H / M / L viewport motions
        engine.vi_handle_key(KeyCode::Char('L'), Modifiers::SHIFT);
        let low_line = engine.vi_state().cursor.line;
        engine.vi_handle_key(KeyCode::Char('M'), Modifiers::SHIFT);
        let mid_line = engine.vi_state().cursor.line;
        engine.vi_handle_key(KeyCode::Char('H'), Modifiers::SHIFT);
        let high_line = engine.vi_state().cursor.line;
        assert!(high_line < mid_line && mid_line < low_line);

        // Ctrl+d moves down, Ctrl+u moves back up
        let before_down = engine.vi_state().cursor.line;
        engine.vi_handle_key(KeyCode::Char('d'), Modifiers::CTRL);
        assert!(engine.vi_state().cursor.line > before_down);
        engine.vi_handle_key(KeyCode::Char('u'), Modifiers::CTRL);
        assert_eq!(engine.vi_state().cursor.line, before_down);

        // G -> bottom of grid
        engine.vi_handle_key(KeyCode::Char('G'), Modifiers::SHIFT);
        assert_eq!(engine.vi_state().cursor.line, 4);
        assert_eq!(engine.display_offset(), 0);
        assert_eq!(engine.vi_state().buffer_line, engine.vi_state().total_lines);
    }

    #[test]
    fn vi_mode_j_k_auto_scroll_across_viewport_boundaries_in_scrollback() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 6), 500);
        for i in 0..40 {
            engine.process_bytes(format!("line_{i:03}\r\n").as_bytes());
        }
        let history = engine.history_len();
        assert!(
            history >= 30,
            "expected >=30 scrollback lines, got {history}"
        );

        engine.enter_vi_mode();
        assert_eq!(engine.display_offset(), 0);

        // Move to top of active viewport (line 0), still at display_offset 0.
        engine.vi_goto_point(SelectionPoint { line: 0, col: 0 });
        assert_eq!(engine.display_offset(), 0);

        // Stepping `k` across the top viewport boundary MUST auto-scroll upward one line at a time.
        for step in 1..=15 {
            engine.vi_handle_key(KeyCode::Char('k'), Modifiers::empty());
            assert_eq!(engine.vi_state().cursor.line, -step);
            assert_eq!(
                engine.display_offset(),
                usize::try_from(step).expect("positive step")
            );
        }

        // Count prefix `20k` scrolls cleanly further into scrollback, clamping at topmost_line.
        engine.vi_handle_key(KeyCode::Char('2'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('0'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('k'), Modifiers::empty());
        let topmost = engine.term.grid().topmost_line().0;
        let expected_after_20k = (-15 - 20).max(topmost);
        assert_eq!(engine.vi_state().cursor.line, expected_after_20k);
        assert_eq!(
            engine.display_offset(),
            usize::try_from(-expected_after_20k).expect("non-negative offset")
        );

        // Stepping `j` down past the bottom viewport edge MUST auto-scroll downward.
        let start_offset = engine.display_offset();
        // Move through the 5 remaining rows of current viewport without scrolling yet.
        for _ in 0..5 {
            engine.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());
        }
        assert_eq!(engine.display_offset(), start_offset);

        // One more `j` crosses bottom edge -> display_offset decreases by 1!
        engine.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());
        assert_eq!(engine.display_offset(), start_offset - 1);

        // `100j` clamps cleanly at bottommost_line with display_offset == 0.
        engine.vi_handle_key(KeyCode::Char('1'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('0'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('0'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.line, 5);
        assert_eq!(engine.display_offset(), 0);
    }

    #[test]
    fn vi_mode_page_half_page_paragraph_and_numbered_goto_motions() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 8), 500);
        for p in 0..10 {
            engine.process_bytes(format!("para{p}_line1\r\npara{p}_line2\r\n\r\n").as_bytes());
        }
        let history = engine.history_len();
        assert!(history >= 20);

        engine.enter_vi_mode();
        // Ctrl+b (full page up) scrolls up by 8 rows
        engine.vi_handle_key(KeyCode::Char('b'), Modifiers::CTRL);
        assert_eq!(engine.display_offset(), 8);

        // Ctrl+f (full page down) scrolls back to 0
        engine.vi_handle_key(KeyCode::Char('f'), Modifiers::CTRL);
        assert_eq!(engine.display_offset(), 0);

        // Ctrl+u (half page up = 4) twice -> offset 8
        engine.vi_handle_key(KeyCode::Char('u'), Modifiers::CTRL);
        assert_eq!(engine.display_offset(), 4);
        engine.vi_handle_key(KeyCode::Char('u'), Modifiers::CTRL);
        assert_eq!(engine.display_offset(), 8);

        // Ctrl+d (half page down = 4) -> offset 4
        engine.vi_handle_key(KeyCode::Char('d'), Modifiers::CTRL);
        assert_eq!(engine.display_offset(), 4);

        // `{` jumps up across paragraphs into scrollback & auto-scrolls
        let line_before = engine.vi_state().cursor.line;
        for _ in 0..5 {
            engine.vi_handle_key(KeyCode::Char('{'), Modifiers::empty());
        }
        assert!(engine.vi_state().cursor.line < line_before);
        assert!(engine.display_offset() > 4);

        // `}` jumps down across paragraphs toward bottom
        let high_line = engine.vi_state().cursor.line;
        for _ in 0..12 {
            engine.vi_handle_key(KeyCode::Char('}'), Modifiers::empty());
        }
        assert!(engine.vi_state().cursor.line > high_line);

        // `5gg` jumps to 1-based buffer line 5 and centers viewport
        engine.vi_handle_key(KeyCode::Char('5'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('g'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('g'), Modifiers::empty());
        assert_eq!(engine.vi_state().buffer_line, 5);
        assert!(engine.display_offset() > 0);

        // `10G` jumps to 1-based buffer line 10
        engine.vi_handle_key(KeyCode::Char('1'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('0'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('G'), Modifiers::SHIFT);
        assert_eq!(engine.vi_state().buffer_line, 10);

        // `zz` centers cursor, `zt` puts cursor at top, `zb` puts cursor at bottom
        engine.vi_handle_key(KeyCode::Char('z'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('t'), Modifiers::empty());
        let vp_row_top =
            engine.vi_state().cursor.line + i32::try_from(engine.display_offset()).expect("offset");
        assert_eq!(vp_row_top, 0);

        engine.vi_handle_key(KeyCode::Char('z'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('b'), Modifiers::empty());
        let vp_row_bot =
            engine.vi_state().cursor.line + i32::try_from(engine.display_offset()).expect("offset");
        assert_eq!(vp_row_bot, 7);
    }

    #[test]
    fn vi_mode_visual_char_line_block_selection_and_yank() {
        let mut engine = TerminalEngine::new(TerminalSize::new(30, 5), 50);
        engine.process_bytes(b"abcd efgh\r\n1234 5678\r\nwxyz 9999\r\n");

        // Char selection (`v`) + yank (`y`)
        engine.enter_vi_mode();
        engine.vi_goto_point(SelectionPoint { line: 0, col: 0 });
        engine.vi_handle_key(KeyCode::Char('v'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('3'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('l'), Modifiers::empty());
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty()),
            ViKeyOutcome::Yanked("abcd".to_string())
        );
        assert!(!engine.is_vi_mode());

        // Line selection (`V`) + yank (`y`)
        engine.enter_vi_mode();
        engine.vi_goto_point(SelectionPoint { line: 0, col: 2 });
        engine.vi_handle_key(KeyCode::Char('V'), Modifiers::SHIFT);
        engine.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty()),
            ViKeyOutcome::Yanked("abcd efgh\n1234 5678\n".to_string())
        );

        // Block selection (`Ctrl+v`) + yank (`y`)
        engine.enter_vi_mode();
        engine.vi_goto_point(SelectionPoint { line: 0, col: 5 });
        engine.vi_handle_key(KeyCode::Char('v'), Modifiers::CTRL);
        engine.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('l'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('l'), Modifiers::empty());
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty()),
            ViKeyOutcome::Yanked("efg\n567".to_string())
        );

        // Normal-mode `yy` yanks current logical line and exits Vi mode
        engine.enter_vi_mode();
        engine.vi_goto_point(SelectionPoint { line: 1, col: 3 });
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty()),
            ViKeyOutcome::Handled
        );
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty()),
            ViKeyOutcome::Yanked("1234 5678\n".to_string())
        );
        assert!(!engine.is_vi_mode());
    }

    #[test]
    fn vi_mode_multi_screen_scrollback_visual_selection_wrapped_lines_and_live_output() {
        let mut engine = TerminalEngine::new(TerminalSize::new(20, 5), 500);
        // Line 0 wraps across 2 physical rows (26 chars on 20-col terminal).
        engine.process_bytes(b"WRAPPED_START_0123456789XY\r\n");
        for i in 1..=25 {
            engine.process_bytes(format!("row_{i:02}\r\n").as_bytes());
        }

        engine.enter_vi_mode();
        // Jump to very top of scrollback (`gg`) -> wrapped line start.
        engine.vi_handle_key(KeyCode::Char('g'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('g'), Modifiers::empty());
        assert!(engine.display_offset() > 15);

        // Start linewise visual selection (`V`), scroll down across multiple screens (`12j`),
        // and even receive live background output mid-selection!
        engine.vi_handle_key(KeyCode::Char('V'), Modifiers::SHIFT);
        engine.vi_handle_key(KeyCode::Char('1'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('2'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());

        // Simulate live agent output arriving while user is selecting in scrollback.
        engine.process_bytes(b"live_stream_1\r\nlive_stream_2\r\nlive_stream_3\r\n");

        // Move 1 more line down and yank — absolute anchor MUST stay pinned on WRAPPED_START!
        engine.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());
        let outcome = engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty());
        let ViKeyOutcome::Yanked(yanked) = outcome else {
            panic!("expected Yanked outcome, got {outcome:?}");
        };
        assert!(
            yanked.starts_with("WRAPPED_START_0123456789XY\nrow_01\n"),
            "wrapped scrollback line should unwrap cleanly without spurious newline: {yanked:?}"
        );
        assert!(yanked.contains("row_12\n"), "missing row_12 in {yanked:?}");
        // Exiting Vi mode after yank from live-bottom entry restores display_offset == 0.
        assert!(!engine.is_vi_mode());
        assert_eq!(engine.display_offset(), 0);
    }

    #[test]
    fn vi_mode_forward_backward_search_full_buffer_wrapped_and_highlights() {
        let mut engine = TerminalEngine::new(TerminalSize::new(20, 4), 200);
        // Put a soft-wrapped match deep in scrollback (crosses column 20!).
        engine.process_bytes(b"0123456789012345NEEDLE_WRAP_TOP\r\n");
        for i in 0..20 {
            engine.process_bytes(format!("filler_{i:02}\r\n").as_bytes());
        }
        engine.process_bytes(b"needle_mid_here\r\n");
        for i in 20..35 {
            engine.process_bytes(format!("filler_{i:02}\r\n").as_bytes());
        }
        engine.process_bytes(b"needle_bottom\r\n");

        engine.enter_vi_mode();
        assert_eq!(engine.display_offset(), 0);

        // `?` backward search from bottom finds matches deep in scrollback & across soft wrap!
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('?'), Modifiers::SHIFT),
            ViKeyOutcome::SearchPromptOpened(ViSearchDirection::Backward)
        );
        for ch in "needle".chars() {
            engine.vi_handle_key(KeyCode::Char(ch), Modifiers::empty());
        }
        // Live preview highlight snapshot exists while typing!
        let preview = engine
            .vi_search_matches_snapshot()
            .expect("live preview matches");
        assert_eq!(preview.matches.len(), 3);

        assert_eq!(
            engine.vi_handle_key(KeyCode::Enter, Modifiers::empty()),
            ViKeyOutcome::SearchExecuted {
                found: true,
                match_count: 3
            }
        );
        let st1 = engine.vi_state();
        assert_eq!(st1.search_match_index, Some(2));
        let bottom_match_line = st1.cursor.line;

        // `n` continues backward -> jumps off-screen into scrollback (`needle_mid_here`) & scrolls!
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('n'), Modifiers::empty()),
            ViKeyOutcome::SearchExecuted {
                found: true,
                match_count: 3
            }
        );
        let st2 = engine.vi_state();
        assert_eq!(st2.search_match_index, Some(1));
        assert!(st2.cursor.line < bottom_match_line);
        assert!(
            engine.display_offset() > 0,
            "expected viewport to scroll to off-screen match"
        );

        // `n` again -> jumps to wrapped `NEEDLE_WRAP_TOP` at very top of scrollback!
        engine.vi_handle_key(KeyCode::Char('n'), Modifiers::empty());
        let st3 = engine.vi_state();
        assert_eq!(st3.search_match_index, Some(0));
        assert_eq!(st3.cursor.col, 16);
        let snap = engine
            .vi_search_matches_snapshot()
            .expect("expected highlight snapshot");
        assert_eq!(snap.active_index, Some(0));
        assert!(
            snap.matches[0].end_abs_line > snap.matches[0].abs_line,
            "wrapped match must span 2 rows: {:?}",
            snap.matches[0]
        );

        // `n` again -> wraps cleanly around from top of scrollback back to bottom match!
        engine.vi_handle_key(KeyCode::Char('n'), Modifiers::empty());
        let st4 = engine.vi_state();
        assert_eq!(st4.search_match_index, Some(2));
        assert!(st4.search_wrapped);
        assert_eq!(st4.cursor.line, bottom_match_line);

        // `N` reverses direction (now forward -> wraps from bottom back to match 0!)
        engine.vi_handle_key(KeyCode::Char('N'), Modifiers::SHIFT);
        assert_eq!(engine.vi_state().search_match_index, Some(0));
        assert!(engine.vi_state().search_wrapped);

        // Cancelling a new `/` search with `Esc` restores the prior query without moving cursor!
        let pos_before_cancel = engine.vi_state().cursor;
        engine.vi_handle_key(KeyCode::Char('/'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('x'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Escape, Modifiers::empty());
        assert_eq!(engine.vi_state().cursor, pos_before_cancel);
        assert_eq!(engine.vi_state().search_query, "needle");
        assert!(!engine.vi_state().search_input_active);

        // First Esc clears visual selection; second Esc exits Vi mode & restores viewport!
        engine.vi_handle_key(KeyCode::Char('v'), Modifiers::empty());
        assert_eq!(
            engine.vi_handle_key(KeyCode::Escape, Modifiers::empty()),
            ViKeyOutcome::Handled
        );
        assert!(engine.is_vi_mode());
        assert_eq!(engine.vi_state().selection_mode, ViSelectionMode::None);
        assert_eq!(
            engine.vi_handle_key(KeyCode::Escape, Modifiers::empty()),
            ViKeyOutcome::Exited
        );
        assert!(!engine.is_vi_mode());
        assert_eq!(engine.display_offset(), 0);
        assert!(engine.vi_search_matches_snapshot().is_none());
    }

    #[test]
    fn vi_mode_alternate_screen_and_empty_scrollback_are_clamped_and_panic_free() {
        // Test 1: Alternate screen (0 scrollback) with aggressive motions, search, and selection.
        let mut engine = TerminalEngine::new(TerminalSize::new(30, 5), 200);
        for i in 0..20 {
            engine.process_bytes(format!("primary_{i:02}\r\n").as_bytes());
        }
        // Enter alternate screen (DECSET 1049)
        engine.process_bytes(b"\x1b[?1049h\x1b[1;1Halt_top\r\nalt_mid\r\nalt_bot");
        assert!(
            engine
                .mode_flags()
                .contains(pawsh_core::TerminalModeFlags::ALT_SCREEN)
        );
        assert_eq!(engine.history_len(), 0);

        engine.enter_vi_mode();
        for (code, mods) in [
            (KeyCode::Char('9'), Modifiers::empty()),
            (KeyCode::Char('9'), Modifiers::empty()),
            (KeyCode::Char('k'), Modifiers::empty()),
            (KeyCode::Char('u'), Modifiers::CTRL),
            (KeyCode::Char('b'), Modifiers::CTRL),
            (KeyCode::Char('{'), Modifiers::empty()),
            (KeyCode::Char('g'), Modifiers::empty()),
            (KeyCode::Char('g'), Modifiers::empty()),
            (KeyCode::Char('M'), Modifiers::SHIFT),
            (KeyCode::Char('d'), Modifiers::CTRL),
            (KeyCode::Char('f'), Modifiers::CTRL),
            (KeyCode::Char('}'), Modifiers::empty()),
            (KeyCode::Char('G'), Modifiers::SHIFT),
        ] {
            let _ = engine.vi_handle_key(code, mods);
            let st = engine.vi_state();
            assert!(st.cursor.line >= 0 && st.cursor.line < 5);
            assert_eq!(engine.display_offset(), 0);
        }

        // Search and yank work cleanly on alternate screen.
        let found = engine
            .vi_search_execute("alt_mid", ViSearchDirection::Backward)
            .expect("match in alt screen");
        assert_eq!(found, SelectionPoint { line: 1, col: 0 });
        engine.vi_handle_key(KeyCode::Char('V'), Modifiers::SHIFT);
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty()),
            ViKeyOutcome::Yanked("alt_mid\n".to_string())
        );

        // Test 2: 1-row terminal with empty scrollback (previously panicked on `M`!).
        let mut tiny = TerminalEngine::new(TerminalSize::new(10, 1), 0);
        tiny.process_bytes(b"hello");
        tiny.enter_vi_mode();
        tiny.vi_handle_key(KeyCode::Char('M'), Modifiers::SHIFT);
        tiny.vi_handle_key(KeyCode::Char('H'), Modifiers::SHIFT);
        tiny.vi_handle_key(KeyCode::Char('L'), Modifiers::SHIFT);
        tiny.vi_handle_key(KeyCode::Char('k'), Modifiers::empty());
        tiny.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());
        assert_eq!(tiny.vi_state().cursor.line, 0);

        // Test 3: Alt-screen switch arriving while Vi mode is scrolled deep into primary scrollback.
        engine.process_bytes(b"\x1b[?1049l");
        engine.enter_vi_mode();
        engine.vi_motion(ViMotionKind::TopOfHistory);
        assert!(engine.vi_state().cursor.line < 0);
        engine.process_bytes(b"\x1b[?1049h\x1b[1;1Hswapped");
        // Must sanitize cursor and never panic on next motion!
        engine.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());
        assert!(engine.vi_state().cursor.line >= 0 && engine.vi_state().cursor.line < 5);
    }

    #[test]
    fn vi_mode_star_hash_word_search_and_char_find_and_swap_ends() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 100);
        engine.process_bytes(b"foo(bar) alpha\r\nsecond\r\nalpha_two alpha\r\n");

        engine.enter_vi_mode();
        engine.vi_motion(ViMotionKind::TopOfHistory);

        // `f(` -> col 3, `%` -> matching `)` at col 7, `t ` -> col 7, `;` repeats
        engine.vi_handle_key(KeyCode::Char('f'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('('), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 3);
        engine.vi_handle_key(KeyCode::Char('%'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 7);

        // Move onto "alpha" (col 9) and press `*` -> searches "alpha" forward
        engine.vi_goto_point(SelectionPoint {
            line: engine.term.grid().topmost_line().0,
            col: 9,
        });
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('*'), Modifiers::empty()),
            ViKeyOutcome::SearchExecuted {
                found: true,
                match_count: 3
            }
        );
        assert_eq!(engine.vi_state().search_query, "alpha");

        // Visual char selection + `o` swaps anchor and cursor
        engine.vi_goto_point(SelectionPoint { line: 0, col: 0 });
        engine.vi_handle_key(KeyCode::Char('v'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('4'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('l'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 4);
        engine.vi_handle_key(KeyCode::Char('o'), Modifiers::empty());
        assert_eq!(engine.vi_state().cursor.col, 0);
    }

    #[test]
    fn vi_mode_word_and_wrap_motions_auto_scroll_across_viewport_edges() {
        let mut engine = TerminalEngine::new(TerminalSize::new(16, 4), 200);
        // Write 12 lines with multiple words + a wrapped line crossing viewport boundary.
        for i in 0..10 {
            engine.process_bytes(format!("wordA{i:02} wordB{i:02}\r\n").as_bytes());
        }
        engine.process_bytes(b"wrap_part1_12345wrap_part2\r\n");
        let history = engine.history_len();
        assert!(history >= 8);

        engine.enter_vi_mode();
        // Start at top of live viewport (`Line(0), Col(0)`), `display_offset == 0`.
        engine.vi_goto_point(SelectionPoint { line: 0, col: 0 });
        assert_eq!(engine.display_offset(), 0);

        // `b` (word backward) crosses the top viewport boundary -> auto-scrolls into scrollback!
        engine.vi_handle_key(KeyCode::Char('b'), Modifiers::empty());
        assert!(engine.vi_state().cursor.line < 0);
        assert!(engine.display_offset() > 0);

        // `w` repeatedly crosses back past the bottom viewport boundary -> auto-scrolls down!
        let offset_up = engine.display_offset();
        for _ in 0..20 {
            engine.vi_handle_key(KeyCode::Char('w'), Modifiers::empty());
        }
        assert!(engine.display_offset() < offset_up);
    }

    #[test]
    fn vi_mode_unicode_cjk_full_buffer_search_and_backward_scrollback_yank() {
        let mut engine = TerminalEngine::new(TerminalSize::new(20, 4), 200);
        engine.process_bytes("顶部日志：错误代码XYZ\r\n".as_bytes());
        for i in 0..12 {
            engine.process_bytes(format!("普通输出行 {i:02}\r\n").as_bytes());
        }
        engine.process_bytes("底部结尾：错误代码abc\r\n".as_bytes());

        engine.enter_vi_mode();
        // Backward search for CJK text finds match at top of scrollback and scrolls viewport!
        let first = engine
            .vi_search_execute("错误代码", ViSearchDirection::Backward)
            .expect("bottom CJK match");
        let second = engine
            .vi_search_next()
            .expect("top CJK match in scrollback");
        assert!(second.line < first.line);
        assert!(engine.display_offset() > 0);

        let snap = engine
            .vi_search_matches_snapshot()
            .expect("CJK highlight snapshot");
        assert_eq!(snap.matches.len(), 2);
        assert_eq!(snap.active_index, Some(0));

        // Backward charwise visual selection (`v`) from bottom up into scrollback + yank (`y`)!
        engine.vi_motion(ViMotionKind::BottomOfGrid);
        engine.vi_handle_key(KeyCode::Char('k'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('$'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('v'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('g'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('g'), Modifiers::empty());
        let outcome = engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty());
        let ViKeyOutcome::Yanked(yanked) = outcome else {
            panic!("expected Yanked, got {outcome:?}");
        };
        assert!(yanked.contains("顶部日志：错误代码XYZ"), "got {yanked:?}");
        assert!(yanked.contains("底部结尾：错误代码abc"), "got {yanked:?}");
    }

    #[test]
    fn vi_mode_restores_pre_entry_scroll_offset_and_suspends_collapsed_blocks() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 5), 200);
        // Emit an OSC 133 command block with multi-line output, then collapse it.
        engine.process_bytes(
            b"\x1b]133;A\x07$ \x1b]133;B\x07echo demo\r\n\x1b]133;C\x07hidden_secret_line_1\r\nhidden_secret_line_2\r\nhidden_secret_line_3\r\n\x1b]133;D;0\x07",
        );
        for i in 0..10 {
            engine.process_bytes(format!("after_{i:02}\r\n").as_bytes());
        }
        let block_id = engine.command_blocks().first().expect("block").id;
        assert!(engine.toggle_block_collapsed(block_id));

        // Scroll up 4 lines BEFORE entering Vi mode.
        engine.scroll_lines(4);
        assert_eq!(engine.display_offset(), 4);

        engine.enter_vi_mode();
        // While in Vi mode, snapshot shows uncollapsed physical rows so secret text is navigable/searchable.
        let found = engine
            .vi_search_execute("hidden_secret_line_2", ViSearchDirection::Backward)
            .expect("should find text inside collapsed block");
        assert!(found.line < 0);
        let snap_in_vi = engine.sync_snapshot();
        assert!(
            snap_in_vi.rows.iter().any(|r| {
                let text: String = r.cells.iter().map(|c| c.ch).collect();
                text.contains("hidden_secret_line_2")
            }),
            "expected physical row visible in Vi mode snapshot"
        );

        // Exiting Vi mode restores the pre-Vi scroll offset (4) and keeps the block collapsed!
        engine.exit_vi_mode();
        assert_eq!(engine.display_offset(), 4);
        assert!(engine.has_collapsed_blocks());
    }

    #[test]
    fn vi_mode_clears_preexisting_mouse_selection_on_entry() {
        let mut engine = TerminalEngine::new(TerminalSize::new(30, 5), 100);
        for i in 0..10 {
            engine.process_bytes(format!("row_{i:02} alpha beta\r\n").as_bytes());
        }

        // Create an active mouse selection before entering Vi mode.
        engine.start_selection_at(0, 0);
        engine.update_selection_at(5, 0);
        assert!(engine.has_selection());

        // Entering Vi mode must clear the pre-existing mouse selection so motions don't drag it.
        engine.enter_vi_mode();
        assert!(!engine.has_selection());
        assert_eq!(engine.vi_state().selection_mode, ViSelectionMode::None);

        engine.vi_handle_key(KeyCode::Char('k'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('w'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('l'), Modifiers::empty());
        assert!(
            !engine.has_selection(),
            "stale mouse selection must not resurface during Vi motions"
        );
    }

    #[test]
    fn vi_mode_search_highlights_stay_inactive_after_reentry_and_cache_arc_across_motions() {
        let mut engine = TerminalEngine::new(TerminalSize::new(30, 5), 100);
        for i in 0..15 {
            engine.process_bytes(format!("line_{i:02} needle\r\n").as_bytes());
        }

        engine.enter_vi_mode();
        assert!(
            engine
                .vi_search_execute("needle", ViSearchDirection::Backward)
                .is_some()
        );

        // Steady motions reuse the exact cached Arc<SearchMatchSnapshot> in O(1).
        let snap1 = engine
            .vi_search_matches_snapshot()
            .expect("active search highlights");
        engine.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());
        let snap2 = engine
            .vi_search_matches_snapshot()
            .expect("cached search highlights after motion");
        assert!(
            Arc::ptr_eq(&snap1, &snap2),
            "expected O(1) Arc::clone reuse across cursor motions"
        );

        // Cancelling a new `/` prompt with `Esc` restores the prior highlights & active index.
        let active_before = snap1.active_index;
        engine.vi_handle_key(KeyCode::Char('/'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('z'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Escape, Modifiers::empty());
        let restored = engine
            .vi_search_matches_snapshot()
            .expect("restored highlights after Esc cancel");
        assert_eq!(restored.active_index, active_before);

        // Exit and re-enter Vi mode: motions MUST NOT resurface stale highlights from the prior session.
        engine.exit_vi_mode();
        engine.enter_vi_mode();
        engine.vi_handle_key(KeyCode::Char('j'), Modifiers::empty());
        assert!(
            engine.vi_search_matches_snapshot().is_none(),
            "stale previous-session search highlights must not resurface on re-entry"
        );

        // Cancelling `/` when no highlights were active in this session keeps highlights off.
        engine.vi_handle_key(KeyCode::Char('/'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('x'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Escape, Modifiers::empty());
        assert!(engine.vi_search_matches_snapshot().is_none());

        // Explicitly pressing `n` repeats the saved query and activates highlights cleanly.
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('n'), Modifiers::empty()),
            ViKeyOutcome::SearchExecuted {
                found: true,
                match_count: 15
            }
        );
        assert!(engine.vi_search_matches_snapshot().is_some());
    }

    #[test]
    fn vi_mode_yy_topmost_leading_wide_char_spacer_fallback_preserves_trailing_newline() {
        // Construct a 5-col terminal where topmost line ends with a LEADING_WIDE_CHAR_SPACER
        // (`"abcd"` fills cols 0..4, then wide CJK `'汉'` wraps to the next line leaving col 4 as spacer).
        let mut engine = TerminalEngine::new(TerminalSize::new(5, 3), 0);
        engine.process_bytes("abcd汉".as_bytes());
        let topmost = engine.term.grid().topmost_line();
        assert!(
            engine.term.grid()[topmost][Column(4)]
                .flags
                .contains(AlacFlags::LEADING_WIDE_CHAR_SPACER)
        );

        // 1. Charwise `v$` on the wrapped topmost row hits `extract_range_fallback` with
        //    `is_lines = false` (no trailing newline).
        engine.enter_vi_mode();
        engine.vi_goto_point(SelectionPoint {
            line: topmost.0,
            col: 0,
        });
        engine.vi_handle_key(KeyCode::Char('v'), Modifiers::empty());
        engine.vi_handle_key(KeyCode::Char('$'), Modifiers::empty());
        assert_eq!(
            engine.selection_range().map(|r| r.end.line),
            Some(topmost),
            "charwise selection must end on topmost to exercise fallback"
        );
        let char_outcome = engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty());
        assert_eq!(char_outcome, ViKeyOutcome::Yanked("abcd".to_string()));

        // 2. Normal-mode `yy` (`SelectionType::Lines`, `selection_mode == None`) when `topmost`
        //    ends with `LEADING_WIDE_CHAR_SPACER` and is not wrapped onto line 1 MUST hit
        //    `extract_range_fallback(..., is_lines = true)` and preserve the trailing `\n`.
        engine.term.grid_mut()[topmost][Column(4)]
            .flags
            .remove(AlacFlags::WRAPLINE);
        engine.enter_vi_mode();
        engine.vi_goto_point(SelectionPoint {
            line: topmost.0,
            col: 0,
        });
        assert_eq!(engine.vi_state().selection_mode, ViSelectionMode::None);
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty()),
            ViKeyOutcome::Handled
        );
        let outcome = engine.vi_handle_key(KeyCode::Char('y'), Modifiers::empty());
        assert_eq!(
            outcome,
            ViKeyOutcome::Yanked("abcd\n".to_string()),
            "yy must include trailing newline on topmost leading-wide-spacer fallback"
        );
    }
}
