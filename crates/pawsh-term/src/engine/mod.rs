//! High-performance VT/ANSI terminal emulation engine wrapping `alacritty_terminal::Term`
//! and `vte::ansi::Processor`, decomposed into focused submodules:
//! - [`convert`]: single-pass 16B `CompactCell` + `RowFlags` + streaming `FxHash64` conversion
//! - [`snapshot`]: `Term::damage()` incremental `Arc<TerminalRow>` snapshot synchronization
//! - [`input`]: VT/xterm key, paste, mouse, and focus wire encoding
//! - [`selection`]: viewport/scrollback character, word, line, and block selection
//! - [`search`]: SIMD `memchr::memmem`/`aho_corasick`/`regex` chunked scrollback search
//! - [`minimap`]: strided `O(max_buckets <= 512)` scrollback minimap sampler
//! - [`osc133`]: zero-alloc streaming OSC 133/7 scanner, exact `TermProxy` scroll tracker, and command blocks

mod convert;
mod input;
mod minimap;
mod osc133;
mod search;
mod selection;
mod snapshot;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Column;
use alacritty_terminal::term::cell::Flags as AlacFlags;
use alacritty_terminal::term::{Config as TermConfig, TermMode};
use alacritty_terminal::vte::ansi::{ClearMode, Handler, Processor};
use parking_lot::Mutex;
use pawsh_core::{
    CommandBlock, CommandBlockId, CommandBlockState, MinimapSnapshot, Osc133Marker,
    TerminalInputEvent, TerminalModeFlags, TerminalRow, TerminalSize, TerminalSnapshot,
};

pub(crate) use input::encode_input_for_term_mode;
pub use minimap::MAX_MINIMAP_BUCKETS;
pub use osc133::MAX_COMMAND_BLOCKS;
pub use search::{
    EXTRACT_SLICE_ROWS, MAX_SEARCH_MATCHES, SEARCH_PAGE_LINES, SearchIndex, TextPage,
    nearest_match_index,
};

/// Default scrollback history capacity (10,000 lines).
pub const DEFAULT_SCROLLBACK_LINES: usize = 10_000;

