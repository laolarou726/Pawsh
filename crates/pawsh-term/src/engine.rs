use std::sync::Arc;

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags as AlacFlags, LineLength};
use alacritty_terminal::term::{Config as TermConfig, TermMode, point_to_viewport};
use alacritty_terminal::vte::ansi::{
    ClearMode, Color as AnsiColor, CursorShape as AnsiCursorShape, Handler, NamedColor, Processor,
};
use parking_lot::Mutex;
use pawsh_core::{
    CellFlags, ColorSpec, CursorShape, CursorState, KeyCode, Modifiers, MouseButton,
    MouseEventKind, RgbColor, SelectionPoint, TerminalCell, TerminalInputEvent, TerminalModeFlags,
    TerminalSelection, TerminalSize, TerminalSnapshot,
};

/// Default scrollback history capacity (10,000 lines).
pub const DEFAULT_SCROLLBACK_LINES: usize = 10_000;

/// Minimum supported grid dimensions enforced by `alacritty_terminal`.
const MIN_COLS: u16 = 2;
const MIN_ROWS: u16 = 1;

#[derive(Clone, Copy, Debug)]
struct TermDimensions {
    cols: usize,
    rows: usize,
}

impl TermDimensions {
    fn from_terminal_size(size: TerminalSize) -> Self {
        Self {
            cols: size.cols.max(MIN_COLS) as usize,
            rows: size.rows.max(MIN_ROWS) as usize,
        }
    }
}

impl Dimensions for TermDimensions {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Default)]
struct EngineEventBuffer {
    pending_title: Option<Option<String>>,
    bell_count: u64,
    pty_writes: Vec<Vec<u8>>,
    clipboard_store: Option<String>,
}

#[derive(Clone, Default)]
struct EngineEventProxy {
    buffer: Arc<Mutex<EngineEventBuffer>>,
}

impl EngineEventProxy {
    fn drain(&self) -> EngineEventBuffer {
        let mut guard = self.buffer.lock();
        std::mem::take(&mut *guard)
    }
}

impl EventListener for EngineEventProxy {
    fn send_event(&self, event: TermEvent) {
        let mut guard = self.buffer.lock();
        match event {
            TermEvent::Title(title) => {
                guard.pending_title = Some(Some(title));
            }
            TermEvent::ResetTitle => {
                guard.pending_title = Some(None);
            }
            TermEvent::Bell => {
                guard.bell_count = guard.bell_count.saturating_add(1);
            }
            TermEvent::PtyWrite(text) => {
                guard.pty_writes.push(text.into_bytes());
            }
            TermEvent::ClipboardStore(_, text) => {
                guard.clipboard_store = Some(text);
            }
            TermEvent::Wakeup
            | TermEvent::MouseCursorDirty
            | TermEvent::CursorBlinkingChange
            | TermEvent::ClipboardLoad(_, _)
            | TermEvent::ColorRequest(_, _)
            | TermEvent::TextAreaSizeRequest(_)
            | TermEvent::Exit
            | TermEvent::ChildExit(_) => {}
        }
    }
}

/// High-performance VT/ANSI terminal emulator wrapping `alacritty_terminal::Term`
/// and `vte::ansi::Processor`.
pub struct TerminalEngine {
    size: TerminalSize,
    scrollback_lines: usize,
    term: Term<EngineEventProxy>,
    parser: Processor,
    event_proxy: EngineEventProxy,
    title: Option<String>,
    title_dirty: bool,
    bell_pending: bool,
    bell_count: u64,
    pty_writes: Vec<Vec<u8>>,
    clipboard_store: Option<String>,
    generation: u64,
}

impl TerminalEngine {
    /// Creates a new terminal engine with the specified initial grid size and scrollback capacity.
    pub fn new(size: TerminalSize, scrollback_lines: usize) -> Self {
        let sanitized = sanitize_size(size);
        let dims = TermDimensions::from_terminal_size(sanitized);
        let event_proxy = EngineEventProxy::default();
        let config = TermConfig {
            scrolling_history: scrollback_lines,
            ..TermConfig::default()
        };
        let mut term = Term::new(config, &dims, event_proxy.clone());
        term.is_focused = true;

        Self {
            size: sanitized,
            scrollback_lines,
            term,
            parser: Processor::new(),
            event_proxy,
            title: None,
            title_dirty: false,
            bell_pending: false,
            bell_count: 0,
            pty_writes: Vec::new(),
            clipboard_store: None,
            generation: 0,
        }
    }

    /// Creates a new terminal engine with [`DEFAULT_SCROLLBACK_LINES`] (10,000 lines).
    pub fn with_default_scrollback(size: TerminalSize) -> Self {
        Self::new(size, DEFAULT_SCROLLBACK_LINES)
    }

