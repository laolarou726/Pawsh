//! Vi / Copy Mode state machine over the live terminal grid and scrollback buffer.
//!
//! Supports full keyboard navigation (`h/j/k/l`, `w/b/e`, `W/B/E`, `0/$`, `^`, `g/G`,
//! `Ctrl+u`/`Ctrl+d`, `Ctrl+b`/`Ctrl+f`, `H/M/L`, optional numeric count prefixes),
//! forward & backward search (`/`, `?`, `n`, `N` with smart-case matching and wrap-around),
//! visual selection modes (character `v`, line `V`, rectangular block `Ctrl+v`),
//! yank text extraction (`y`), and clean exit (`Esc` / `q` / `Ctrl+c`).

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags as AlacFlags;
use alacritty_terminal::vi_mode::ViMotion;
use pawsh_core::{KeyCode, Modifiers, SelectionPoint};

use super::TerminalEngine;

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
}

/// Logical Vi cursor motion primitive over viewport and scrollback history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ViMotionKind {
    Left,
    Down,
    Up,
    Right,
    WordForward,
    WordBackward,
    WordEnd,
    BigWordForward,
    BigWordBackward,
    BigWordEnd,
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
}

/// Result of dispatching a keystroke to [`TerminalEngine::vi_handle_key`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViKeyOutcome {
    /// Key was consumed by Vi mode (motion, count, mode switch, search input edit).
    Handled,
    /// Active selection was yanked and Vi mode exited cleanly.
    Yanked(String),
    /// Vi mode exited cleanly (`Esc` with no selection, `q`, or `Ctrl+c`).
    Exited,
    /// Entered interactive `/` or `?` search prompt.
    SearchPromptOpened(ViSearchDirection),
    /// Search prompt submitted and executed.
    SearchExecuted { found: bool, match_count: usize },
    /// Key was not bound in the current Vi state.
    Ignored,
}

/// Read-only snapshot of the engine's current Vi / Copy Mode state (for status bar / HUD rendering).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViModeState {
    pub active: bool,
    pub cursor: SelectionPoint,
    pub selection_mode: ViSelectionMode,
    pub search_input_active: bool,
    pub search_direction: ViSearchDirection,
    pub search_query: String,
    pub count_prefix: Option<usize>,
}

/// Internal Vi / Copy Mode controller embedded inside [`TerminalEngine`].
#[derive(Clone, Debug, Default)]
pub(crate) struct ViController {
    selection_mode: ViSelectionMode,
    selection_anchor: Option<Point>,
    search_input_active: bool,
    search_direction: ViSearchDirection,
    search_query: String,
    count_prefix: Option<usize>,
}

impl ViController {
    pub(crate) fn clear_selection(&mut self) {
        self.selection_mode = ViSelectionMode::None;
        self.selection_anchor = None;
    }

    pub(crate) fn reset(&mut self) {
        self.clear_selection();
        self.search_input_active = false;
        self.count_prefix = None;
    }

    pub(crate) fn clear_all(&mut self) {
        self.reset();
        self.search_direction = ViSearchDirection::Forward;
        self.search_query.clear();
    }
}

const MAX_VI_COUNT: usize = 10_000;

impl TerminalEngine {
    /// Returns `true` when Vi / Copy Mode is currently active.
    #[inline]
    pub fn is_vi_mode(&self) -> bool {
        self.term.mode().contains(TermMode::VI)
    }

    /// Returns a snapshot of the current Vi / Copy Mode cursor, visual selection, and search state.
    pub fn vi_state(&self) -> ViModeState {
        let pt = self.term.vi_mode_cursor.point;
        ViModeState {
            active: self.is_vi_mode(),
            cursor: SelectionPoint {
                line: pt.line.0,
                col: pt.column.0,
            },
            selection_mode: self.vi.selection_mode,
            search_input_active: self.vi.search_input_active,
            search_direction: self.vi.search_direction,
            search_query: self.vi.search_query.clone(),
            count_prefix: self.vi.count_prefix,
        }
    }

    /// Enters Vi / Copy Mode (no-op if already active).
    pub fn enter_vi_mode(&mut self) {
        if self.is_vi_mode() {
            return;
        }
        self.vi.reset();
        self.term.toggle_vi_mode();
        self.flush_events();
        self.bump_generation();
    }