/// Immutable snapshot of the active interactive shell prompt input and optional prompt-derived
/// CWD hint, published lock-freely via `ArcSwap` for zero-blocking IntelliSense reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptSnapshot {
    pub input: Arc<str>,
    pub cwd_hint: Option<Arc<str>>,
}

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
    #[allow(clippy::option_option)] // Tri-state: no change / cleared title / new title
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
    /// Monotonically bumped on reflow/reset/clear-scrollback/capacity changes to invalidate
    /// cached historical search pages cleanly without affecting normal output bursts.
    pub(crate) layout_epoch: u64,
    /// Lazily populated minimap cache keyed by `(generation, max_buckets)` — `None` unless queried.
    pub(crate) cached_minimap: Option<(u64, usize, Arc<MinimapSnapshot>)>,

    // OSC 133 semantic command block + OSC 7 CWD tracking
    osc_scanner: osc133::OscScanner,
    pub(crate) abs_tracker: osc133::AbsLineTracker,
    pub(crate) blocks: osc133::CommandBlockTracker,

    // Incremental snapshot row cache state
    pub(crate) cached_rows: Vec<Arc<TerminalRow>>,
    pub(crate) last_display_offset: usize,
    pub(crate) last_history_size: usize,
    pub(crate) last_dims: (usize, usize),
    pub(crate) last_snapshot: Option<Arc<TerminalSnapshot>>,
    pub(crate) force_full_damage: bool,
    pub(crate) grid_mutated_since_snapshot: bool,
    pub(crate) last_was_collapsed: bool,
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
            layout_epoch: 0,
            cached_minimap: None,
            osc_scanner: osc133::OscScanner::new(),
            abs_tracker: osc133::AbsLineTracker::new(dims.rows),
            blocks: osc133::CommandBlockTracker::new(),
            cached_rows: Vec::with_capacity(dims.rows),
            last_display_offset: 0,
            last_history_size: 0,
            last_dims: (0, 0),
            last_snapshot: None,
            force_full_damage: true,
            grid_mutated_since_snapshot: true,
            last_was_collapsed: false,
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
        {
            let osc_scanner = &mut self.osc_scanner;
            let term = &mut self.term;
            let parser = &mut self.parser;
            let abs_tracker = &mut self.abs_tracker;
            let blocks = &mut self.blocks;

            osc_scanner.scan(bytes, |chunk| match chunk {
                osc133::OscScanChunk::Passthrough(passthrough) => {
                    let mut proxy = osc133::TermProxy::new(term, abs_tracker);
                    parser.advance(&mut proxy, passthrough);
                    if abs_tracker.saw_reset {
                        abs_tracker.saw_reset = false;
                        blocks.clear();
                    }
                    if abs_tracker.saw_clear_saved {
                        abs_tracker.saw_clear_saved = false;
                        blocks.prune_before(abs_tracker.abs_line_zero);
                    }
                    if abs_tracker.saw_clear_all {
                        abs_tracker.saw_clear_all = false;
                        blocks.invalidate_active_prompt_origin();
                    }
                }
                osc133::OscScanChunk::Osc(kind, payload) => {
                    let Some(ev) = osc133::parse_osc_payload(kind, payload) else {
                        return;
                    };
                    match ev {
                        osc133::ParsedOscEvent::Osc7Cwd(cwd) => {
                            blocks.update_cwd(&cwd);
                        }
                        osc133::ParsedOscEvent::Osc133 {
                            marker,
                            cmdline_hint,
                        } => {
                            if term.mode().contains(TermMode::ALT_SCREEN) {
                                return;
                            }
                            let cursor = term.grid().cursor.point;
                            let cursor_abs_line = abs_tracker.line_to_abs(cursor.line);
                            let cursor_col = cursor.column.0.min(u16::MAX as usize) as u16;
                            blocks.handle_marker(
                                marker,
                                cmdline_hint,
                                cursor_abs_line,
                                cursor_col,
                                |s_line, s_col, e_line, e_col| {
                                    extract_grid_range_text(
                                        term,
                                        abs_tracker,
                                        s_line,
                                        s_col,
                                        e_line,
                                        e_col,
                                        true,
                                    )
                                },
                            );
                        }
                    }
                }
            });
        }

        if !self.blocks.blocks().is_empty() {
            let history_size = self.term.grid().history_size();
            if history_size >= self.scrollback_lines {
                let oldest = self.abs_tracker.oldest_retained_abs_line(history_size);
                self.blocks.prune_evicted(oldest);
            }
        }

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
            let old_hist = self.term.grid().history_size();
            self.term.resize(dims);
            let new_hist = self.term.grid().history_size();
            self.abs_tracker
                .on_resize(dims.rows, new_hist as i64 - old_hist as i64);
            self.flush_events();
            self.layout_epoch = self.layout_epoch.saturating_add(1);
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
        let history_size = self.term.grid().history_size();
        let oldest = self.abs_tracker.oldest_retained_abs_line(history_size);
        self.blocks.prune_evicted(oldest);
        self.flush_events();
        self.layout_epoch = self.layout_epoch.saturating_add(1);
        self.force_full_damage = true;
        self.grid_mutated_since_snapshot = true;
        self.bump_generation();
    }

    /// Resets the terminal emulator state (equivalent to RIS).
    pub fn reset(&mut self) {
        self.term.reset_state();
        self.osc_scanner.reset();
        self.abs_tracker.on_reset(self.term.screen_lines());
        self.blocks.clear();
        self.title = None;
        self.title_dirty = false;
        self.flush_events();
        self.layout_epoch = self.layout_epoch.saturating_add(1);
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
        self.blocks.prune_before(self.abs_tracker.abs_line_zero);
        self.flush_events();
        if had_history {
            self.layout_epoch = self.layout_epoch.saturating_add(1);
            self.force_full_damage = true;
            self.grid_mutated_since_snapshot = true;
            self.bump_generation();
        }
    }

    /// Returns all currently tracked OSC 133 command blocks in ascending chronological order.
    pub fn command_blocks(&self) -> &[CommandBlock] {
        self.blocks.blocks()
    }

    /// Returns the most recently reported OSC 7 current working directory, if any.
    pub fn cwd(&self) -> Option<&str> {
        self.blocks.cwd()
    }

    /// Returns the currently executing OSC 133 command text, if the active block is
    /// [`CommandBlockState::Running`] and has a non-empty command line.
    pub fn running_command(&self) -> Option<&str> {
        let block = self.blocks.blocks().last()?;
        if block.state != CommandBlockState::Running {
            return None;
        }
        let cmd = block.command_text.trim();
        (!cmd.is_empty()).then_some(cmd)
    }

    /// Returns `true` if any OSC 133 semantic shell marker has been observed in this session.
    pub fn has_osc133(&self) -> bool {
        self.blocks.has_osc133()
    }

    /// Toggles the collapsed state of the specified command block, returning `true` if updated.
    pub fn toggle_block_collapsed(&mut self, id: CommandBlockId) -> bool {
        if self.blocks.toggle_collapsed(id) {
            self.force_full_damage = true;
            self.grid_mutated_since_snapshot = true;
            self.bump_generation();
            true
        } else {
            false
        }
    }

    /// Explicitly sets the collapsed state of a command block, returning `true` if it changed.
    pub fn set_block_collapsed(&mut self, id: CommandBlockId, collapsed: bool) -> bool {
        if self.blocks.set_collapsed(id, collapsed) {
            self.force_full_damage = true;
            self.grid_mutated_since_snapshot = true;
            self.bump_generation();
            true
        } else {
            false
        }
    }

    /// Returns the extracted command line text for `id`, or `None` if no such block exists.
    pub fn extract_block_command(&self, id: CommandBlockId) -> Option<String> {
        let block = self.blocks.get(id)?;
        if !block.command_text.is_empty() || block.state != CommandBlockState::Prompting {
            return Some(block.command_text.clone());
        }
        let cursor = self.term.grid().cursor.point;
        let cur_abs = self.abs_tracker.line_to_abs(cursor.line);
        let cur_col = cursor.column.0.min(u16::MAX as usize) as u16;
        Some(extract_grid_range_text(
            &self.term,
            &self.abs_tracker,
            block.command_start_abs_line,
            block.command_start_col,
            cur_abs,
            cur_col,
            true,
        ))
    }

    /// Extracts the full command output text for `id` directly from the retained grid,
    /// joining soft-wrapped (`WRAPLINE`) rows without spurious newlines.
    pub fn extract_block_output(&self, id: CommandBlockId) -> Option<String> {
        let block = self.blocks.get(id)?;
        let Some(out_start) = block.output_start_abs_line else {
            return Some(String::new());
        };
        let out_end = if let Some(end) = block.end_abs_line {
            end
        } else {
            let cursor = self.term.grid().cursor.point;
            let cur_abs = self.abs_tracker.line_to_abs(cursor.line);
            if cursor.column.0 == 0 && cur_abs > out_start {
                cur_abs - 1
            } else {
                cur_abs
            }
        };
        if out_end < out_start {
            return Some(String::new());
        }
        Some(extract_grid_lines_text(
            &self.term,
            &self.abs_tracker,
            out_start,
            out_end,
        ))
    }

    /// Returns `Some(new_cwd)` if the OSC 7 CWD changed since the last call.
    pub fn take_cwd_change(&mut self) -> Option<String> {
        self.blocks.take_cwd_change()
    }

    /// Drains all pending `(CommandBlockId, Osc133Marker)` lifecycle transitions since the last call.
    pub fn take_block_events(&mut self) -> Vec<(CommandBlockId, Osc133Marker)> {
        self.blocks.take_events()
    }

    /// Lock-free-publishable snapshot of the active interactive shell prompt input and optional
    /// prompt-derived CWD hint (used by IntelliSense completion).
    ///
    /// Returns `None` inside the alternate screen buffer, when the cursor is hidden, when
    /// mouse reporting is active, when scrolled up into scrollback history, when an OSC 133
    /// command is running or finished, or when no recognized shell prompt prefix is present.
    pub fn active_prompt_snapshot(&self) -> Option<PromptSnapshot> {
        let mode = *self.term.mode();
        if mode.contains(TermMode::ALT_SCREEN)
            || !mode.contains(TermMode::SHOW_CURSOR)
            || mode.intersects(
                TermMode::MOUSE_REPORT_CLICK | TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
            )
            || self.term.grid().display_offset() > 0
        {
            return None;
        }

        let cursor = self.term.grid().cursor.point;
        let cur_abs = self.abs_tracker.line_to_abs(cursor.line);
        let cur_col = cursor.column.0.min(u16::MAX as usize) as u16;
        let need_cwd_hint = self.blocks.cwd().is_none();

        let extract_heuristic = || -> Option<PromptSnapshot> {
            let raw = extract_grid_range_text(
                &self.term,
                &self.abs_tracker,
                cur_abs,
                0,
                cur_abs,
                cur_col,
                false,
            );
            let (delim, after) = osc133::find_heuristic_prompt_split(&raw)?;
            let cwd_hint = need_cwd_hint
                .then(|| osc133::extract_cwd_hint_from_prompt_prefix(&raw[..delim]))
                .flatten()
                .map(Arc::from);
            Some(PromptSnapshot {
                input: Arc::from(&raw[after..]),
                cwd_hint,
            })
        };

        if self.blocks.has_osc133() {
            let prompt_block = self.blocks.active_prompt_block()?;
            if self.blocks.active_prompt_has_command_start() {
                let start_abs = prompt_block.command_start_abs_line;
                let start_col = prompt_block.command_start_col;
                let valid_range = (cur_abs == start_abs && cur_col >= start_col)
                    || (cur_abs > start_abs
                        && is_soft_wrapped_continuation(
                            &self.term,
                            &self.abs_tracker,
                            start_abs,
                            cur_abs,
                        ));
                if valid_range {
                    let input = extract_grid_range_text(
                        &self.term,
                        &self.abs_tracker,
                        start_abs,
                        start_col,
                        cur_abs,
                        cur_col,
                        false,
                    );
                    let cwd_hint = if need_cwd_hint && start_col > 0 {
                        let prefix = extract_grid_range_text(
                            &self.term,
                            &self.abs_tracker,
                            start_abs,
                            0,
                            start_abs,
                            start_col,
                            false,
                        );
                        osc133::extract_cwd_hint_from_prompt_prefix(&prefix).map(Arc::from)
                    } else {
                        None
                    };
                    return Some(PromptSnapshot {
                        input: Arc::from(input),
                        cwd_hint,
                    });
                }
                // Recover cleanly after `Ctrl+L` or terminal resize moving the cursor above or
                // before the recorded OSC 133 `B` origin, while still rejecting hard `\r\n` lines.
                if cur_abs < start_abs || (cur_abs == start_abs && cur_col < start_col) {
                    return extract_heuristic();
                }
                return None;
            }
            return extract_heuristic();
        }

        extract_heuristic()
    }

    /// Extracts the active command line text preceding the cursor when the terminal is
    /// demonstrably waiting at an interactive shell prompt (for IntelliSense completion).
    pub fn active_prompt_input(&self) -> Option<String> {
        self.active_prompt_snapshot().map(|p| p.input.to_string())
    }

    /// Extracts the active command line text preceding the cursor (for IntelliSense completion).
    ///
    /// Returns an empty string when [`Self::active_prompt_input`] returns `None`.
    pub fn active_line_before_cursor(&self) -> String {
        self.active_prompt_input().unwrap_or_default()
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
    #[allow(clippy::option_option)] // Tri-state: unchanged / cleared title / new title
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

/// Returns `true` when every row in `start_abs..end_abs` is soft-wrapped (`WRAPLINE`) into the
/// next row, distinguishing genuine wrapped commands from hard `\r\n` newlines emitted after
/// Enter when a shell does not send OSC 133 `C`.
fn is_soft_wrapped_continuation(
    term: &Term<EngineEventProxy>,
    abs_tracker: &osc133::AbsLineTracker,
    start_abs: u64,
    end_abs: u64,
) -> bool {
    if end_abs <= start_abs {
        return true;
    }
    if end_abs - start_abs > 16 {
        return false;
    }
    let grid = term.grid();
    let cols = grid.columns();
    if cols == 0 {
        return false;
    }
    let min_line = -(grid.history_size() as i32);
    let max_line = grid.screen_lines() as i32 - 1;
    for abs_line in start_abs..end_abs {
        let Some(grid_line) = abs_tracker.abs_to_line(abs_line) else {
            return false;
        };
        if grid_line.0 < min_line || grid_line.0 > max_line {
            return false;
        }
        if !grid[grid_line][Column(cols - 1)]
            .flags
            .contains(AlacFlags::WRAPLINE)
        {
            return false;
        }
    }
    true
}

/// Extracts text from `(start_abs_line, start_col)` up to `(end_abs_line, end_col)` exclusive,
/// handling soft-wrapped (`WRAPLINE`) rows, wide-char spacers, and zero-width combining marks.
fn extract_grid_range_text(
    term: &Term<EngineEventProxy>,
    abs_tracker: &osc133::AbsLineTracker,
    start_abs_line: u64,
    start_col: u16,
    end_abs_line: u64,
    end_col: u16,
    trim_end: bool,
) -> String {
    if end_abs_line < start_abs_line || (end_abs_line == start_abs_line && end_col <= start_col) {
        return String::new();
    }

    let grid = term.grid();
    let cols = grid.columns();
    if cols == 0 {
        return String::new();
    }
    let min_line = -(grid.history_size() as i32);
    let max_line = grid.screen_lines() as i32 - 1;

    // If `end` sits at column 0 of a subsequent line (e.g. `\r\n` emitted right before OSC 133;C),
    // the range ends at the full width of `end_abs_line - 1`.
    let (last_abs_line, last_col_limit) = if end_abs_line > start_abs_line && end_col == 0 {
        (end_abs_line - 1, cols)
    } else {
        (end_abs_line, (end_col as usize).min(cols))
    };

    let mut out = String::new();
    for abs_line in start_abs_line..=last_abs_line {
        let Some(grid_line) = abs_tracker.abs_to_line(abs_line) else {
            continue;
        };
        if grid_line.0 < min_line || grid_line.0 > max_line {
            continue;
        }
        let row = &grid[grid_line];
        let c_start = if abs_line == start_abs_line {
            (start_col as usize).min(cols)
        } else {
            0
        };
        let c_end = if abs_line == last_abs_line {
            last_col_limit
        } else {
            cols
        };
        let mut line_buf = String::new();
        for col in c_start..c_end {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            line_buf.push(cell.c);
            if let Some(zw) = cell.zerowidth() {
                for &ch in zw {
                    line_buf.push(ch);
                }
            }
        }
        let wrapped = row[Column(cols - 1)].flags.contains(AlacFlags::WRAPLINE);
        if abs_line < last_abs_line {
            if wrapped {
                out.push_str(&line_buf);
            } else {
                let trimmed = line_buf.trim_end_matches(' ');
                out.push_str(trimmed);
                out.push('\n');
            }
        } else if trim_end {
            out.push_str(line_buf.trim_end_matches(' '));
        } else {
            out.push_str(&line_buf);
        }
    }

    if trim_end {
        out.trim().to_string()
    } else {
        out
    }
}

/// Extracts full lines `[start_abs_line..=end_abs_line]` from the retained grid.
fn extract_grid_lines_text(
    term: &Term<EngineEventProxy>,
    abs_tracker: &osc133::AbsLineTracker,
    start_abs_line: u64,
    end_abs_line: u64,
) -> String {
    if end_abs_line < start_abs_line {
        return String::new();
    }
    let grid = term.grid();
    let cols = grid.columns();
    if cols == 0 {
        return String::new();
    }
    let min_line = -(grid.history_size() as i32);
    let max_line = grid.screen_lines() as i32 - 1;
    let oldest = abs_tracker.oldest_retained_abs_line(grid.history_size());
    let max_abs = abs_tracker.abs_line_zero + (grid.screen_lines().saturating_sub(1)) as u64;

    let clamped_start = start_abs_line.max(oldest);
    let clamped_end = end_abs_line.min(max_abs);
    if clamped_end < clamped_start {
        return String::new();
    }

    let mut out = String::new();
    for abs_line in clamped_start..=clamped_end {
        let Some(grid_line) = abs_tracker.abs_to_line(abs_line) else {
            continue;
        };
        if grid_line.0 < min_line || grid_line.0 > max_line {
            continue;
        }
        let row = &grid[grid_line];
        let mut line_buf = String::with_capacity(cols);
        for col in 0..cols {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            line_buf.push(cell.c);
            if let Some(zw) = cell.zerowidth() {
                for &ch in zw {
                    line_buf.push(ch);
                }
            }
        }
        let wrapped = row[Column(cols - 1)].flags.contains(AlacFlags::WRAPLINE);
        if wrapped {
            out.push_str(&line_buf);
        } else {
            out.push_str(line_buf.trim_end_matches(' '));
            if abs_line < clamped_end {
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