    /// Feeds raw VT/ANSI output bytes from a PTY or SSH stream into the terminal parser.
    pub fn process_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.parser.advance(&mut self.term, bytes);
        self.flush_events();
        self.bump_generation();
    }

    /// Resizes the terminal grid and reflows/adjusts visible content.
    pub fn resize(&mut self, size: TerminalSize) {
        let sanitized = sanitize_size(size);
        let dims_changed = sanitized.cols != self.size.cols || sanitized.rows != self.size.rows;
        self.size = sanitized;
        if dims_changed {
            let dims = TermDimensions::from_terminal_size(sanitized);
            self.term.resize(dims);
            self.flush_events();
            self.bump_generation();
        }
    }

    /// Updates the maximum scrollback line capacity without losing live screen content.
    pub fn set_scrollback_capacity(&mut self, scrollback_lines: usize) {
        if self.scrollback_lines == scrollback_lines {
            return;
        }
        self.scrollback_lines = scrollback_lines;
        let config = TermConfig {
            scrolling_history: scrollback_lines,
            ..TermConfig::default()
        };
        self.term.set_options(config);
        self.flush_events();
        self.bump_generation();
    }

    /// Resets the terminal emulator state (equivalent to RIS).
    pub fn reset(&mut self) {
        self.term.reset_state();
        self.title = None;
        self.title_dirty = false;
        self.flush_events();
        self.bump_generation();
    }

    /// Updates focus state tracked by the underlying terminal.
    pub fn set_focused(&mut self, focused: bool) {
        if self.term.is_focused != focused {
            self.term.is_focused = focused;
            self.bump_generation();
        }
    }

    /// Returns the current sanitized grid dimensions.
    pub fn size(&self) -> TerminalSize {
        self.size
    }

    /// Returns the configured maximum scrollback capacity in lines.
    pub fn scrollback_capacity(&self) -> usize {
        self.scrollback_lines
    }

    /// Returns the number of lines currently scrolled up into scrollback history (`0` = live bottom).
    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Returns the number of scrollback history lines currently retained above the live viewport.
    pub fn history_len(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Scrolls the viewport by `delta` lines (positive scrolls up into history, negative down).
    pub fn scroll_lines(&mut self, delta: i32) {
        if delta == 0 {
            return;
        }
        let grid = self.term.grid();
        let history = grid.history_size().min(i32::MAX as usize) as i32;
        let current = grid.display_offset().min(i32::MAX as usize) as i32;
        let target = current.saturating_add(delta).clamp(0, history);
        let clamped_delta = target - current;
        if clamped_delta == 0 {
            return;
        }
        let before = self.term.grid().display_offset();
        self.term.scroll_display(Scroll::Delta(clamped_delta));
        self.flush_events();
        if self.term.grid().display_offset() != before {
            self.bump_generation();
        }
    }

    /// Backward-compatible alias for [`Self::scroll_lines`].
    pub fn scroll_display(&mut self, delta_lines: i32) {
        self.scroll_lines(delta_lines);
    }

    /// Scrolls up one full viewport page into scrollback history.
    pub fn scroll_page_up(&mut self) {
        let before = self.term.grid().display_offset();
        self.term.scroll_display(Scroll::PageUp);
        self.flush_events();
        if self.term.grid().display_offset() != before {
            self.bump_generation();
        }
    }

    /// Scrolls down one full viewport page toward the live bottom.
    pub fn scroll_page_down(&mut self) {
        let before = self.term.grid().display_offset();
        self.term.scroll_display(Scroll::PageDown);
        self.flush_events();
        if self.term.grid().display_offset() != before {
            self.bump_generation();
        }
    }

    /// Scrolls to the very top of retained scrollback history.
    pub fn scroll_to_top(&mut self) {
        let before = self.term.grid().display_offset();
        self.term.scroll_display(Scroll::Top);
        self.flush_events();
        if self.term.grid().display_offset() != before {
            self.bump_generation();
        }
    }

    /// Resets viewport scrollback offset back to the live bottom line.
    pub fn scroll_to_bottom(&mut self) {
        let before = self.term.grid().display_offset();
        self.term.scroll_display(Scroll::Bottom);
        self.flush_events();
        if self.term.grid().display_offset() != before {
            self.bump_generation();
        }
    }

    /// Clears all retained scrollback history lines (like CSI 3 J) and resets scroll offset to 0.
    pub fn clear_scrollback(&mut self) {
        let had_history = self.history_len() > 0 || self.display_offset() > 0;
        self.term.clear_screen(ClearMode::Saved);
        self.flush_events();
        if had_history {
            self.bump_generation();
        }
    }

    /// Converts a viewport-relative `(col, row)` coordinate into a grid [`SelectionPoint`]
    /// accounting for the current scrollback `display_offset`.
    pub fn viewport_to_point(&self, col: usize, row: usize) -> SelectionPoint {
        let cols = self.term.columns();
        let rows = self.term.screen_lines();
        let clamped_col = col.min(cols.saturating_sub(1));
        let clamped_row = row.min(rows.saturating_sub(1));
        let line = clamped_row as i32 - self.display_offset() as i32;
        SelectionPoint {
            line,
            col: clamped_col,
        }
    }

    /// Begins a new text selection at grid coordinate `point`.
    pub fn start_selection(&mut self, point: SelectionPoint, block: bool) {
        let alac_point = self.clamp_selection_point(point);
        let ty = if block {
            SelectionType::Block
        } else {
            SelectionType::Simple
        };
        self.term.selection = Some(Selection::new(ty, alac_point, Side::Left));
        self.bump_generation();
    }

    /// Begins a normal text selection at viewport cell `(col, row)`.
    pub fn start_selection_at(&mut self, col: usize, row: usize) {
        let point = self.viewport_to_point(col, row);
        self.start_selection(point, false);
    }

    /// Begins a rectangular block text selection at viewport cell `(col, row)`.
    pub fn start_block_selection_at(&mut self, col: usize, row: usize) {
        let point = self.viewport_to_point(col, row);
        self.start_selection(point, true);
    }

    /// Extends the active text selection endpoint to grid coordinate `point`.
    pub fn update_selection(&mut self, point: SelectionPoint) {
        let alac_point = self.clamp_selection_point(point);
        if let Some(selection) = &mut self.term.selection {
            selection.update(alac_point, Side::Right);
            selection.include_all();
            self.bump_generation();
        }
    }

    /// Extends the active text selection endpoint to viewport cell `(col, row)`.
    pub fn update_selection_at(&mut self, col: usize, row: usize) {
        let point = self.viewport_to_point(col, row);
        self.update_selection(point);
    }

    /// Selects the semantic word (or matching bracket expression) at viewport cell `(col, row)`.
    pub fn select_word(&mut self, col: usize, row: usize) {
        let point = self.viewport_to_point(col, row);
        let alac_point = self.clamp_selection_point(point);
        self.term.selection = Some(Selection::new(
            SelectionType::Semantic,
            alac_point,
            Side::Left,
        ));
        self.bump_generation();
    }

    /// Selects the entire logical line (including soft-wrapped continuation lines) at viewport `row`.
    pub fn select_line(&mut self, row: usize) {
        let point = self.viewport_to_point(0, row);
        let alac_point = self.clamp_selection_point(point);
        self.term.selection = Some(Selection::new(
            SelectionType::Lines,
            alac_point,
            Side::Left,
        ));
        self.bump_generation();
    }

    /// Clears the active text selection.
    pub fn clear_selection(&mut self) {
        if self.term.selection.take().is_some() {
            self.bump_generation();
        }
    }

    /// Returns the currently selected text, if any.
    pub fn selected_text(&self) -> Option<String> {
        self.term.selection_to_string()
    }

    /// Returns `true` if viewport cell `(col, row)` is inside the active selection.
    pub fn is_viewport_cell_selected(&self, col: usize, row: usize) -> bool {
        let Some(range) = self.selection_range() else {
            return false;
        };
        let point = self.viewport_to_point(col, row);
        let alac_point = Point::new(Line(point.line), Column(point.col));
        if range.contains(alac_point) {
            return true;
        }
        // Highlight leading wide character cell if its trailing spacer is selected.
        let grid = self.term.grid();
        if alac_point.line >= grid.topmost_line()
            && alac_point.line <= grid.bottommost_line()
            && alac_point.column.0 < grid.columns()
        {
            let cell = &grid[alac_point.line][alac_point.column];
            if cell.flags.contains(AlacFlags::WIDE_CHAR)
                && alac_point.column.0 + 1 < grid.columns()
            {
                return range.contains(Point::new(alac_point.line, Column(alac_point.column.0 + 1)));
            }
        }
        false
    }

    /// Searches scrollback history and visible screen for `query` (case-insensitive).
    ///
    /// Returns matches as `(line, start_col, end_col)` where `line == 0` is the top row
    /// of the live grid, negative `line` values index scrollback history, and `start_col..end_col`
    /// is the half-open column range covering the match.
    pub fn search_text(&self, query: &str) -> Vec<(i32, usize, usize)> {
        self.search_text_with_options(query, false)
    }

    /// Searches scrollback history and visible screen for `query` with configurable case sensitivity.
    pub fn search_text_with_options(
        &self,
        query: &str,
        case_sensitive: bool,
    ) -> Vec<(i32, usize, usize)> {
        if query.is_empty() {
            return Vec::new();
        }

        let needle: Vec<char> = if case_sensitive {
            query.chars().collect()
        } else {
            query.chars().flat_map(|c| c.to_lowercase()).collect()
        };
        if needle.is_empty() {
            return Vec::new();
        }

        let grid = self.term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let mut results = Vec::new();
        let mut line_chars: Vec<(char, usize, usize)> = Vec::new();

        for line_idx in topmost..=bottommost {
            line_chars.clear();
            let row = &grid[Line(line_idx)];
            let occupied_cols = row.line_length().0;
            if occupied_cols == 0 {
                continue;
            }

            for col in 0..occupied_cols {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let span = if cell.flags.contains(AlacFlags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
                let col_end = col + span;
                push_search_char(&mut line_chars, cell.c, col, col_end, case_sensitive);
                if let Some(zw) = cell.zerowidth() {
                    for &zc in zw {
                        push_search_char(&mut line_chars, zc, col, col_end, case_sensitive);
                    }
                }
            }

            if line_chars.len() < needle.len() {
                continue;
            }

            let mut idx = 0;
            let max_start = line_chars.len() - needle.len();
            while idx <= max_start {
                let matched = needle
                    .iter()
                    .enumerate()
                    .all(|(offset, &expected)| line_chars[idx + offset].0 == expected);
                if matched {
                    let start_col = line_chars[idx].1;
                    let end_col = line_chars[idx + needle.len() - 1].2;
                    results.push((line_idx, start_col, end_col));
                    idx += needle.len();
                } else {
                    idx += 1;
                }
            }
        }

        results
    }

    /// Extracts an immutable [`TerminalSnapshot`] ready for GPUI rendering.
    pub fn snapshot(&self) -> TerminalSnapshot {
        let grid = self.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let history_size = grid.history_size();
        let display_offset = grid.display_offset().min(history_size);

        let mut cells = Vec::with_capacity(cols * rows);
        for row_idx in 0..rows {
            let line = Line(row_idx as i32 - display_offset as i32);
            let grid_row = &grid[line];
            for col_idx in 0..cols {
                cells.push(convert_cell(&grid_row[Column(col_idx)]));
            }
        }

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

        TerminalSnapshot {
            size: snapshot_size,
            cells,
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
        }
    }

    /// Encodes a structured [`TerminalInputEvent`] into VT/xterm wire bytes for the active modes.
    pub fn encode_input(&self, event: &TerminalInputEvent) -> Vec<u8> {
        let mode = *self.term.mode();
        match event {
            TerminalInputEvent::RawBytes(bytes) => bytes.clone(),
            TerminalInputEvent::Text(text) => text.as_bytes().to_vec(),
            TerminalInputEvent::Paste(text) => encode_paste(text, mode),
            TerminalInputEvent::FocusChanged(focused) => {
                if mode.contains(TermMode::FOCUS_IN_OUT) {
                    if *focused {
                        b"\x1b[I".to_vec()
                    } else {
                        b"\x1b[O".to_vec()
                    }
                } else {
                    Vec::new()
                }
            }
            TerminalInputEvent::Resize(_) => Vec::new(),
            TerminalInputEvent::Key { code, modifiers } => encode_key(*code, *modifiers, mode),
            TerminalInputEvent::Mouse {
                kind,
                button,
                col,
                row,
                modifiers,
            } => encode_mouse(*kind, *button, *col, *row, *modifiers, mode),
        }
    }

    /// Returns the active window/tab title set via OSC 0/2, if any.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Returns `Some(new_title)` if the OSC title changed since the last call.
    pub fn take_title_change(&mut self) -> Option<Option<String>> {
        if self.title_dirty {
            self.title_dirty = false;
            Some(self.title.clone())
        } else {
            None
        }
    }

    /// Returns `true` if a BEL (0x07) was received since the last call, clearing the pending flag.
    pub fn take_bell(&mut self) -> bool {
        std::mem::take(&mut self.bell_pending)
    }

    /// Returns whether an unacknowledged BEL event is pending.
    pub fn has_bell(&self) -> bool {
        self.bell_pending
    }

    /// Returns the cumulative count of BEL (0x07) events processed by this engine.
    pub fn bell_count(&self) -> u64 {
        self.bell_count
    }

    /// Drains any pending terminal response bytes (e.g. DSR `\x1b[6n`, DA `\x1b[c`)
    /// that should be written back to the PTY/SSH transport.
    pub fn take_pty_writes(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.pty_writes)
    }

    /// Drains the latest OSC 52 clipboard write request, if any.
    pub fn take_clipboard_store(&mut self) -> Option<String> {
        self.clipboard_store.take()
    }

    /// Returns active DEC/xterm terminal mode flags.
    pub fn mode_flags(&self) -> TerminalModeFlags {
        convert_mode(*self.term.mode())
    }

    /// Monotonically increasing generation counter incremented on state changes.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn flush_events(&mut self) {
        let events = self.event_proxy.drain();
        if let Some(new_title) = events.pending_title
            && self.title != new_title
        {
            self.title = new_title;
            self.title_dirty = true;
        }
        if events.bell_count > 0 {
            self.bell_count = self.bell_count.saturating_add(events.bell_count);
            self.bell_pending = true;
        }
        if !events.pty_writes.is_empty() {
            self.pty_writes.extend(events.pty_writes);
        }
        if let Some(clip) = events.clipboard_store {
            self.clipboard_store = Some(clip);
        }
    }

    fn bump_generation(&mut self) {
        self.generation = self.generation.saturating_add(1);
    }

    fn selection_range(&self) -> Option<SelectionRange> {
        self.term
            .selection
            .as_ref()
            .and_then(|sel| sel.to_range(&self.term))
    }

    fn clamp_selection_point(&self, point: SelectionPoint) -> Point {
        let grid = self.term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let clamped_line = point.line.clamp(topmost, bottommost);
        let clamped_col = point.col.min(grid.columns().saturating_sub(1));
        Point::new(Line(clamped_line), Column(clamped_col))
    }
}

