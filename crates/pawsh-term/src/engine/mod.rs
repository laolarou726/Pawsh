//! High-performance VT/ANSI terminal emulation engine wrapping `alacritty_terminal::Term`
//! and `vte::ansi::Processor`, decomposed into focused submodules:
//! - [`convert`]: single-pass 16B `CompactCell` + `RowFlags` + streaming `FxHash64` conversion
//! - [`snapshot`]: `Term::damage()` incremental `Arc<TerminalRow>` snapshot synchronization
//! - [`input`]: VT/xterm key, paste, mouse, and focus wire encoding
//! - [`selection`]: viewport/scrollback character, word, line, and block selection
//! - [`search`]: SIMD `memchr::memmem` ASCII fast-path + exact Unicode/wide-char scrollback search

mod convert;
mod input;
mod search;
mod selection;
mod snapshot;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::term::{Config as TermConfig, TermMode};
use alacritty_terminal::vte::ansi::{ClearMode, Handler, Processor};
use parking_lot::Mutex;
use pawsh_core::{
    TerminalInputEvent, TerminalModeFlags, TerminalRow, TerminalSize, TerminalSnapshot,
};

pub(crate) use input::encode_input_for_term_mode;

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

/// Match-before-lock event listener for `alacritty_terminal::Term`.
///
/// Ignored high-frequency events (`Wakeup`, `MouseCursorDirty`, `CursorBlinkingChange`, etc.)
/// perform **zero** atomic or mutex operations, and `drain()` skips locking completely
/// whenever no handled event arrived since the previous flush.
#[derive(Clone, Default)]
pub(crate) struct EngineEventProxy {
    has_events: Arc<AtomicBool>,
    buffer: Arc<Mutex<EngineEventBuffer>>,
}

impl EngineEventProxy {
    #[inline]
    fn drain(&self) -> Option<EngineEventBuffer> {
        if !self.has_events.swap(false, Ordering::AcqRel) {
            return None;
        }
        let mut guard = self.buffer.lock();
        Some(std::mem::take(&mut *guard))
    }
}

impl EventListener for EngineEventProxy {
    #[inline]
    fn send_event(&self, event: TermEvent) {
        match event {
            TermEvent::Title(title) => {
                self.buffer.lock().pending_title = Some(Some(title));
                self.has_events.store(true, Ordering::Release);
            }
            TermEvent::ResetTitle => {
                self.buffer.lock().pending_title = Some(None);
                self.has_events.store(true, Ordering::Release);
            }
            TermEvent::Bell => {
                let mut guard = self.buffer.lock();
                guard.bell_count = guard.bell_count.saturating_add(1);
                self.has_events.store(true, Ordering::Release);
            }
            TermEvent::PtyWrite(text) => {
                self.buffer.lock().pty_writes.push(text.into_bytes());
                self.has_events.store(true, Ordering::Release);
            }
            TermEvent::ClipboardStore(_, text) => {
                self.buffer.lock().clipboard_store = Some(text);
                self.has_events.store(true, Ordering::Release);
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
/// and `vte::ansi::Processor`, with damage-tracked copy-on-write row snapshots.
pub struct TerminalEngine {
    pub(crate) size: TerminalSize,
    scrollback_lines: usize,
    pub(crate) term: Term<EngineEventProxy>,
    parser: Processor,
    event_proxy: EngineEventProxy,
    pub(crate) title: Option<Arc<str>>,
    title_dirty: bool,
    bell_pending: bool,
    bell_count: u64,
    pty_writes: Vec<Vec<u8>>,
    clipboard_store: Option<String>,
    pub(crate) generation: u64,

    // Incremental snapshot row cache state
    pub(crate) cached_rows: Vec<Arc<TerminalRow>>,
    pub(crate) last_display_offset: usize,
    pub(crate) last_history_size: usize,
    pub(crate) last_dims: (usize, usize),
    pub(crate) last_snapshot: Option<Arc<TerminalSnapshot>>,
    pub(crate) force_full_damage: bool,
    pub(crate) grid_mutated_since_snapshot: bool,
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
            cached_rows: Vec::with_capacity(dims.rows),
            last_display_offset: 0,
            last_history_size: 0,
            last_dims: (0, 0),
            last_snapshot: None,
            force_full_damage: true,
            grid_mutated_since_snapshot: true,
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
        self.grid_mutated_since_snapshot = true;
        self.bump_generation();
    }

    /// Resizes the terminal grid and reflows/adjusts visible content.
    pub fn resize(&mut self, size: TerminalSize) {
        let sanitized = sanitize_size(size);
        let dims_changed = sanitized.cols != self.size.cols || sanitized.rows != self.size.rows;
        let px_changed = sanitized.cell_width_px != self.size.cell_width_px
            || sanitized.cell_height_px != self.size.cell_height_px;
        self.size = sanitized;
        if dims_changed {
            let dims = TermDimensions::from_terminal_size(sanitized);
            self.term.resize(dims);
            self.flush_events();
            self.force_full_damage = true;
            self.grid_mutated_since_snapshot = true;
            self.bump_generation();
        } else if px_changed {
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
        self.force_full_damage = true;
        self.grid_mutated_since_snapshot = true;
        self.bump_generation();
    }

    /// Resets the terminal emulator state (equivalent to RIS).
    pub fn reset(&mut self) {
        self.term.reset_state();
        self.title = None;
        self.title_dirty = false;
        self.flush_events();
        self.force_full_damage = true;
        self.grid_mutated_since_snapshot = true;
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
            self.force_full_damage = true;
            self.grid_mutated_since_snapshot = true;
            self.bump_generation();
        }
    }

    /// Encodes a structured [`TerminalInputEvent`] into VT/xterm wire bytes for the active modes.
    pub fn encode_input(&self, event: &TerminalInputEvent) -> Vec<u8> {
        encode_input_for_term_mode(event, *self.term.mode())
    }

    /// Returns the active window/tab title set via OSC 0/2, if any.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Returns `Some(new_title)` if the OSC title changed since the last call.
    pub fn take_title_change(&mut self) -> Option<Option<String>> {
        if self.title_dirty {
            self.title_dirty = false;
            Some(self.title.as_deref().map(ToOwned::to_owned))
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
        convert::convert_mode(*self.term.mode())
    }

    /// Returns raw `alacritty_terminal::term::TermMode` bits for lock-free atomic mirroring.
    #[inline]
    pub(crate) fn raw_term_mode_bits(&self) -> u32 {
        self.term.mode().bits()
    }

    /// Reconstructs raw `TermMode` from mirrored atomic bits.
    #[inline]
    pub(crate) fn term_mode_from_bits(bits: u32) -> TermMode {
        TermMode::from_bits_truncate(bits)
    }

    /// Monotonically increasing generation counter incremented on state changes.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    #[inline]
    fn flush_events(&mut self) {
        let Some(events) = self.event_proxy.drain() else {
            return;
        };
        if let Some(new_title) = events.pending_title {
            let new_arc: Option<Arc<str>> = new_title.map(Arc::from);
            if self.title != new_arc {
                self.title = new_arc;
                self.title_dirty = true;
            }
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

    #[inline]
    pub(crate) fn bump_generation(&mut self) {
        self.generation = self.generation.saturating_add(1);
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

#[cfg(test)]
mod tests;