    /// Exits Vi / Copy Mode, clearing any Vi visual selection and pending search prompt.
    pub fn exit_vi_mode(&mut self) {
        if !self.is_vi_mode() {
            return;
        }
        self.vi.reset();
        self.term.selection = None;
        self.term.toggle_vi_mode();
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

    /// Executes a single Vi cursor motion `count` times (`count == 0` treated as `1`).
    pub fn vi_motion_repeat(&mut self, motion: ViMotionKind, count: usize) {
        if !self.is_vi_mode() {
            return;
        }
        let repeat = count.clamp(1, MAX_VI_COUNT);
        match motion {
            ViMotionKind::Left => self.run_alac_motion(ViMotion::Left, repeat),
            ViMotionKind::Down => self.run_alac_motion(ViMotion::Down, repeat),
            ViMotionKind::Up => self.run_alac_motion(ViMotion::Up, repeat),
            ViMotionKind::Right => self.run_alac_motion(ViMotion::Right, repeat),
            ViMotionKind::WordForward => self.run_alac_motion(ViMotion::SemanticRight, repeat),
            ViMotionKind::WordBackward => self.run_alac_motion(ViMotion::SemanticLeft, repeat),
            ViMotionKind::WordEnd => self.run_alac_motion(ViMotion::SemanticRightEnd, repeat),
            ViMotionKind::BigWordForward => self.run_alac_motion(ViMotion::WordRight, repeat),
            ViMotionKind::BigWordBackward => self.run_alac_motion(ViMotion::WordLeft, repeat),
            ViMotionKind::BigWordEnd => self.run_alac_motion(ViMotion::WordRightEnd, repeat),
            ViMotionKind::LineStart => self.run_alac_motion(ViMotion::First, 1),
            ViMotionKind::LineEnd => self.run_alac_motion(ViMotion::Last, 1),
            ViMotionKind::FirstNonBlank => self.run_alac_motion(ViMotion::FirstOccupied, 1),
            ViMotionKind::ViewportHigh => self.run_alac_motion(ViMotion::High, 1),
            ViMotionKind::ViewportMiddle => self.run_alac_motion(ViMotion::Middle, 1),
            ViMotionKind::ViewportLow => self.run_alac_motion(ViMotion::Low, 1),
            ViMotionKind::TopOfHistory => {
                let target = Point::new(self.term.grid().topmost_line(), Column(0));
                self.term.scroll_display(Scroll::Top);
                self.term.vi_goto_point(target);
            }
            ViMotionKind::BottomOfGrid => {
                let target = Point::new(self.term.grid().bottommost_line(), Column(0));
                self.term.scroll_display(Scroll::Bottom);
                self.term.vi_goto_point(target);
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
    /// and scrolls the viewport to keep it visible.
    pub fn vi_goto_point(&mut self, point: SelectionPoint) {
        if !self.is_vi_mode() {
            return;
        }
        let clamped = self.clamp_selection_point(point);
        self.term.vi_goto_point(clamped);
        self.sync_vi_selection();
        self.flush_events();
        self.bump_generation();
    }

    /// Sets or toggles the active Vi visual selection mode (`v`, `V`, `Ctrl+v`).
    ///
    /// Passing the currently active mode clears visual selection; switching between
    /// `Char`, `Line`, and `Block` preserves the existing selection anchor.
    pub fn vi_set_selection_mode(&mut self, mode: ViSelectionMode) {
        if !self.is_vi_mode() {
            return;
        }
        if mode == ViSelectionMode::None || self.vi.selection_mode == mode {
            self.vi.selection_mode = ViSelectionMode::None;
            self.vi.selection_anchor = None;
            self.term.selection = None;
        } else {
            if self.vi.selection_anchor.is_none() {
                self.vi.selection_anchor = Some(self.term.vi_mode_cursor.point);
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
        if !self.is_vi_mode() {
            return None;
        }
        let text = self.selected_text()?;
        self.exit_vi_mode();
        Some(text)
    }

    /// Opens the interactive Vi search prompt in `direction` (`/` or `?`).
    pub fn vi_start_search(&mut self, direction: ViSearchDirection) {
        if !self.is_vi_mode() {
            return;
        }
        self.vi.search_input_active = true;
        self.vi.search_direction = direction;
        self.vi.search_query.clear();
        self.vi.count_prefix = None;
        self.bump_generation();
    }

    /// Appends a character to the active Vi search prompt buffer.
    pub fn vi_search_push_char(&mut self, ch: char) {
        if self.is_vi_mode() && self.vi.search_input_active {
            self.vi.search_query.push(ch);
            self.bump_generation();
        }
    }

    /// Removes the trailing character from the active Vi search prompt buffer.
    pub fn vi_search_pop_char(&mut self) {
        if self.is_vi_mode() && self.vi.search_input_active {
            self.vi.search_query.pop();
            self.bump_generation();
        }
    }

    /// Cancels interactive Vi search input without changing the cursor position.
    pub fn vi_search_cancel(&mut self) {
        if self.vi.search_input_active {
            self.vi.search_input_active = false;
            self.bump_generation();
        }
    }

    /// Executes a Vi search across viewport + scrollback in `direction`, jumping the Vi cursor
    /// to the nearest match in that direction (wrapping around the buffer).
    ///
    /// Uses Vim-style smart-case matching (case-insensitive when `query` is all lowercase,
    /// case-sensitive if `query` contains any uppercase character).
    pub fn vi_search_execute(
        &mut self,
        query: &str,
        direction: ViSearchDirection,
    ) -> Option<SelectionPoint> {
        if !self.is_vi_mode() {
            return None;
        }
        self.vi.search_input_active = false;
        self.vi.search_direction = direction;
        self.vi.search_query = query.to_string();
        if query.is_empty() {
            self.bump_generation();
            return None;
        }
        let (found, _) = self.jump_to_vi_search_match(query, direction);
        found
    }

    /// Jumps to the next match in the active search direction (`n`).
    pub fn vi_search_next(&mut self) -> Option<SelectionPoint> {
        if !self.is_vi_mode() || self.vi.search_query.is_empty() {
            return None;
        }
        let query = self.vi.search_query.clone();
        let dir = self.vi.search_direction;
        self.jump_to_vi_search_match(&query, dir).0
    }

    /// Jumps to the previous match in the opposite search direction (`N`).
    pub fn vi_search_prev(&mut self) -> Option<SelectionPoint> {
        if !self.is_vi_mode() || self.vi.search_query.is_empty() {
            return None;
        }
        let query = self.vi.search_query.clone();
        let dir = self.vi.search_direction.opposite();
        self.jump_to_vi_search_match(&query, dir).0
    }

    /// Full Vi / Copy Mode key dispatcher handling motions, counts, search (`/`, `?`, `n`, `N`),
    /// visual modes (`v`, `V`, `Ctrl+v`), yank (`y`), and exit (`Esc`, `q`, `Ctrl+c`).
    pub fn vi_handle_key(&mut self, code: KeyCode, modifiers: Modifiers) -> ViKeyOutcome {
        if !self.is_vi_mode() {
            return ViKeyOutcome::Ignored;
        }

        // Interactive search prompt input mode.
        if self.vi.search_input_active {
            return match code {
                KeyCode::Escape => {
                    self.vi_search_cancel();
                    ViKeyOutcome::Handled
                }
                KeyCode::Backspace => {
                    self.vi_search_pop_char();
                    ViKeyOutcome::Handled
                }
                KeyCode::Enter => {
                    let query = self.vi.search_query.clone();
                    let dir = self.vi.search_direction;
                    self.vi.search_input_active = false;
                    if query.is_empty() {
                        self.bump_generation();
                        return ViKeyOutcome::SearchExecuted {
                            found: false,
                            match_count: 0,
                        };
                    }
                    let (found, count) = self.jump_to_vi_search_match(&query, dir);
                    ViKeyOutcome::SearchExecuted {
                        found: found.is_some(),
                        match_count: count,
                    }
                }
                KeyCode::Char(c) if !modifiers.intersects(Modifiers::CTRL | Modifiers::ALT) => {
                    let resolved = if modifiers.contains(Modifiers::SHIFT) && c.is_ascii_lowercase()
                    {
                        c.to_ascii_uppercase()
                    } else {
                        c
                    };
                    self.vi_search_push_char(resolved);
                    ViKeyOutcome::Handled
                }
                KeyCode::Char('c') if modifiers == Modifiers::CTRL => {
                    self.vi_search_cancel();
                    ViKeyOutcome::Handled
                }
                _ => ViKeyOutcome::Ignored,
            };
        }

        let ctrl = modifiers.contains(Modifiers::CTRL);
        let shift = modifiers.contains(Modifiers::SHIFT);
        let alt_or_super = modifiers.intersects(Modifiers::ALT | Modifiers::SUPER);
        if alt_or_super {
            return ViKeyOutcome::Ignored;
        }

        // Ctrl-prefixed bindings (`Ctrl+u`, `Ctrl+d`, `Ctrl+b`, `Ctrl+f`, `Ctrl+v`, `Ctrl+c`).
        if ctrl {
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

        match code {
            KeyCode::Escape => {
                self.vi.count_prefix = None;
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
                let ch = if shift && raw_ch.is_ascii_lowercase() {
                    raw_ch.to_ascii_uppercase()
                } else {
                    raw_ch
                };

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
                    return ViKeyOutcome::Handled;
                }

                let count = self.vi.count_prefix.take().unwrap_or(1);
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
                    'g' => {
                        self.vi_motion(ViMotionKind::TopOfHistory);
                        ViKeyOutcome::Handled
                    }
                    'G' => {
                        self.vi_motion(ViMotionKind::BottomOfGrid);
                        ViKeyOutcome::Handled
                    }
                    'H' => {
                        self.vi_motion(ViMotionKind::ViewportHigh);
                        ViKeyOutcome::Handled
                    }
                    'M' => {
                        self.vi_motion(ViMotionKind::ViewportMiddle);
                        ViKeyOutcome::Handled
                    }
                    'L' => {
                        self.vi_motion(ViMotionKind::ViewportLow);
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
                    'y' => match self.vi_yank() {
                        Some(text) => ViKeyOutcome::Yanked(text),
                        None => ViKeyOutcome::Ignored,
                    },
                    '/' => {
                        self.vi_start_search(ViSearchDirection::Forward);
                        ViKeyOutcome::SearchPromptOpened(ViSearchDirection::Forward)
                    }
                    '?' => {
                        self.vi_start_search(ViSearchDirection::Backward);
                        ViKeyOutcome::SearchPromptOpened(ViSearchDirection::Backward)
                    }
                    'n' => {
                        for _ in 0..count {
                            if self.vi_search_next().is_none() {
                                break;
                            }
                        }
                        ViKeyOutcome::Handled
                    }
                    'N' => {
                        for _ in 0..count {
                            if self.vi_search_prev().is_none() {
                                break;
                            }
                        }
                        ViKeyOutcome::Handled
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

    fn run_alac_motion(&mut self, motion: ViMotion, repeat: usize) {
        for _ in 0..repeat {
            self.term.vi_motion(motion);
        }
    }

    fn vi_scroll_delta(&mut self, delta: i32) {
        let grid = self.term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let cur = self.term.vi_mode_cursor.point;
        let target_line = (cur.line.0 - delta).clamp(topmost, bottommost);
        self.term.scroll_display(Scroll::Delta(delta));
        self.term
            .vi_goto_point(Point::new(Line(target_line), cur.column));
    }

    fn sync_vi_selection(&mut self) {
        let sel_type = match self.vi.selection_mode {
            ViSelectionMode::None => return,
            ViSelectionMode::Char => SelectionType::Simple,
            ViSelectionMode::Line => SelectionType::Lines,
            ViSelectionMode::Block => SelectionType::Block,
        };
        let anchor = self
            .vi
            .selection_anchor
            .unwrap_or(self.term.vi_mode_cursor.point);
        let cursor = self.term.vi_mode_cursor.point;
        let mut selection = Selection::new(sel_type, anchor, Side::Left);
        selection.update(cursor, Side::Right);
        selection.include_all();
        self.term.selection = Some(selection);
    }

    fn jump_to_vi_search_match(
        &mut self,
        query: &str,
        direction: ViSearchDirection,
    ) -> (Option<SelectionPoint>, usize) {
        let matches = self.find_all_vi_matches(query);
        let total = matches.len();
        if total == 0 {
            self.bump_generation();
            return (None, 0);
        }

        let cur = self.term.vi_mode_cursor.point;
        let cur_pt = SelectionPoint {
            line: cur.line.0,
            col: cur.column.0,
        };

        let chosen = match direction {
            ViSearchDirection::Forward => matches
                .iter()
                .copied()
                .find(|&pt| pt > cur_pt)
                .unwrap_or(matches[0]),
            ViSearchDirection::Backward => matches
                .iter()
                .copied()
                .rfind(|&pt| pt < cur_pt)
                .unwrap_or(matches[total - 1]),
        };

        let alac_pt = self.clamp_selection_point(chosen);
        self.term.vi_goto_point(alac_pt);
        self.sync_vi_selection();
        self.flush_events();
        self.bump_generation();
        (Some(chosen), total)
    }

    fn find_all_vi_matches(&self, query: &str) -> Vec<SelectionPoint> {
        if query.is_empty() {
            return Vec::new();
        }
        let case_sensitive = query.chars().any(char::is_uppercase);
        let needle = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };

        let grid = self.term.grid();
        let cols = grid.columns();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let mut out = Vec::new();

        for line_i32 in topmost..=bottommost {
            let row = &grid[Line(line_i32)];
            let mut text = String::with_capacity(cols);
            let mut byte_to_col: Vec<(usize, usize)> = Vec::with_capacity(cols);

            for col in 0..cols {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let ch = if cell.c == '\0' { ' ' } else { cell.c };
                if case_sensitive {
                    byte_to_col.push((text.len(), col));
                    text.push(ch);
                } else {
                    for lc in ch.to_lowercase() {
                        byte_to_col.push((text.len(), col));
                        text.push(lc);
                    }
                }
                if let Some(zw) = cell.zerowidth() {
                    for &z in zw {
                        if case_sensitive {
                            byte_to_col.push((text.len(), col));
                            text.push(z);
                        } else {
                            for lc in z.to_lowercase() {
                                byte_to_col.push((text.len(), col));
                                text.push(lc);
                            }
                        }
                    }
                }
            }

            let mut search_pos = 0usize;
            while let Some(rel) = text[search_pos..].find(&needle) {
                let byte_idx = search_pos + rel;
                let pos = byte_to_col.partition_point(|&(b, _)| b < byte_idx);
                let col = byte_to_col
                    .get(pos)
                    .or_else(|| byte_to_col.last())
                    .map_or(0, |&(_, c)| c);
                out.push(SelectionPoint {
                    line: line_i32,
                    col,
                });
                let step = text[byte_idx..].chars().next().map_or(1, char::len_utf8);
                search_pos = byte_idx + step;
                if search_pos >= text.len() {
                    break;
                }
            }
        }
        out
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

        // g -> top of scrollback history
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('g'), Modifiers::empty()),
            ViKeyOutcome::Handled
        );
        let top_line = engine.term.grid().topmost_line().0;
        assert_eq!(
            engine.vi_state().cursor,
            SelectionPoint {
                line: top_line,
                col: 0
            }
        );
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
    }

    #[test]
    fn vi_mode_forward_backward_search_and_escape_flow() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 100);
        engine.process_bytes(b"needle one\r\nmiddle\r\nneedle two\r\nend\r\nneedle three\r\n");

        engine.enter_vi_mode();
        engine.vi_motion(ViMotionKind::TopOfHistory);

        // Interactive `/` search
        assert_eq!(
            engine.vi_handle_key(KeyCode::Char('/'), Modifiers::empty()),
            ViKeyOutcome::SearchPromptOpened(ViSearchDirection::Forward)
        );
        for ch in "needle".chars() {
            engine.vi_handle_key(KeyCode::Char(ch), Modifiers::empty());
        }
        assert_eq!(
            engine.vi_handle_key(KeyCode::Enter, Modifiers::empty()),
            ViKeyOutcome::SearchExecuted {
                found: true,
                match_count: 3
            }
        );
        let first_jump = engine.vi_state().cursor;

        // `n` jumps forward to next match, `N` jumps back
        engine.vi_handle_key(KeyCode::Char('n'), Modifiers::empty());
        let second_jump = engine.vi_state().cursor;
        assert!(second_jump > first_jump);

        engine.vi_handle_key(KeyCode::Char('N'), Modifiers::SHIFT);
        assert_eq!(engine.vi_state().cursor, first_jump);

        // `?` backward search
        let pt = engine
            .vi_search_execute("middle", ViSearchDirection::Backward)
            .expect("expected match");
        assert_eq!(engine.vi_state().cursor, pt);

        // First Esc clears visual selection; second Esc exits Vi mode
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
    }
}