fn sanitize_size(size: TerminalSize) -> TerminalSize {
    TerminalSize {
        cols: size.cols.max(MIN_COLS),
        rows: size.rows.max(MIN_ROWS),
        cell_width_px: size.cell_width_px,
        cell_height_px: size.cell_height_px,
    }
}

fn push_search_char(
    out: &mut Vec<(char, usize, usize)>,
    ch: char,
    col_start: usize,
    col_end: usize,
    case_sensitive: bool,
) {
    if case_sensitive {
        out.push((ch, col_start, col_end));
    } else {
        for lower in ch.to_lowercase() {
            out.push((lower, col_start, col_end));
        }
    }
}

#[inline]
fn convert_color(color: AnsiColor) -> ColorSpec {
    match color {
        AnsiColor::Spec(rgb) => ColorSpec::Rgb(RgbColor::new(rgb.r, rgb.g, rgb.b)),
        AnsiColor::Indexed(idx) => ColorSpec::Indexed(idx),
        AnsiColor::Named(named) => match named {
            NamedColor::Black | NamedColor::DimBlack => ColorSpec::Indexed(0),
            NamedColor::Red | NamedColor::DimRed => ColorSpec::Indexed(1),
            NamedColor::Green | NamedColor::DimGreen => ColorSpec::Indexed(2),
            NamedColor::Yellow | NamedColor::DimYellow => ColorSpec::Indexed(3),
            NamedColor::Blue | NamedColor::DimBlue => ColorSpec::Indexed(4),
            NamedColor::Magenta | NamedColor::DimMagenta => ColorSpec::Indexed(5),
            NamedColor::Cyan | NamedColor::DimCyan => ColorSpec::Indexed(6),
            NamedColor::White | NamedColor::DimWhite => ColorSpec::Indexed(7),
            NamedColor::BrightBlack => ColorSpec::Indexed(8),
            NamedColor::BrightRed => ColorSpec::Indexed(9),
            NamedColor::BrightGreen => ColorSpec::Indexed(10),
            NamedColor::BrightYellow => ColorSpec::Indexed(11),
            NamedColor::BrightBlue => ColorSpec::Indexed(12),
            NamedColor::BrightMagenta => ColorSpec::Indexed(13),
            NamedColor::BrightCyan => ColorSpec::Indexed(14),
            NamedColor::BrightWhite => ColorSpec::Indexed(15),
            NamedColor::Foreground
            | NamedColor::BrightForeground
            | NamedColor::DimForeground
            | NamedColor::Cursor => ColorSpec::DefaultFg,
            NamedColor::Background => ColorSpec::DefaultBg,
        },
    }
}

#[inline]
fn convert_flags(flags: AlacFlags) -> CellFlags {
    let mut out = CellFlags::empty();
    if flags.contains(AlacFlags::BOLD) {
        out.insert(CellFlags::BOLD);
    }
    if flags.contains(AlacFlags::DIM) {
        out.insert(CellFlags::DIM);
    }
    if flags.contains(AlacFlags::ITALIC) {
        out.insert(CellFlags::ITALIC);
    }
    if flags.intersects(
        AlacFlags::UNDERLINE | AlacFlags::DOTTED_UNDERLINE | AlacFlags::DASHED_UNDERLINE,
    ) {
        out.insert(CellFlags::UNDERLINE);
    }
    if flags.contains(AlacFlags::DOUBLE_UNDERLINE) {
        out.insert(CellFlags::DOUBLE_UNDERLINE);
    }
    if flags.contains(AlacFlags::UNDERCURL) {
        out.insert(CellFlags::UNDERCURL);
    }
    if flags.contains(AlacFlags::STRIKEOUT) {
        out.insert(CellFlags::STRIKEOUT);
    }
    if flags.contains(AlacFlags::INVERSE) {
        out.insert(CellFlags::INVERSE);
    }
    if flags.contains(AlacFlags::HIDDEN) {
        out.insert(CellFlags::HIDDEN);
    }
    if flags.contains(AlacFlags::WIDE_CHAR) {
        out.insert(CellFlags::WIDE_CHAR);
    }
    if flags.contains(AlacFlags::WIDE_CHAR_SPACER) {
        out.insert(CellFlags::WIDE_CHAR_SPACER);
    }
    if flags.contains(AlacFlags::LEADING_WIDE_CHAR_SPACER) {
        out.insert(CellFlags::LEADING_WIDE_CHAR_SPACER);
    }
    out
}

#[inline]
fn convert_cell(cell: &Cell) -> TerminalCell {
    let zerowidth = cell.zerowidth().and_then(|zw| {
        if zw.is_empty() {
            None
        } else {
            let s: String = zw.iter().collect();
            Some(s.into_boxed_str())
        }
    });
    let underline_color = cell.underline_color().map(convert_color);

    TerminalCell {
        ch: cell.c,
        fg: convert_color(cell.fg),
        bg: convert_color(cell.bg),
        underline_color,
        flags: convert_flags(cell.flags),
        zerowidth,
    }
}

#[inline]
fn convert_cursor_shape(shape: AnsiCursorShape) -> CursorShape {
    match shape {
        AnsiCursorShape::Block => CursorShape::Block,
        AnsiCursorShape::Beam => CursorShape::Beam,
        AnsiCursorShape::Underline => CursorShape::Underline,
        AnsiCursorShape::HollowBlock => CursorShape::HollowBlock,
        AnsiCursorShape::Hidden => CursorShape::Hidden,
    }
}

#[inline]
fn convert_mode(mode: TermMode) -> TerminalModeFlags {
    let mut out = TerminalModeFlags::empty();
    if mode.contains(TermMode::SHOW_CURSOR) {
        out.insert(TerminalModeFlags::SHOW_CURSOR);
    }
    if mode.contains(TermMode::APP_CURSOR) {
        out.insert(TerminalModeFlags::APP_CURSOR);
    }
    if mode.contains(TermMode::APP_KEYPAD) {
        out.insert(TerminalModeFlags::APP_KEYPAD);
    }
    if mode.contains(TermMode::ALT_SCREEN) {
        out.insert(TerminalModeFlags::ALT_SCREEN);
    }
    if mode.contains(TermMode::BRACKETED_PASTE) {
        out.insert(TerminalModeFlags::BRACKETED_PASTE);
    }
    if mode.contains(TermMode::FOCUS_IN_OUT) {
        out.insert(TerminalModeFlags::FOCUS_IN_OUT);
    }
    if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
        out.insert(TerminalModeFlags::MOUSE_REPORT_CLICK);
    }
    if mode.contains(TermMode::MOUSE_DRAG) {
        out.insert(TerminalModeFlags::MOUSE_DRAG);
    }
    if mode.contains(TermMode::MOUSE_MOTION) {
        out.insert(TerminalModeFlags::MOUSE_MOTION);
    }
    if mode.contains(TermMode::SGR_MOUSE) {
        out.insert(TerminalModeFlags::SGR_MOUSE);
    }
    if mode.contains(TermMode::LINE_WRAP) {
        out.insert(TerminalModeFlags::LINE_WRAP);
    }
    if mode.contains(TermMode::ORIGIN) {
        out.insert(TerminalModeFlags::ORIGIN_MODE);
    }
    out
}

fn encode_paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        // Strip embedded paste-end escapes to guard against bracketed-paste injection.
        let safe = text.replace("\x1b[201~", "");
        let mut out = Vec::with_capacity(safe.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(safe.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        text.as_bytes().to_vec()
    }
}

fn xterm_modifier_param(modifiers: Modifiers) -> Option<u8> {
    let mut code = 1u8;
    if modifiers.contains(Modifiers::SHIFT) {
        code += 1;
    }
    if modifiers.contains(Modifiers::ALT) {
        code += 2;
    }
    if modifiers.contains(Modifiers::CTRL) {
        code += 4;
    }
    if modifiers.contains(Modifiers::SUPER) {
        code += 8;
    }
    (code > 1).then_some(code)
}

fn encode_cursor_or_ss3_key(letter: u8, modifiers: Modifiers, app_cursor: bool) -> Vec<u8> {
    if let Some(m) = xterm_modifier_param(modifiers) {
        format!("\x1b[1;{m}{}", letter as char).into_bytes()
    } else if app_cursor {
        vec![0x1b, b'O', letter]
    } else {
        vec![0x1b, b'[', letter]
    }
}

fn encode_tilde_key(num: u8, modifiers: Modifiers) -> Vec<u8> {
    if let Some(m) = xterm_modifier_param(modifiers) {
        format!("\x1b[{num};{m}~").into_bytes()
    } else {
        format!("\x1b[{num}~").into_bytes()
    }
}

fn encode_f1_to_f4(letter: u8, modifiers: Modifiers) -> Vec<u8> {
    if let Some(m) = xterm_modifier_param(modifiers) {
        format!("\x1b[1;{m}{}", letter as char).into_bytes()
    } else {
        vec![0x1b, b'O', letter]
    }
}

fn ctrl_char_byte(c: char) -> Option<u8> {
    match c {
        'a'..='z' => Some((c as u8 - b'a') + 1),
        'A'..='Z' => Some((c as u8 - b'A') + 1),
        '@' | ' ' | '2' => Some(0x00),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' | '~' => Some(0x1e),
        '_' | '/' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

fn encode_key(code: KeyCode, modifiers: Modifiers, mode: TermMode) -> Vec<u8> {
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let alt = modifiers.contains(Modifiers::ALT);
    let ctrl = modifiers.contains(Modifiers::CTRL);
    let shift = modifiers.contains(Modifiers::SHIFT);

    match code {
        KeyCode::Enter => {
            let mut out = Vec::with_capacity(3);
            if alt {
                out.push(0x1b);
            }
            if mode.contains(TermMode::LINE_FEED_NEW_LINE) {
                out.extend_from_slice(b"\r\n");
            } else {
                out.push(b'\r');
            }
            out
        }
        KeyCode::Backspace => {
            let byte = if ctrl { 0x08 } else { 0x7f };
            if alt {
                vec![0x1b, byte]
            } else {
                vec![byte]
            }
        }
        KeyCode::Tab => {
            if shift {
                b"\x1b[Z".to_vec()
            } else if alt {
                vec![0x1b, b'\t']
            } else {
                vec![b'\t']
            }
        }
        KeyCode::Escape => {
            if alt {
                vec![0x1b, 0x1b]
            } else {
                vec![0x1b]
            }
        }
        KeyCode::Up => encode_cursor_or_ss3_key(b'A', modifiers, app_cursor),
        KeyCode::Down => encode_cursor_or_ss3_key(b'B', modifiers, app_cursor),
        KeyCode::Right => encode_cursor_or_ss3_key(b'C', modifiers, app_cursor),
        KeyCode::Left => encode_cursor_or_ss3_key(b'D', modifiers, app_cursor),
        KeyCode::Home => encode_cursor_or_ss3_key(b'H', modifiers, app_cursor),
        KeyCode::End => encode_cursor_or_ss3_key(b'F', modifiers, app_cursor),
        KeyCode::Insert => encode_tilde_key(2, modifiers),
        KeyCode::Delete => encode_tilde_key(3, modifiers),
        KeyCode::PageUp => encode_tilde_key(5, modifiers),
        KeyCode::PageDown => encode_tilde_key(6, modifiers),
        KeyCode::F(n) => match n {
            1 => encode_f1_to_f4(b'P', modifiers),
            2 => encode_f1_to_f4(b'Q', modifiers),
            3 => encode_f1_to_f4(b'R', modifiers),
            4 => encode_f1_to_f4(b'S', modifiers),
            5 => encode_tilde_key(15, modifiers),
            6 => encode_tilde_key(17, modifiers),
            7 => encode_tilde_key(18, modifiers),
            8 => encode_tilde_key(19, modifiers),
            9 => encode_tilde_key(20, modifiers),
            10 => encode_tilde_key(21, modifiers),
            11 => encode_tilde_key(23, modifiers),
            12 => encode_tilde_key(24, modifiers),
            _ => Vec::new(),
        },
        KeyCode::Char(c) => {
            if ctrl
                && let Some(ctrl_byte) = ctrl_char_byte(c)
            {
                return if alt {
                    vec![0x1b, ctrl_byte]
                } else {
                    vec![ctrl_byte]
                };
            }

            let resolved = if shift && c.is_ascii_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c
            };
            let mut buf = [0u8; 4];
            let encoded = resolved.encode_utf8(&mut buf);
            if alt {
                let mut out = Vec::with_capacity(1 + encoded.len());
                out.push(0x1b);
                out.extend_from_slice(encoded.as_bytes());
                out
            } else {
                encoded.as_bytes().to_vec()
            }
        }
    }
}

fn encode_mouse(
    kind: MouseEventKind,
    button: Option<MouseButton>,
    col: u16,
    row: u16,
    modifiers: Modifiers,
    mode: TermMode,
) -> Vec<u8> {
    let report_click = mode.contains(TermMode::MOUSE_REPORT_CLICK);
    let report_drag = mode.contains(TermMode::MOUSE_DRAG);
    let report_motion = mode.contains(TermMode::MOUSE_MOTION);

    if !(report_click || report_drag || report_motion) {
        // Support DECSET 1007 alternate-scroll wheel translation in alt-screen programs (less, man).
        if mode.contains(TermMode::ALT_SCREEN)
            && mode.contains(TermMode::ALTERNATE_SCROLL)
            && kind == MouseEventKind::Press
        {
            let app_cursor = mode.contains(TermMode::APP_CURSOR);
            return match button {
                Some(MouseButton::WheelUp) => {
                    encode_cursor_or_ss3_key(b'A', Modifiers::empty(), app_cursor)
                }
                Some(MouseButton::WheelDown) => {
                    encode_cursor_or_ss3_key(b'B', Modifiers::empty(), app_cursor)
                }
                _ => Vec::new(),
            };
        }
        return Vec::new();
    }

    // Wheel events do not emit release packets.
    if kind == MouseEventKind::Release
        && matches!(
            button,
            Some(MouseButton::WheelUp | MouseButton::WheelDown)
        )
    {
        return Vec::new();
    }

    match kind {
        MouseEventKind::Press | MouseEventKind::Release => {}
        MouseEventKind::Drag => {
            if !(report_drag || report_motion) {
                return Vec::new();
            }
        }
        MouseEventKind::Move => {
            if !report_motion {
                return Vec::new();
            }
        }
    }

    let mut cb: u8 = match button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Middle) => 1,
        Some(MouseButton::Right) => 2,
        None => 3,
        Some(MouseButton::WheelUp) => 64,
        Some(MouseButton::WheelDown) => 65,
    };

    if modifiers.contains(Modifiers::SHIFT) {
        cb |= 4;
    }
    if modifiers.contains(Modifiers::ALT) {
        cb |= 8;
    }
    if modifiers.contains(Modifiers::CTRL) {
        cb |= 16;
    }
    if matches!(kind, MouseEventKind::Drag | MouseEventKind::Move) {
        cb |= 32;
    }

    let x = col.saturating_add(1);
    let y = row.saturating_add(1);

    if mode.contains(TermMode::SGR_MOUSE) {
        let suffix = if kind == MouseEventKind::Release {
            'm'
        } else {
            'M'
        };
        format!("\x1b[<{cb};{x};{y}{suffix}").into_bytes()
    } else {
        let x10_cb = if kind == MouseEventKind::Release {
            (cb & !0b11) | 3
        } else {
            cb
        };
        let cx = (x.min(223) as u8).saturating_add(32);
        let cy = (y.min(223) as u8).saturating_add(32);
        vec![0x1b, b'[', b'M', x10_cb.saturating_add(32), cx, cy]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row_text(snap: &TerminalSnapshot, row: usize) -> String {
        snap.row_slice(row)
            .iter()
            .filter(|c| !c.flags.contains(CellFlags::WIDE_CHAR_SPACER))
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn engine_resize_updates_snapshot_dimensions() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 10_000);
        assert_eq!(engine.snapshot().cells.len(), 80 * 24);
        engine.resize(TerminalSize::new(120, 40));
        let snap = engine.snapshot();
        assert_eq!(snap.size, TerminalSize::new(120, 40));
        assert_eq!(snap.cells.len(), 120 * 40);
        assert!(snap.generation > 0);
    }

    #[test]
    fn ansi_16_256_and_truecolor_rgb_parsing() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 100);
        // 16-color red fg (31) on bright blue bg (104), 256-color idx 196 fg on idx 236 bg,
        // 24-bit TrueColor RGB fg (12, 34, 56) & bg (200, 150, 100), plus underline color.
        engine.process_bytes(
            b"\x1b[31;104mA\x1b[38;5;196;48;5;236mB\x1b[38;2;12;34;56;48;2;200;150;100;58;2;255;0;128mC\x1b[0mD",
        );

        let snap = engine.snapshot();
        let a = snap.cell_at(0, 0).unwrap();
        assert_eq!(a.ch, 'A');
        assert_eq!(a.fg, ColorSpec::Indexed(1));
        assert_eq!(a.bg, ColorSpec::Indexed(12));

        let b = snap.cell_at(1, 0).unwrap();
        assert_eq!(b.ch, 'B');
        assert_eq!(b.fg, ColorSpec::Indexed(196));
        assert_eq!(b.bg, ColorSpec::Indexed(236));

        let c = snap.cell_at(2, 0).unwrap();
        assert_eq!(c.ch, 'C');
        assert_eq!(c.fg, ColorSpec::Rgb(RgbColor::new(12, 34, 56)));
        assert_eq!(c.bg, ColorSpec::Rgb(RgbColor::new(200, 150, 100)));
        assert_eq!(
            c.underline_color,
            Some(ColorSpec::Rgb(RgbColor::new(255, 0, 128)))
        );

        let d = snap.cell_at(3, 0).unwrap();
        assert_eq!(d.ch, 'D');
        assert_eq!(d.fg, ColorSpec::DefaultFg);
        assert_eq!(d.bg, ColorSpec::DefaultBg);
        assert_eq!(d.underline_color, None);
    }

    #[test]
    fn sgr_attribute_flags_parsing() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 5), 100);
        engine.process_bytes(
            b"\x1b[1;2;3;4;7;8;9mX\x1b[0m\x1b[4:2mY\x1b[4:3mZ\x1b[0mW",
        );
        let snap = engine.snapshot();

        let x = snap.cell_at(0, 0).unwrap();
        assert!(x.flags.contains(CellFlags::BOLD));
        assert!(x.flags.contains(CellFlags::DIM));
        assert!(x.flags.contains(CellFlags::ITALIC));
        assert!(x.flags.contains(CellFlags::UNDERLINE));
        assert!(x.flags.contains(CellFlags::INVERSE));
        assert!(x.flags.contains(CellFlags::HIDDEN));
        assert!(x.flags.contains(CellFlags::STRIKEOUT));

        let y = snap.cell_at(1, 0).unwrap();
        assert!(y.flags.contains(CellFlags::DOUBLE_UNDERLINE));

        let z = snap.cell_at(2, 0).unwrap();
        assert!(z.flags.contains(CellFlags::UNDERCURL));

        let w = snap.cell_at(3, 0).unwrap();
        assert!(w.flags.is_empty());
    }

    #[test]
    fn cursor_movement_visibility_and_shape() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 10), 100);
        // Move to row 3, col 5 (1-based) => (row=2, col=4) 0-based, write "Hi", change shape to beam
        engine.process_bytes(b"\x1b[3;5HHi\x1b[6 q");
        let snap = engine.snapshot();
        assert_eq!(snap.cell_at(4, 2).unwrap().ch, 'H');
        assert_eq!(snap.cell_at(5, 2).unwrap().ch, 'i');
        assert_eq!(snap.cursor.col, 6);
        assert_eq!(snap.cursor.row, 2);
        assert!(snap.cursor.visible);
        assert_eq!(snap.cursor.shape, CursorShape::Beam);

        // Hide cursor (?25l)
        engine.process_bytes(b"\x1b[?25l");
        let snap2 = engine.snapshot();
        assert!(!snap2.cursor.visible);
        assert!(!snap2.mode.contains(TerminalModeFlags::SHOW_CURSOR));

        // Show cursor (?25h) and set underline shape
        engine.process_bytes(b"\x1b[?25h\x1b[4 q");
        let snap3 = engine.snapshot();
        assert!(snap3.cursor.visible);
        assert_eq!(snap3.cursor.shape, CursorShape::Underline);
    }

    #[test]
    fn alternate_screen_preserves_primary_buffer() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 5), 100);
        engine.process_bytes(b"Primary content");
        assert!(!engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));

        // Enter alt screen (?1049h) and home cursor (\x1b[H)
        engine.process_bytes(b"\x1b[?1049h\x1b[HAlt screen view");
        let alt_snap = engine.snapshot();
        assert!(alt_snap.mode.contains(TerminalModeFlags::ALT_SCREEN));
        assert_eq!(row_text(&alt_snap, 0), "Alt screen view");

        // Exit alt screen (?1049l) restores primary buffer and primary cursor
        engine.process_bytes(b"\x1b[?1049l");
        let prim_snap = engine.snapshot();
        assert!(!prim_snap.mode.contains(TerminalModeFlags::ALT_SCREEN));
        assert_eq!(row_text(&prim_snap, 0), "Primary content");
        assert_eq!(prim_snap.cursor.col, 15);
        assert_eq!(prim_snap.cursor.row, 0);
    }

    #[test]
    fn osc_title_and_bel_detection() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
        assert_eq!(engine.title(), None);
        assert!(!engine.take_bell());

        // OSC 0 terminated by BEL (note: BEL terminates OSC, does not ring terminal bell)
        engine.process_bytes(b"\x1b]0;pawsh - zsh\x07");
        assert_eq!(engine.title(), Some("pawsh - zsh"));
        assert_eq!(engine.snapshot().title.as_deref(), Some("pawsh - zsh"));
        assert_eq!(
            engine.take_title_change(),
            Some(Some("pawsh - zsh".to_string()))
        );
        assert_eq!(engine.take_title_change(), None);

        // OSC 2 terminated by ST (\x1b\\) + standalone BEL
        engine.process_bytes(b"\x1b]2;prod-server\x1b\\\x07");
        assert_eq!(engine.title(), Some("prod-server"));
        assert_eq!(engine.bell_count(), 1);
        assert!(engine.take_bell());
        assert!(!engine.take_bell());
    }

    #[test]
    fn wide_cjk_emoji_and_combining_characters() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 5), 100);
        // CJK wide chars + combining accent e\u{0301} + emoji
        engine.process_bytes("你好e\u{0301}🚀!".as_bytes());
        let snap = engine.snapshot();

        let c0 = snap.cell_at(0, 0).unwrap();
        let c1 = snap.cell_at(1, 0).unwrap();
        assert_eq!(c0.ch, '你');
        assert!(c0.flags.contains(CellFlags::WIDE_CHAR));
        assert!(c1.flags.contains(CellFlags::WIDE_CHAR_SPACER));

        let c2 = snap.cell_at(2, 0).unwrap();
        let c3 = snap.cell_at(3, 0).unwrap();
        assert_eq!(c2.ch, '好');
        assert!(c2.flags.contains(CellFlags::WIDE_CHAR));
        assert!(c3.flags.contains(CellFlags::WIDE_CHAR_SPACER));

        let c4 = snap.cell_at(4, 0).unwrap();
        assert_eq!(c4.ch, 'e');
        assert_eq!(c4.zerowidth.as_deref(), Some("\u{0301}"));

        let c5 = snap.cell_at(5, 0).unwrap();
        assert_eq!(c5.ch, '🚀');
        assert!(c5.flags.contains(CellFlags::WIDE_CHAR));
        assert!(snap.cell_at(6, 0).unwrap().flags.contains(CellFlags::WIDE_CHAR_SPACER));
        assert_eq!(snap.cell_at(7, 0).unwrap().ch, '!');
    }

    #[test]
    fn scrollback_navigation_search_and_clear() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 100);
        for i in 1..=10 {
            let line = format!("Line {i:02}\r\n");
            engine.process_bytes(line.as_bytes());
        }

        assert!(engine.history_len() >= 6);
        assert_eq!(engine.display_offset(), 0);
        let bottom_snap = engine.snapshot();
        assert_eq!(row_text(&bottom_snap, 0), "Line 08");
        assert_eq!(row_text(&bottom_snap, 2), "Line 10");

        // Scroll up 5 lines into history
        engine.scroll_lines(5);
        assert_eq!(engine.display_offset(), 5);
        let scrolled_snap = engine.snapshot();
        assert_eq!(scrolled_snap.display_offset, 5);
        assert_eq!(row_text(&scrolled_snap, 0), "Line 03");
        // Live cursor fell below the viewport while scrolled back
        assert!(!scrolled_snap.cursor.visible);

        // Search finds Line 02 in negative scrollback coordinates and Line 09 in live viewport
        let matches = engine.search_text("line 02");
        assert_eq!(matches.len(), 1);
        assert!(matches[0].0 < 0);
        assert_eq!((matches[0].1, matches[0].2), (0, 7));

        let all_line_matches = engine.search_text("Line ");
        assert_eq!(all_line_matches.len(), 10);

        // Scroll back to bottom
        engine.scroll_to_bottom();
        assert_eq!(engine.display_offset(), 0);
        assert!(engine.snapshot().cursor.visible);

        // Clear scrollback history
        engine.clear_scrollback();
        assert_eq!(engine.history_len(), 0);
        assert_eq!(engine.display_offset(), 0);
    }

    #[test]
    fn text_selection_simple_reverse_word_line_and_block() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 5), 100);
        engine.process_bytes(b"Hello pawsh_terminal world\r\nSecond line here");

        // Forward simple selection on row 0 ("Hello")
        engine.start_selection_at(0, 0);
        engine.update_selection_at(4, 0);
        assert_eq!(engine.selected_text().as_deref(), Some("Hello"));
        assert!(engine.is_viewport_cell_selected(0, 0));
        assert!(engine.is_viewport_cell_selected(4, 0));
        assert!(!engine.is_viewport_cell_selected(5, 0));
        assert!(engine.snapshot().selection.is_some());

        // Reverse drag selection (right to left)
        engine.start_selection_at(4, 0);
        engine.update_selection_at(0, 0);
        assert_eq!(engine.selected_text().as_deref(), Some("Hello"));

        // Semantic word selection
        engine.select_word(8, 0);
        assert_eq!(engine.selected_text().as_deref(), Some("pawsh_terminal"));

        // Full line selection
        engine.select_line(1);
        assert_eq!(
            engine.selected_text().as_deref(),
            Some("Second line here\n")
        );

        // Block (rectangular) selection across two rows
        engine.start_block_selection_at(0, 0);
        engine.update_selection_at(5, 1);
        assert_eq!(engine.selected_text().as_deref(), Some("Hello\nSecond"));

        // Clear selection
        engine.clear_selection();
        assert_eq!(engine.selected_text(), None);
        assert!(engine.snapshot().selection.is_none());
    }

    #[test]
    fn input_encoding_keys_decckm_paste_and_sgr_mouse() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);

        // Ctrl+C -> 0x03, Ctrl+A -> 0x01, Alt+f -> \x1bf
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Char('c'),
                modifiers: Modifiers::CTRL,
            }),
            vec![0x03]
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Char('a'),
                modifiers: Modifiers::CTRL,
            }),
            vec![0x01]
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Char('f'),
                modifiers: Modifiers::ALT,
            }),
            b"\x1bf".to_vec()
        );

        // Enter, Backspace, Ctrl+Backspace, Tab, BackTab, F1, F5, Delete
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Enter,
                modifiers: Modifiers::empty(),
            }),
            b"\r".to_vec()
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Backspace,
                modifiers: Modifiers::empty(),
            }),
            vec![0x7f]
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Backspace,
                modifiers: Modifiers::CTRL,
            }),
            vec![0x08]
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Tab,
                modifiers: Modifiers::SHIFT,
            }),
            b"\x1b[Z".to_vec()
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::F(1),
                modifiers: Modifiers::empty(),
            }),
            b"\x1bOP".to_vec()
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::F(5),
                modifiers: Modifiers::CTRL,
            }),
            b"\x1b[15;5~".to_vec()
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Delete,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[3~".to_vec()
        );

        // Normal cursor mode arrows vs DECCKM Application Cursor Mode
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Up,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[A".to_vec()
        );
        engine.process_bytes(b"\x1b[?1h");
        assert!(engine.mode_flags().contains(TerminalModeFlags::APP_CURSOR));
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Up,
                modifiers: Modifiers::empty(),
            }),
            b"\x1bOA".to_vec()
        );
        // Modified arrows always use CSI 1;<mod><dir> even in DECCKM
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Right,
                modifiers: Modifiers::CTRL,
            }),
            b"\x1b[1;5C".to_vec()
        );

        // Unbracketed vs bracketed paste (?2004h)
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Paste("hello".to_string())),
            b"hello".to_vec()
        );
        engine.process_bytes(b"\x1b[?2004h");
        assert!(engine.mode_flags().contains(TerminalModeFlags::BRACKETED_PASTE));
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Paste("hello\nworld".to_string())),
            b"\x1b[200~hello\nworld\x1b[201~".to_vec()
        );

        // SGR mouse reporting (?1000h + ?1006h)
        assert!(
            engine
                .encode_input(&TerminalInputEvent::Mouse {
                    kind: MouseEventKind::Press,
                    button: Some(MouseButton::Left),
                    col: 4,
                    row: 9,
                    modifiers: Modifiers::empty(),
                })
                .is_empty()
        );
        engine.process_bytes(b"\x1b[?1000h\x1b[?1006h");
        assert!(engine.mode_flags().contains(TerminalModeFlags::SGR_MOUSE));
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(MouseButton::Left),
                col: 4,
                row: 9,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[<0;5;10M".to_vec()
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Mouse {
                kind: MouseEventKind::Release,
                button: Some(MouseButton::Left),
                col: 4,
                row: 9,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[<0;5;10m".to_vec()
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(MouseButton::WheelUp),
                col: 2,
                row: 3,
                modifiers: Modifiers::CTRL,
            }),
            b"\x1b[<80;3;4M".to_vec()
        );

        // Focus reporting (?1004h)
        engine.process_bytes(b"\x1b[?1004h");
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::FocusChanged(true)),
            b"\x1b[I".to_vec()
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::FocusChanged(false)),
            b"\x1b[O".to_vec()
        );
    }

    #[test]
    fn dsr_device_status_report_queues_pty_write() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
        engine.process_bytes(b"\x1b[4;7H\x1b[6n");
        let writes = engine.take_pty_writes();
        assert_eq!(writes, vec![b"\x1b[4;7R".to_vec()]);
        assert!(engine.take_pty_writes().is_empty());
    }

    #[test]
    fn selection_while_scrolled_back_and_wide_char_search() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 3), 50);
        engine.process_bytes("你好世界\r\nalpha\r\nbeta\r\ngamma\r\ndelta\r\n".as_bytes());

        // Wide char search spans 2 columns per CJK glyph ("你好" -> cols 0..4)
        let cjk_matches = engine.search_text("你好");
        assert_eq!(cjk_matches.len(), 1);
        assert_eq!((cjk_matches[0].1, cjk_matches[0].2), (0, 4));
        assert!(cjk_matches[0].0 < 0);

        // Scroll to top of history so "你好世界" is visible at viewport row 0
        engine.scroll_to_top();
        assert!(engine.display_offset() > 0);
        let top_snap = engine.snapshot();
        assert_eq!(row_text(&top_snap, 0), "你好世界");

        // Select first two wide chars ("你好") via viewport coordinates while scrolled back
        engine.start_selection_at(0, 0);
        engine.update_selection_at(3, 0);
        assert_eq!(engine.selected_text().as_deref(), Some("你好"));
        assert!(engine.is_viewport_cell_selected(0, 0));
        assert!(engine.is_viewport_cell_selected(3, 0));
        assert!(!engine.is_viewport_cell_selected(4, 0));
    }

    #[test]
    fn scrollback_capacity_sanitization_and_resize_bounds() {
        // Default scrollback is 10,000 lines; zero/tiny sizes clamp safely without panicking
        let mut engine = TerminalEngine::with_default_scrollback(TerminalSize::new(0, 0));
        assert_eq!(engine.scrollback_capacity(), DEFAULT_SCROLLBACK_LINES);
        assert_eq!(engine.size().cols, MIN_COLS);
        assert_eq!(engine.size().rows, MIN_ROWS);

        engine.resize(TerminalSize::new(20, 3));
        engine.set_scrollback_capacity(5);
        for i in 0..20 {
            engine.process_bytes(format!("row-{i:02}\r\n").as_bytes());
        }
        assert_eq!(engine.history_len(), 5);

        engine.set_scrollback_capacity(2);
        assert_eq!(engine.history_len(), 2);
    }

    #[test]
    fn input_encoding_all_function_keys_editing_keys_and_x10_mouse() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);

        // F1..F12 unmodified
        let expected_fn: [(u8, &[u8]); 12] = [
            (1, b"\x1bOP"),
            (2, b"\x1bOQ"),
            (3, b"\x1bOR"),
            (4, b"\x1bOS"),
            (5, b"\x1b[15~"),
            (6, b"\x1b[17~"),
            (7, b"\x1b[18~"),
            (8, b"\x1b[19~"),
            (9, b"\x1b[20~"),
            (10, b"\x1b[21~"),
            (11, b"\x1b[23~"),
            (12, b"\x1b[24~"),
        ];
        for (n, expected) in expected_fn {
            assert_eq!(
                engine.encode_input(&TerminalInputEvent::Key {
                    code: KeyCode::F(n),
                    modifiers: Modifiers::empty(),
                }),
                expected
            );
        }

        // Home, End, Insert, PageUp, PageDown
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Home,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[H"
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::End,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[F"
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::Insert,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[2~"
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::PageUp,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[5~"
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::PageDown,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[6~"
        );

        // Bracketed paste strips embedded end-of-paste escape
        engine.process_bytes(b"\x1b[?2004h");
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Paste("a\x1b[201~b".to_string())),
            b"\x1b[200~ab\x1b[201~"
        );

        // Alternate scroll in alt-screen without explicit mouse mode translates wheel to arrows
        engine.process_bytes(b"\x1b[?1049h");
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(MouseButton::WheelUp),
                col: 0,
                row: 0,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[A"
        );
        engine.process_bytes(b"\x1b[?1049l");

        // Legacy X10 mouse (?1000h without ?1006h)
        engine.process_bytes(b"\x1b[?1000h");
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(MouseButton::Left),
                col: 0,
                row: 0,
                modifiers: Modifiers::empty(),
            }),
            vec![0x1b, b'[', b'M', 32, 33, 33]
        );
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Mouse {
                kind: MouseEventKind::Release,
                button: Some(MouseButton::Left),
                col: 0,
                row: 0,
                modifiers: Modifiers::empty(),
            }),
            vec![0x1b, b'[', b'M', 35, 33, 33]
        );
    }

    #[test]
    fn scrollback_150_lines_incremental_scroll_exact_contents_and_cursor_hidden() {
        let rows = 10;
        let mut engine = TerminalEngine::new(TerminalSize::new(40, rows as u16), 1_000);
        // Write 150 numbered lines (each terminated with \r\n except last so cursor sits on row 9)
        for i in 1..=150 {
            if i < 150 {
                engine.process_bytes(format!("Line {i:03}\r\n").as_bytes());
            } else {
                engine.process_bytes(format!("Line {i:03}").as_bytes());
            }
        }

        // Total lines = 150, screen rows = 10 => history_len = 140
        assert_eq!(engine.history_len(), 140);
        assert_eq!(engine.display_offset(), 0);

        // Live bottom snapshot: rows 0..10 contain Line 141..=150, cursor visible on row 9
        let live_snap = engine.snapshot();
        assert_eq!(live_snap.display_offset, 0);
        assert_eq!(live_snap.history_size, 140);
        assert_eq!(row_text(&live_snap, 0), "Line 141");
        assert_eq!(row_text(&live_snap, 9), "Line 150");
        assert!(live_snap.cursor.visible);
        assert_eq!(live_snap.cursor.row, 9);

        // Scrolling down at live bottom is a clean no-op (including extreme i32::MIN)
        engine.scroll_lines(-5);
        engine.scroll_lines(i32::MIN);
        assert_eq!(engine.display_offset(), 0);

        // Incremental scroll up into mid-history (offset = 1, then +9 => 10, then +60 => 70)
        engine.scroll_lines(1);
        let snap1 = engine.snapshot();
        assert_eq!(snap1.display_offset, 1);
        assert_eq!(row_text(&snap1, 0), "Line 140");
        assert_eq!(row_text(&snap1, 9), "Line 149");
        assert!(!snap1.cursor.visible);

        engine.scroll_lines(9);
        let snap10 = engine.snapshot();
        assert_eq!(snap10.display_offset, 10);
        assert_eq!(row_text(&snap10, 0), "Line 131");
        assert_eq!(row_text(&snap10, 9), "Line 140");
        assert!(!snap10.cursor.visible);

        engine.scroll_lines(60);
        let mid_snap = engine.snapshot();
        assert_eq!(mid_snap.display_offset, 70);
        assert_eq!(row_text(&mid_snap, 0), "Line 071");
        assert_eq!(row_text(&mid_snap, 9), "Line 080");
        assert!(!mid_snap.cursor.visible);

        // Scroll to max history (offset = 140) and verify over-scroll clamps safely (even i32::MAX)
        engine.scroll_lines(i32::MAX);
        assert_eq!(engine.display_offset(), 140);
        let top_snap = engine.snapshot();
        assert_eq!(top_snap.display_offset, 140);
        assert_eq!(row_text(&top_snap, 0), "Line 001");
        assert_eq!(row_text(&top_snap, 9), "Line 010");
        assert!(!top_snap.cursor.visible);

        // Incremental scroll down toward live bottom
        engine.scroll_lines(-40);
        assert_eq!(engine.display_offset(), 100);
        let down_snap = engine.snapshot();
        assert_eq!(row_text(&down_snap, 0), "Line 041");
        assert_eq!(row_text(&down_snap, 9), "Line 050");
        assert!(!down_snap.cursor.visible);

        // Return to live bottom
        engine.scroll_to_bottom();
        let bottom_again = engine.snapshot();
        assert_eq!(bottom_again.display_offset, 0);
        assert_eq!(row_text(&bottom_again, 0), "Line 141");
        assert_eq!(row_text(&bottom_again, 9), "Line 150");
        assert!(bottom_again.cursor.visible);

        // Subtle case: CSI 2J + CSI H moves cursor to row 0 while scrollback history still exists.
        // Scrolling up by 2 keeps raw cursor inside [0..rows), yet cursor MUST stay hidden!
        engine.process_bytes(b"\x1b[2J\x1b[HPrompt>");
        assert!(engine.history_len() > 0);
        assert_eq!(engine.snapshot().cursor.row, 0);
        assert!(engine.snapshot().cursor.visible);

        engine.scroll_lines(2);
        let post_clear_scrolled = engine.snapshot();
        assert_eq!(post_clear_scrolled.display_offset, 2);
        assert!(
            !post_clear_scrolled.cursor.visible,
            "cursor must remain hidden whenever display_offset > 0"
        );
    }

    #[test]
    fn mouse_wheel_never_emits_bytes_on_primary_screen_when_mouse_tracking_off() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 500);
        engine.process_bytes(b"normal shell output\r\n");

        // Primary screen with default modes (ALTERNATE_SCROLL is set by default, mouse tracking off)
        assert!(!engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));
        assert!(
            !engine.mode_flags().intersects(
                TerminalModeFlags::MOUSE_REPORT_CLICK
                    | TerminalModeFlags::MOUSE_DRAG
                    | TerminalModeFlags::MOUSE_MOTION
            )
        );

        for button in [MouseButton::WheelUp, MouseButton::WheelDown] {
            for kind in [MouseEventKind::Press, MouseEventKind::Release] {
                for mods in [
                    Modifiers::empty(),
                    Modifiers::SHIFT,
                    Modifiers::CTRL,
                    Modifiers::ALT,
                ] {
                    let encoded = engine.encode_input(&TerminalInputEvent::Mouse {
                        kind,
                        button: Some(button),
                        col: 10,
                        row: 5,
                        modifiers: mods,
                    });
                    assert!(
                        encoded.is_empty(),
                        "primary screen wheel ({button:?}, {kind:?}, {mods:?}) must not emit bytes, got {encoded:?}"
                    );
                }
            }
        }

        // Entering alt screen allows alternate scroll; disabling ?1007l stops it; leaving alt screen stops it.
        engine.process_bytes(b"\x1b[?1049h");
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(MouseButton::WheelDown),
                col: 0,
                row: 0,
                modifiers: Modifiers::empty(),
            }),
            b"\x1b[B"
        );
        engine.process_bytes(b"\x1b[?1007l");
        assert!(
            engine
                .encode_input(&TerminalInputEvent::Mouse {
                    kind: MouseEventKind::Press,
                    button: Some(MouseButton::WheelDown),
                    col: 0,
                    row: 0,
                    modifiers: Modifiers::empty(),
                })
                .is_empty()
        );
        engine.process_bytes(b"\x1b[?1007h\x1b[?1049l");
        assert!(
            engine
                .encode_input(&TerminalInputEvent::Mouse {
                    kind: MouseEventKind::Press,
                    button: Some(MouseButton::WheelUp),
                    col: 0,
                    row: 0,
                    modifiers: Modifiers::empty(),
                })
                .is_empty()
        );
    }

    #[test]
    fn repeated_shrink_and_grow_resize_preserves_snapshot_invariants() {
        let mut engine = TerminalEngine::new(TerminalSize::new(120, 30), 2_000);
        for i in 0..80 {
            let line = format!(
                "row-{i:03} alpha beta gamma delta epsilon 你好世界 [marker-{i:03}]\r\n"
            );
            engine.process_bytes(line.as_bytes());
        }

        // Scroll partway into history before shrinking and growing repeatedly
        engine.scroll_lines(15);
        assert_eq!(engine.display_offset(), 15);

        let sequence = [
            (100, 30),
            (80, 24),
            (40, 12),
            (20, 8),
            (60, 16),
            (110, 28),
            (150, 40),
            (75, 20),
            (120, 30),
        ];

        for (cols, rows) in sequence {
            let target = TerminalSize::with_cell_px(cols, rows, 8, 18);
            engine.resize(target);
            let snap = engine.snapshot();

            assert_eq!(snap.size, target);
            assert_eq!(snap.cells.len(), cols as usize * rows as usize);
            assert!(snap.display_offset <= snap.history_size);
            assert!(snap.cursor.col < cols as usize);
            assert!(snap.cursor.row < rows as usize);
            if snap.display_offset > 0 {
                assert!(!snap.cursor.visible);
            }
            for r in 0..rows as usize {
                assert_eq!(snap.row_slice(r).len(), cols as usize);
            }
        }

        // Scroll back to bottom and confirm live content remains intact and searchable
        engine.scroll_to_bottom();
        let final_snap = engine.snapshot();
        assert_eq!(final_snap.display_offset, 0);
        assert!(final_snap.cursor.visible);
        assert!(!engine.search_text("marker-079").is_empty());
        assert!(!engine.search_text("你好世界").is_empty());
    }
}
