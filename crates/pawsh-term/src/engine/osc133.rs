//! Zero-allocation streaming OSC 133 (FinalTerm / shell integration semantic prompts)
//! and OSC 7 (current working directory URI) scanner, exact `TermProxy` scroll tracker,
//! and bounded [`CommandBlockTracker`].
//!
//! # Performance Guarantee
//! `vte 0.15`'s `ansi::Processor::osc_dispatch` silently discards OSC `133` and OSC `7`
//! into `_ => unhandled(params)` without invoking `Handler`. To intercept them cleanly at
//! exact grid line/column positions with minimal overhead on raw VTE floods:
//! - [`OscScanner`] scans incoming bytes using SIMD `memchr::memmem::Finder::new(b"\x1b]")`.
//! - When no `\x1b]` exists in a chunk (e.g. plain ASCII or `\x1b[` SGR floods), the entire
//!   chunk passes straight to `vte::ansi::Processor::advance` with zero allocations.
//! - Intercepted `133;` and `7;` sequences are consumed before reaching `vte`, avoiding
//!   `vte`'s `debug!("[unhandled osc_dispatch]")` string formatting allocations.

use std::cmp;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{BidirectionalIterator, Dimensions, GridCell};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{
    Attr, CharsetIndex, ClearMode, CursorShape as AnsiCursorShape, CursorStyle as AnsiCursorStyle,
    Handler, Hyperlink, KeyboardModes, KeyboardModesApplyBehavior, LineClearMode, Mode,
    ModifyOtherKeys, NamedPrivateMode, PrivateMode, Rgb, ScpCharPath, ScpUpdateMode,
    StandardCharset, TabulationClearMode,
};
use memchr::memmem;
use pawsh_core::{CommandBlock, CommandBlockId, CommandBlockState, Osc133Marker};

/// Maximum number of command blocks retained per terminal session.
pub const MAX_COMMAND_BLOCKS: usize = 2_000;

/// Maximum OSC payload size buffered on the stack (`1 KiB`) before discarding overflowed sequence.
const MAX_OSC_PAYLOAD_LEN: usize = 1024;

/// Maximum OSC numeric prefix digits buffered before `;` (e.g. `133` = 3 bytes).
const MAX_OSC_CODE_LEN: usize = 8;

/// Kind of OSC sequence intercepted by [`OscScanner`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InterceptedOscKind {
    Osc133,
    Osc7,
}

/// Chunk emitted in strict byte order by [`OscScanner::scan`].
#[derive(Clone, Copy, Debug)]
pub(crate) enum OscScanChunk<'a> {
    Passthrough(&'a [u8]),
    Osc(InterceptedOscKind, &'a [u8]),
}

/// Parsed semantic OSC event emitted by [`OscScanner`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ParsedOscEvent {
    Osc133 {
        marker: Osc133Marker,
        cmdline_hint: Option<String>,
    },
    Osc7Cwd(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScannerState {
    Ground,
    SawEsc,
    CollectingCode,
    CollectingPayload {
        kind: InterceptedOscKind,
        saw_esc: bool,
        overflowed: bool,
    },
}

/// Zero-allocation streaming byte scanner intercepting `OSC 133` and `OSC 7` across
/// arbitrary chunk boundaries while forwarding all other terminal bytes verbatim.
pub(crate) struct OscScanner {
    finder: memmem::Finder<'static>,
    state: ScannerState,
    code_buf: [u8; MAX_OSC_CODE_LEN],
    code_len: usize,
    payload_buf: [u8; MAX_OSC_PAYLOAD_LEN],
    payload_len: usize,
}

impl Default for OscScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl OscScanner {
    pub(crate) fn new() -> Self {
        Self {
            finder: memmem::Finder::new(b"\x1b]"),
            state: ScannerState::Ground,
            code_buf: [0u8; MAX_OSC_CODE_LEN],
            code_len: 0,
            payload_buf: [0u8; MAX_OSC_PAYLOAD_LEN],
            payload_len: 0,
        }
    }

    /// Resets scanner state (called on terminal RIS reset).
    pub(crate) fn reset(&mut self) {
        self.state = ScannerState::Ground;
        self.code_len = 0;
        self.payload_len = 0;
    }

    /// Feeds `bytes` through the scanner, invoking `on_chunk` in strict byte order for
    /// non-intercepted slices and intercepted `OSC 133`/`OSC 7` payloads.
    #[inline]
    pub(crate) fn scan<F>(&mut self, bytes: &[u8], mut on_chunk: F)
    where
        F: FnMut(OscScanChunk<'_>),
    {
        if bytes.is_empty() {
            return;
        }

        // Ultra-fast common case: in Ground state with no `\x1b]` anywhere in `bytes`.
        if self.state == ScannerState::Ground && self.finder.find(bytes).is_none() {
            if bytes[bytes.len() - 1] == 0x1b {
                if bytes.len() > 1 {
                    on_chunk(OscScanChunk::Passthrough(&bytes[..bytes.len() - 1]));
                }
                self.state = ScannerState::SawEsc;
            } else {
                on_chunk(OscScanChunk::Passthrough(bytes));
            }
            return;
        }

        self.scan_slow(bytes, &mut on_chunk);
    }

    fn scan_slow<F>(&mut self, bytes: &[u8], on_chunk: &mut F)
    where
        F: FnMut(OscScanChunk<'_>),
    {
        let mut i = 0usize;
        let len = bytes.len();

        while i < len {
            match self.state {
                ScannerState::Ground => {
                    let rem = &bytes[i..];
                    if let Some(rel) = self.finder.find(rem) {
                        if rel > 0 {
                            on_chunk(OscScanChunk::Passthrough(&rem[..rel]));
                        }
                        i += rel + 2;
                        self.code_len = 0;
                        self.state = ScannerState::CollectingCode;
                    } else if rem[rem.len() - 1] == 0x1b {
                        if rem.len() > 1 {
                            on_chunk(OscScanChunk::Passthrough(&rem[..rem.len() - 1]));
                        }
                        self.state = ScannerState::SawEsc;
                        i = len;
                    } else {
                        on_chunk(OscScanChunk::Passthrough(rem));
                        i = len;
                    }
                }
                ScannerState::SawEsc => {
                    if bytes[i] == b']' {
                        i += 1;
                        self.code_len = 0;
                        self.state = ScannerState::CollectingCode;
                    } else {
                        on_chunk(OscScanChunk::Passthrough(&[0x1b]));
                        self.state = ScannerState::Ground;
                        // Do not consume `bytes[i]`; re-process it in Ground state.
                    }
                }
                ScannerState::CollectingCode => {
                    let b = bytes[i];
                    if b.is_ascii_digit() && self.code_len < MAX_OSC_CODE_LEN {
                        self.code_buf[self.code_len] = b;
                        self.code_len += 1;
                        i += 1;
                    } else if b == b';' {
                        i += 1;
                        let code = &self.code_buf[..self.code_len];
                        if code == b"133" {
                            self.payload_len = 0;
                            self.state = ScannerState::CollectingPayload {
                                kind: InterceptedOscKind::Osc133,
                                saw_esc: false,
                                overflowed: false,
                            };
                        } else if code == b"7" {
                            self.payload_len = 0;
                            self.state = ScannerState::CollectingPayload {
                                kind: InterceptedOscKind::Osc7,
                                saw_esc: false,
                                overflowed: false,
                            };
                        } else {
                            // Replay normal OSC prefix (e.g. `\x1b]0;`, `\x1b]52;`) to VTE.
                            let mut replay = [0u8; MAX_OSC_CODE_LEN + 3];
                            replay[0] = 0x1b;
                            replay[1] = b']';
                            replay[2..2 + self.code_len]
                                .copy_from_slice(&self.code_buf[..self.code_len]);
                            replay[2 + self.code_len] = b';';
                            on_chunk(OscScanChunk::Passthrough(&replay[..3 + self.code_len]));
                            self.code_len = 0;
                            self.state = ScannerState::Ground;
                        }
                    } else {
                        // Not a semicolon-delimited 133/7 OSC: replay buffered `\x1b]<code>`.
                        let mut replay = [0u8; MAX_OSC_CODE_LEN + 2];
                        replay[0] = 0x1b;
                        replay[1] = b']';
                        replay[2..2 + self.code_len]
                            .copy_from_slice(&self.code_buf[..self.code_len]);
                        on_chunk(OscScanChunk::Passthrough(&replay[..2 + self.code_len]));
                        self.code_len = 0;
                        self.state = ScannerState::Ground;
                        // Do not consume `bytes[i]` so Ground handles ESC/BEL/etc. cleanly.
                    }
                }
                ScannerState::CollectingPayload {
                    kind,
                    mut saw_esc,
                    mut overflowed,
                } => {
                    if saw_esc {
                        let b = bytes[i];
                        if b == b'\\' {
                            // ST (`\x1b\\`) terminator complete.
                            i += 1;
                            if !overflowed {
                                on_chunk(OscScanChunk::Osc(
                                    kind,
                                    &self.payload_buf[..self.payload_len],
                                ));
                            }
                            self.payload_len = 0;
                            self.state = ScannerState::Ground;
                        } else if b == 0x1b {
                            i += 1;
                            self.state = ScannerState::CollectingPayload {
                                kind,
                                saw_esc: true,
                                overflowed,
                            };
                        } else {
                            // Interrupted OSC: another ESC sequence started; abort OSC and replay ESC.
                            self.payload_len = 0;
                            self.state = ScannerState::SawEsc;
                            // Re-examine `bytes[i]` in SawEsc state (handles `\x1b]` or `\x1b[`!).
                        }
                    } else {
                        let rem = &bytes[i..];
                        if let Some(rel) = memchr::memchr2(0x07, 0x1b, rem) {
                            let chunk = &rem[..rel];
                            if !overflowed {
                                if self.payload_len + chunk.len() <= MAX_OSC_PAYLOAD_LEN {
                                    self.payload_buf
                                        [self.payload_len..self.payload_len + chunk.len()]
                                        .copy_from_slice(chunk);
                                    self.payload_len += chunk.len();
                                } else {
                                    overflowed = true;
                                }
                            }
                            let term_byte = rem[rel];
                            i += rel + 1;
                            if term_byte == 0x07 {
                                // BEL (`\x07`) terminator complete.
                                if !overflowed {
                                    on_chunk(OscScanChunk::Osc(
                                        kind,
                                        &self.payload_buf[..self.payload_len],
                                    ));
                                }
                                self.payload_len = 0;
                                self.state = ScannerState::Ground;
                            } else {
                                saw_esc = true;
                                self.state = ScannerState::CollectingPayload {
                                    kind,
                                    saw_esc,
                                    overflowed,
                                };
                            }
                        } else {
                            if !overflowed {
                                if self.payload_len + rem.len() <= MAX_OSC_PAYLOAD_LEN {
                                    self.payload_buf
                                        [self.payload_len..self.payload_len + rem.len()]
                                        .copy_from_slice(rem);
                                    self.payload_len += rem.len();
                                } else {
                                    overflowed = true;
                                }
                            }
                            i = len;
                            self.state = ScannerState::CollectingPayload {
                                kind,
                                saw_esc: false,
                                overflowed,
                            };
                        }
                    }
                }
            }
        }
    }
}

/// Parses an intercepted `OSC 133` or `OSC 7` payload into a [`ParsedOscEvent`].
pub(crate) fn parse_osc_payload(
    kind: InterceptedOscKind,
    payload: &[u8],
) -> Option<ParsedOscEvent> {
    match kind {
        InterceptedOscKind::Osc133 => parse_osc133_payload(payload),
        InterceptedOscKind::Osc7 => parse_osc7_cwd(payload).map(ParsedOscEvent::Osc7Cwd),
    }
}

fn parse_osc133_payload(payload: &[u8]) -> Option<ParsedOscEvent> {
    let raw = std::str::from_utf8(payload).ok()?.trim();
    if raw.is_empty() {
        return None;
    }

    let mut parts = raw.split(';');
    let code = parts.next()?.trim();

    match code {
        "A" => Some(ParsedOscEvent::Osc133 {
            marker: Osc133Marker::PromptStart,
            cmdline_hint: None,
        }),
        "B" => Some(ParsedOscEvent::Osc133 {
            marker: Osc133Marker::CommandStart,
            cmdline_hint: None,
        }),
        "C" => {
            let mut cmdline_hint = None;
            for param in parts {
                if let Some(val) = param.strip_prefix("cmdline_url=") {
                    let decoded = percent_decode(val.as_bytes());
                    if !decoded.trim().is_empty() {
                        cmdline_hint = Some(decoded);
                    }
                } else if let Some(val) = param.strip_prefix("cmdline=")
                    && !val.trim().is_empty()
                {
                    cmdline_hint = Some(val.to_string());
                }
            }
            Some(ParsedOscEvent::Osc133 {
                marker: Osc133Marker::CommandExecuted,
                cmdline_hint,
            })
        }
        "D" => {
            let exit_code = parts.next().and_then(parse_osc133_exit_code);
            Some(ParsedOscEvent::Osc133 {
                marker: Osc133Marker::CommandFinished { exit_code },
                cmdline_hint: None,
            })
        }
        _ => None,
    }
}

fn parse_osc133_exit_code(raw_code: &str) -> Option<i32> {
    let trimmed = raw_code.trim();
    if trimmed.is_empty() || trimmed.contains('=') {
        return None;
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u32::from_str_radix(hex, 16).ok().map(|v| v as i32);
    }
    // Accept both signed decimal (PowerShell `$LASTEXITCODE`, POSIX) and unsigned 32-bit
    // decimal (Windows HRESULT/NTSTATUS values > i32::MAX emitted as u32 by some shells).
    trimmed
        .parse::<i32>()
        .ok()
        .or_else(|| trimmed.parse::<u32>().ok().map(|v| v as i32))
}

/// Parses an OSC 7 payload (`file://host/path`, `file:///C:/Users/foo%20bar`, or raw path)
/// into a clean percent-decoded working directory string.
pub(crate) fn parse_osc7_cwd(payload: &[u8]) -> Option<String> {
    let raw = std::str::from_utf8(payload).ok()?.trim();
    if raw.is_empty() {
        return None;
    }

    let path_part = if raw.len() >= 7 && raw[..7].eq_ignore_ascii_case("file://") {
        let after_scheme = &raw[7..];
        let slash_idx = after_scheme.find('/')?;
        &after_scheme[slash_idx..]
    } else if raw.starts_with('/') || (raw.len() >= 2 && raw.as_bytes()[1] == b':') {
        raw
    } else {
        return None;
    };

    let mut decoded = percent_decode(path_part.as_bytes());
    // Strip leading `/` before Windows drive letters: `/C:/Users/name` -> `C:/Users/name`.
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        decoded.remove(0);
    }

    if decoded.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

fn percent_decode(input: &[u8]) -> String {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0usize;
    while i < input.len() {
        if input[i] == b'%'
            && i + 2 < input.len()
            && let (Some(hi), Some(lo)) = (hex_val(input[i + 1]), hex_val(input[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(input[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[inline]
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Exact scroll-region and scroll-off tracking state synchronized with `alacritty_terminal::Term`.
#[derive(Clone, Copy, Debug)]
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
}

impl AbsLineTracker {
    pub(crate) fn new(screen_lines: usize) -> Self {
        Self {
            abs_line_zero: 0,
            scroll_region_top: 0,
            scroll_region_bottom: screen_lines as i32,
            saw_reset: false,
            saw_clear_saved: false,
            saw_clear_all: false,
        }
    }

    #[inline]
    pub(crate) fn on_resize(&mut self, new_screen_lines: usize, history_delta: i64) {
        if history_delta > 0 {
            self.abs_line_zero = self.abs_line_zero.saturating_add(history_delta as u64);
        } else if history_delta < 0 {
            self.abs_line_zero = self
                .abs_line_zero
                .saturating_sub(history_delta.unsigned_abs());
        }
        self.scroll_region_top = 0;
        self.scroll_region_bottom = new_screen_lines as i32;
    }

    #[inline]
    pub(crate) fn on_reset(&mut self, screen_lines: usize) {
        self.abs_line_zero = 0;
        self.scroll_region_top = 0;
        self.scroll_region_bottom = screen_lines as i32;
        self.saw_reset = false;
        self.saw_clear_saved = false;
        self.saw_clear_all = false;
    }

    /// Converts a grid `Line` (`-history_size .. screen_lines`) into its monotonic `abs_line`.
    #[inline]
    pub(crate) fn line_to_abs(&self, line: Line) -> u64 {
        let v = self.abs_line_zero as i64 + line.0 as i64;
        v.max(0) as u64
    }

    /// Converts a monotonic `abs_line` back into a grid `Line` if it lies within `i32` bounds.
    #[inline]
    pub(crate) fn abs_to_line(&self, abs_line: u64) -> Option<Line> {
        let diff = abs_line as i128 - self.abs_line_zero as i128;
        i32::try_from(diff).ok().map(Line)
    }

    /// Returns the oldest retained absolute line coordinate in the grid (`Line(-history_size)`).
    #[inline]
    pub(crate) fn oldest_retained_abs_line(&self, history_size: usize) -> u64 {
        self.abs_line_zero.saturating_sub(history_size as u64)
    }
}

/// Zero-overhead `vte::ansi::Handler` wrapper forwarding every method to `alacritty_terminal::Term`
/// while maintaining exact monotonic [`AbsLineTracker::abs_line_zero`] even when
/// `history_size == scrollback_lines`.
pub(crate) struct TermProxy<'a, T: EventListener> {
    pub(crate) term: &'a mut Term<T>,
    pub(crate) tracker: &'a mut AbsLineTracker,
    cols: usize,
}

impl<'a, T: EventListener> TermProxy<'a, T> {
    #[inline]
    pub(crate) fn new(term: &'a mut Term<T>, tracker: &'a mut AbsLineTracker) -> Self {
        let cols = term.columns();
        Self {
            term,
            tracker,
            cols,
        }
    }

    #[inline(never)]
    fn input_slow(&mut self, c: char) {
        let in_primary = !self.term.mode().contains(TermMode::ALT_SCREEN);
        let at_scroll_bottom = in_primary
            && self.tracker.scroll_region_top == 0
            && self.term.grid().cursor.point.line.0 + 1 == self.tracker.scroll_region_bottom;

        if !at_scroll_bottom {
            self.term.input(c);
            return;
        }

        let prev_hist = self.term.grid().history_size();
        let prev_needs_wrap = self.term.grid().cursor.input_needs_wrap;
        let prev_col = self.term.grid().cursor.point.column.0;
        let prev_line = self.term.grid().cursor.point.line;

        self.term.input(c);

        let new_hist = self.term.grid().history_size();
        if new_hist > prev_hist {
            self.tracker.abs_line_zero = self
                .tracker
                .abs_line_zero
                .saturating_add((new_hist - prev_hist) as u64);
        } else {
            // Scrollback ring is at capacity (or max_scroll_limit == 0): detect wrap directly.
            let cursor = &self.term.grid().cursor;
            let new_col = cursor.point.column.0;
            let new_needs_wrap = cursor.input_needs_wrap;
            let wrapped = if prev_needs_wrap {
                // Non-zero-width char cleared wrap flag OR wrapped cursor to column 0/1.
                !new_needs_wrap
                    || new_col < prev_col
                    || (self.cols <= 2
                        && cursor.point.line == prev_line
                        && self.term.grid()[prev_line][Column(0)].c == c)
            } else {
                // Wide char didn't fit on last column and wrapped to the next line.
                prev_col + 1 >= self.cols && new_col < prev_col
            };
            if wrapped {
                self.tracker.abs_line_zero = self.tracker.abs_line_zero.saturating_add(1);
            }
        }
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
        let cursor = &self.term.grid().cursor;
        if cursor.input_needs_wrap || (!c.is_ascii() && cursor.point.column.0 + 1 >= self.cols) {
            self.input_slow(c);
            return;
        }
        self.term.input(c);
    }

    #[inline(always)]
    fn goto(&mut self, line: i32, col: usize) {
        self.term.goto(line, col);
    }

    #[inline(always)]
    fn goto_line(&mut self, line: i32) {
        self.term.goto_line(line);
    }

    #[inline(always)]
    fn goto_col(&mut self, col: usize) {
        self.term.goto_col(col);
    }

    #[inline(always)]
    fn insert_blank(&mut self, count: usize) {
        self.term.insert_blank(count);
    }

    #[inline(always)]
    fn move_up(&mut self, rows: usize) {
        self.term.move_up(rows);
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
    }

    #[inline(always)]
    fn put_tab(&mut self, count: u16) {
        self.term.put_tab(count);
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
        let will_scroll = self.tracker.scroll_region_top == 0
            && self.term.grid().cursor.point.line.0 + 1 == self.tracker.scroll_region_bottom;
        self.term.linefeed();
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
        let will_scroll = self.tracker.scroll_region_top == 0
            && self.term.grid().cursor.point.line.0 + 1 == self.tracker.scroll_region_bottom;
        self.term.newline();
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
            let region_len = (self.tracker.scroll_region_bottom - self.tracker.scroll_region_top)
                .max(0) as usize;
            cmp::min(lines, region_len)
        } else {
            0
        };
        self.term.scroll_up(lines);
        self.record_primary_scroll_up(positions);
    }

    #[inline(always)]
    fn scroll_down(&mut self, lines: usize) {
        self.term.scroll_down(lines);
    }

    #[inline(always)]
    fn insert_blank_lines(&mut self, lines: usize) {
        self.term.insert_blank_lines(lines);
    }

    #[inline(always)]
    fn delete_lines(&mut self, lines: usize) {
        let origin = self.term.grid().cursor.point.line.0;
        let positions = if lines > 0
            && origin == 0
            && self.tracker.scroll_region_top == 0
            && origin < self.tracker.scroll_region_bottom
        {
            cmp::min(lines, self.tracker.scroll_region_bottom as usize)
        } else {
            0
        };
        self.term.delete_lines(lines);
        self.record_primary_scroll_up(positions);
    }

    #[inline(always)]
    fn erase_chars(&mut self, count: usize) {
        self.term.erase_chars(count);
    }

    #[inline(always)]
    fn delete_chars(&mut self, count: usize) {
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
    }

    #[inline(always)]
    fn clear_line(&mut self, mode: LineClearMode) {
        self.term.clear_line(mode);
    }

    #[inline(always)]
    fn clear_screen(&mut self, mode: ClearMode) {
        match mode {
            ClearMode::All if !self.term.mode().contains(TermMode::ALT_SCREEN) => {
                // Mirror `alacritty_terminal::Grid::clear_viewport` exact scroll line count.
                let grid = self.term.grid();
                let screen_lines = grid.screen_lines();
                let end = Point::new(Line(screen_lines as i32 - 1), Column(grid.columns()));
                let mut iter = grid.iter_from(end);
                while let Some(cell) = iter.prev() {
                    if !cell.is_empty() || cell.point.line < 0 {
                        break;
                    }
                }
                let positions = (iter.point().line.0 + 1).max(0) as usize;
                self.term.clear_screen(mode);
                self.record_primary_scroll_up(positions);
                self.tracker.saw_clear_all = true;
            }
            ClearMode::Saved => {
                self.term.clear_screen(mode);
                self.tracker.saw_clear_saved = true;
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
    }

    #[inline(always)]
    fn reverse_index(&mut self) {
        self.term.reverse_index();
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
        if matches!(mode, PrivateMode::Named(NamedPrivateMode::ColumnMode)) {
            self.tracker.scroll_region_top = 0;
            self.tracker.scroll_region_bottom = self.term.screen_lines() as i32;
        }
        self.term.set_private_mode(mode);
    }

    #[inline(always)]
    fn unset_private_mode(&mut self, mode: PrivateMode) {
        if matches!(mode, PrivateMode::Named(NamedPrivateMode::ColumnMode)) {
            self.tracker.scroll_region_top = 0;
            self.tracker.scroll_region_bottom = self.term.screen_lines() as i32;
        }
        self.term.unset_private_mode(mode);
    }

    #[inline(always)]
    fn report_private_mode(&mut self, mode: PrivateMode) {
        self.term.report_private_mode(mode);
    }

    #[inline(always)]
    fn set_scrolling_region(&mut self, top: usize, bottom: Option<usize>) {
        let screen_lines = self.term.screen_lines();
        let resolved_bottom = bottom.unwrap_or(screen_lines);
        if top < resolved_bottom {
            let start = (top as i32 - 1).min(screen_lines as i32);
            let end = (resolved_bottom as i32).min(screen_lines as i32);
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
        self.term.set_color(index, color);
    }

    #[inline(always)]
    fn dynamic_color_sequence(&mut self, prefix: String, index: usize, terminator: &str) {
        self.term.dynamic_color_sequence(prefix, index, terminator);
    }

    #[inline(always)]
    fn reset_color(&mut self, index: usize) {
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
        self.term.report_keyboard_mode();
    }

    #[inline(always)]
    fn push_keyboard_mode(&mut self, mode: KeyboardModes) {
        self.term.push_keyboard_mode(mode);
    }

    #[inline(always)]
    fn pop_keyboard_modes(&mut self, to_pop: u16) {
        self.term.pop_keyboard_modes(to_pop);
    }

    #[inline(always)]
    fn set_keyboard_mode(&mut self, mode: KeyboardModes, behavior: KeyboardModesApplyBehavior) {
        self.term.set_keyboard_mode(mode, behavior);
    }

    #[inline(always)]
    fn set_modify_other_keys(&mut self, mode: ModifyOtherKeys) {
        self.term.set_modify_other_keys(mode);
    }

    #[inline(always)]
    fn report_modify_other_keys(&mut self) {
        self.term.report_modify_other_keys();
    }

    #[inline(always)]
    fn set_scp(&mut self, char_path: ScpCharPath, update_mode: ScpUpdateMode) {
        self.term.set_scp(char_path, update_mode);
    }
}

#[inline]
fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis().min(u64::MAX as u128) as u64)
}

/// Tracks semantic shell [`CommandBlock`]s from OSC 133 A/B/C/D markers with a bounded
/// [`MAX_COMMAND_BLOCKS`] ring, collapse/expand counts, and pending control events.
pub(crate) struct CommandBlockTracker {
    blocks: Vec<CommandBlock>,
    next_id: u64,
    collapsed_count: usize,
    pending_events: Vec<(CommandBlockId, Osc133Marker)>,
    cwd: Option<Arc<str>>,
    cwd_dirty: bool,
    active_prompt_has_b: bool,
}

impl Default for CommandBlockTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandBlockTracker {
    pub(crate) fn new() -> Self {
        Self {
            blocks: Vec::new(),
            next_id: 1,
            collapsed_count: 0,
            pending_events: Vec::new(),
            cwd: None,
            cwd_dirty: false,
            active_prompt_has_b: false,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.blocks.clear();
        self.collapsed_count = 0;
        self.pending_events.clear();
        self.active_prompt_has_b = false;
    }

    #[inline]
    pub(crate) fn blocks(&self) -> &[CommandBlock] {
        &self.blocks
    }

    #[inline]
    pub(crate) fn collapsed_count(&self) -> usize {
        self.collapsed_count
    }

    #[inline]
    pub(crate) fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    #[inline]
    pub(crate) fn cwd_arc(&self) -> Option<Arc<str>> {
        self.cwd.clone()
    }

    pub(crate) fn update_cwd(&mut self, new_cwd: &str) -> bool {
        let trimmed = new_cwd.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.cwd.as_deref() == Some(trimmed) {
            return false;
        }
        self.cwd = Some(Arc::from(trimmed));
        self.cwd_dirty = true;
        true
    }

    pub(crate) fn take_cwd_change(&mut self) -> Option<String> {
        if self.cwd_dirty {
            self.cwd_dirty = false;
            self.cwd.as_deref().map(ToOwned::to_owned)
        } else {
            None
        }
    }

    pub(crate) fn take_events(&mut self) -> Vec<(CommandBlockId, Osc133Marker)> {
        if self.pending_events.is_empty() {
            Vec::new()
        } else {
            std::mem::take(&mut self.pending_events)
        }
    }

    /// Handles an OSC 133 A/B/C/D marker at `(cursor_abs_line, cursor_col)`.
    ///
    /// `extract_cmd` is invoked lazily ONLY on `CommandExecuted` (`C`) to read the entered
    /// command line from the terminal grid between `(cmd_start_line, cmd_start_col)` and
    /// `(cursor_abs_line, cursor_col)`.
    pub(crate) fn handle_marker<F>(
        &mut self,
        marker: Osc133Marker,
        cmdline_hint: Option<String>,
        cursor_abs_line: u64,
        cursor_col: u16,
        extract_cmd: F,
    ) -> Option<CommandBlockId>
    where
        F: FnOnce(u64, u16, u64, u16) -> String,
    {
        let now = now_unix_ms();

        match marker {
            Osc133Marker::PromptStart => {
                // Close any dangling previous block cleanly (e.g. interrupted command / Ctrl+C).
                if let Some(last) = self.blocks.last_mut() {
                    match last.state {
                        CommandBlockState::Running => {
                            let end = finish_end_line(
                                last.output_start_abs_line,
                                last.command_start_abs_line,
                                cursor_abs_line,
                                cursor_col,
                            );
                            if end < last.output_start_abs_line.unwrap_or(0) {
                                last.output_start_abs_line = None;
                            }
                            last.end_abs_line = Some(end);
                            last.state = CommandBlockState::Finished { exit_code: None };
                            last.finished_at_unix_ms = Some(now);
                            last.duration_ms = Some(now.saturating_sub(last.started_at_unix_ms));
                        }
                        CommandBlockState::Prompting => {
                            // Unexecuted prompt (e.g. blank Enter or Ctrl+C at prompt): reuse slot.
                            let id = last.id;
                            last.prompt_start_abs_line = cursor_abs_line;
                            last.command_start_abs_line = cursor_abs_line;
                            last.command_start_col = cursor_col;
                            last.command_text.clear();
                            last.cwd = self.cwd.as_deref().map(ToOwned::to_owned);
                            last.started_at_unix_ms = now;
                            self.active_prompt_has_b = false;
                            self.pending_events.push((id, marker));
                            return Some(id);
                        }
                        CommandBlockState::Finished { .. } => {}
                    }
                }

                let id = self.alloc_block_id();
                self.blocks.push(CommandBlock {
                    id,
                    prompt_start_abs_line: cursor_abs_line,
                    command_start_abs_line: cursor_abs_line,
                    command_start_col: cursor_col,
                    output_start_abs_line: None,
                    end_abs_line: None,
                    command_text: String::new(),
                    cwd: self.cwd.as_deref().map(ToOwned::to_owned),
                    state: CommandBlockState::Prompting,
                    started_at_unix_ms: now,
                    finished_at_unix_ms: None,
                    duration_ms: None,
                    collapsed: false,
                });
                self.enforce_cap();
                self.active_prompt_has_b = false;
                self.pending_events.push((id, marker));
                Some(id)
            }
            Osc133Marker::CommandStart => {
                let id = if let Some(last) = self.blocks.last_mut()
                    && last.state == CommandBlockState::Prompting
                {
                    last.command_start_abs_line = cursor_abs_line;
                    last.command_start_col = cursor_col;
                    last.cwd = self.cwd.as_deref().map(ToOwned::to_owned);
                    last.id
                } else {
                    // Shell emitted `B` without a preceding `A`.
                    let id = self.alloc_block_id();
                    self.blocks.push(CommandBlock {
                        id,
                        prompt_start_abs_line: cursor_abs_line,
                        command_start_abs_line: cursor_abs_line,
                        command_start_col: cursor_col,
                        output_start_abs_line: None,
                        end_abs_line: None,
                        command_text: String::new(),
                        cwd: self.cwd.as_deref().map(ToOwned::to_owned),
                        state: CommandBlockState::Prompting,
                        started_at_unix_ms: now,
                        finished_at_unix_ms: None,
                        duration_ms: None,
                        collapsed: false,
                    });
                    self.enforce_cap();
                    id
                };
                self.active_prompt_has_b = true;
                self.pending_events.push((id, marker));
                Some(id)
            }
            Osc133Marker::CommandExecuted => {
                let id = if let Some(last) = self.blocks.last_mut()
                    && last.state == CommandBlockState::Prompting
                {
                    let extracted = extract_cmd(
                        last.command_start_abs_line,
                        last.command_start_col,
                        cursor_abs_line,
                        cursor_col,
                    );
                    last.command_text = if extracted.is_empty() {
                        cmdline_hint.unwrap_or_default()
                    } else {
                        extracted
                    };
                    last.output_start_abs_line = Some(if cursor_col > 0 {
                        cursor_abs_line.saturating_add(1)
                    } else {
                        cursor_abs_line
                    });
                    last.state = CommandBlockState::Running;
                    last.started_at_unix_ms = now;
                    last.id
                } else {
                    // Shell emitted `C` directly without `A`/`B`.
                    let id = self.alloc_block_id();
                    self.blocks.push(CommandBlock {
                        id,
                        prompt_start_abs_line: cursor_abs_line,
                        command_start_abs_line: cursor_abs_line,
                        command_start_col: 0,
                        output_start_abs_line: Some(cursor_abs_line),
                        end_abs_line: None,
                        command_text: cmdline_hint.unwrap_or_default(),
                        cwd: self.cwd.as_deref().map(ToOwned::to_owned),
                        state: CommandBlockState::Running,
                        started_at_unix_ms: now,
                        finished_at_unix_ms: None,
                        duration_ms: None,
                        collapsed: false,
                    });
                    self.enforce_cap();
                    id
                };
                self.active_prompt_has_b = false;
                self.pending_events.push((id, marker));
                Some(id)
            }
            Osc133Marker::CommandFinished { exit_code } => {
                // Find the active Running block (ignore stray startup `D` when no command ran).
                let last = self.blocks.last_mut()?;
                if last.state != CommandBlockState::Running {
                    return None;
                }

                let output_start = last.output_start_abs_line;
                if let Some(out_start) = output_start {
                    if cursor_abs_line == out_start && cursor_col == 0 {
                        // Command produced zero output lines.
                        last.output_start_abs_line = None;
                        last.end_abs_line = Some(last.command_start_abs_line);
                    } else {
                        let end = finish_end_line(
                            Some(out_start),
                            last.command_start_abs_line,
                            cursor_abs_line,
                            cursor_col,
                        );
                        if end < out_start {
                            last.output_start_abs_line = None;
                            last.end_abs_line = Some(last.command_start_abs_line);
                        } else {
                            last.end_abs_line = Some(end);
                        }
                    }
                } else {
                    last.end_abs_line = Some(last.command_start_abs_line);
                }

                last.state = CommandBlockState::Finished { exit_code };
                last.finished_at_unix_ms = Some(now);
                last.duration_ms = Some(now.saturating_sub(last.started_at_unix_ms));
                let id = last.id;
                self.active_prompt_has_b = false;
                self.pending_events.push((id, marker));
                Some(id)
            }
        }
    }

    pub(crate) fn get(&self, id: CommandBlockId) -> Option<&CommandBlock> {
        self.blocks
            .binary_search_by_key(&id.0, |b| b.id.0)
            .ok()
            .map(|idx| &self.blocks[idx])
    }

    pub(crate) fn set_collapsed(&mut self, id: CommandBlockId, collapsed: bool) -> bool {
        let Ok(idx) = self.blocks.binary_search_by_key(&id.0, |b| b.id.0) else {
            return false;
        };
        let block = &mut self.blocks[idx];
        if block.collapsed == collapsed {
            return false;
        }
        block.collapsed = collapsed;
        if collapsed {
            self.collapsed_count += 1;
        } else {
            self.collapsed_count = self.collapsed_count.saturating_sub(1);
        }
        true
    }

    pub(crate) fn toggle_collapsed(&mut self, id: CommandBlockId) -> bool {
        let Ok(idx) = self.blocks.binary_search_by_key(&id.0, |b| b.id.0) else {
            return false;
        };
        let next = !self.blocks[idx].collapsed;
        self.set_collapsed(id, next)
    }

    /// Prunes finished blocks whose lines have completely scrolled out of scrollback history.
    pub(crate) fn prune_evicted(&mut self, oldest_retained_abs_line: u64) {
        if self.blocks.is_empty() {
            return;
        }
        let mut drop_count = 0usize;
        for block in &self.blocks {
            if block.state == CommandBlockState::Running {
                break;
            }
            let block_end = block
                .end_abs_line
                .unwrap_or(block.command_start_abs_line)
                .max(block.prompt_start_abs_line);
            if block_end < oldest_retained_abs_line {
                drop_count += 1;
            } else {
                break;
            }
        }
        if drop_count > 0 {
            for evicted in self.blocks.drain(..drop_count) {
                if evicted.collapsed {
                    self.collapsed_count = self.collapsed_count.saturating_sub(1);
                }
            }
        }
    }

    /// Prunes blocks that lived entirely inside cleared scrollback history (`CSI 3 J`).
    pub(crate) fn prune_before(&mut self, min_abs_line: u64) {
        let mut drop_count = 0usize;
        for block in &self.blocks {
            let block_end = block
                .end_abs_line
                .unwrap_or(block.command_start_abs_line)
                .max(block.prompt_start_abs_line);
            if block_end < min_abs_line && block.state != CommandBlockState::Running {
                drop_count += 1;
            } else {
                break;
            }
        }
        if drop_count > 0 {
            for evicted in self.blocks.drain(..drop_count) {
                if evicted.collapsed {
                    self.collapsed_count = self.collapsed_count.saturating_sub(1);
                }
            }
        }
    }

    /// Returns `true` if any OSC 133 markers have been observed in this session.
    #[inline]
    pub(crate) fn has_osc133(&self) -> bool {
        !self.blocks.is_empty()
    }

    /// Returns `true` if the active `Prompting` block has received an OSC 133 `B` marker.
    #[inline]
    pub(crate) fn active_prompt_has_command_start(&self) -> bool {
        self.active_prompt_has_b
    }

    /// Invalidates stale OSC 133 `B` cursor coordinates after a primary-screen clear (`Ctrl+L` /
    /// `CSI 2 J`) so prompt detection seamlessly falls back to heuristic extraction until the next `B`.
    #[inline]
    pub(crate) fn invalidate_active_prompt_origin(&mut self) {
        if self.active_prompt_block().is_some() {
            self.active_prompt_has_b = false;
        }
    }

    /// Returns the currently active `Prompting` block (for exact IntelliSense prompt stripping).
    pub(crate) fn active_prompt_block(&self) -> Option<&CommandBlock> {
        self.blocks
            .last()
            .filter(|b| b.state == CommandBlockState::Prompting)
    }

    #[inline]
    fn alloc_block_id(&mut self) -> CommandBlockId {
        let id = CommandBlockId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn enforce_cap(&mut self) {
        if self.blocks.len() > MAX_COMMAND_BLOCKS {
            let excess = self.blocks.len() - MAX_COMMAND_BLOCKS;
            for evicted in self.blocks.drain(..excess) {
                if evicted.collapsed {
                    self.collapsed_count = self.collapsed_count.saturating_sub(1);
                }
            }
        }
    }
}

#[inline]
fn finish_end_line(
    output_start: Option<u64>,
    cmd_start: u64,
    cursor_abs_line: u64,
    cursor_col: u16,
) -> u64 {
    let min_line = output_start.unwrap_or(cmd_start);
    if cursor_col == 0 && cursor_abs_line > min_line {
        cursor_abs_line - 1
    } else {
        cursor_abs_line
    }
}

/// Formats a human-readable duration (`12ms`, `1.4s`, `2m 05s`) for collapsed summary rows.
pub(crate) fn format_duration_compact(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        let secs = ms / 1000;
        let mins = secs / 60;
        let rem = secs % 60;
        format!("{mins}m {rem:02}s")
    }
}

const MAX_HEURISTIC_PROMPT_CHARS: usize = 200;

/// Returns `true` if `prefix` resembles an interactive confirmation, password prompt,
/// prose sentence, or other non-shell line where IntelliSense must stay silent.
fn looks_like_interactive_or_non_shell_prefix(prefix: &str, allow_status_question: bool) -> bool {
    const PATTERNS: &[&str] = &[
        "[y/n]",
        "(y/n)",
        "(yes/no)",
        "[yes/no]",
        "yes/no/[fingerprint]",
        "(y/n/a)",
        "[y/n/q]",
        "[y/n/a]",
        "password:",
        "passphrase",
        "'s password",
        "verification code",
        "enter pin",
        "pin:",
        "passcode:",
        "otp:",
        "login:",
        "username:",
        "continue?",
        "proceed?",
        "overwrite?",
        "are you sure",
        "do you want to",
        "press any key",
        "press enter",
        ", ",
    ];
    let lower = prefix.to_ascii_lowercase();
    if PATTERNS.iter().any(|pat| lower.contains(pat)) {
        return true;
    }
    if !allow_status_question
        && lower.contains("? ")
        && !prefix.contains(['@', '/', '\\', '~', ':'])
    {
        return true;
    }
    false
}

#[inline]
fn has_windows_drive_start(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

/// Finds the byte offset of a Windows drive path (`X:\` or `X:/`) or UNC path (`\\`)
/// at the start of `s`, after whitespace, or after a non-ASCII glyph (e.g. Nerd Font icon).
fn find_windows_path_offset(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    for (idx, ch) in s.char_indices() {
        let valid_lead = idx == 0
            || s[..idx]
                .chars()
                .next_back()
                .is_some_and(|prev| prev.is_whitespace() || !prev.is_ascii());
        if !valid_lead {
            continue;
        }
        if ch.is_ascii_alphabetic()
            && idx + 2 < bytes.len()
            && bytes[idx + 1] == b':'
            && (bytes[idx + 2] == b'\\' || bytes[idx + 2] == b'/')
        {
            return Some(idx);
        }
        if ch == '\\' && idx + 1 < bytes.len() && bytes[idx + 1] == b'\\' {
            return Some(idx);
        }
    }
    None
}

#[inline]
fn is_nerd_font_icon(ch: char) -> bool {
    matches!(ch, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{ffffd}' | '\u{100000}'..='\u{10fffd}')
}

/// Strips an optional leading virtual-env tag such as `(.venv) `.
fn strip_leading_venv_tag(s: &str) -> &str {
    if let Some(after_open) = s.strip_prefix('(')
        && let Some(close_idx) = after_open.find(") ")
        && close_idx > 0
        && !after_open[..close_idx].contains('\n')
    {
        return &after_open[close_idx + 2..];
    }
    s
}

#[inline]
fn looks_like_prompt_segment(trimmed: &str) -> bool {
    trimmed.contains(['@', '/', '~', ':', ']', ')']) || !trimmed.contains(char::is_whitespace)
}

#[inline]
fn looks_like_root_prompt_segment(trimmed: &str) -> bool {
    trimmed.contains(['@', '/', '~', ':', ']', ')'])
        || trimmed.starts_with("root")
        || trimmed.starts_with("sh-")
        || trimmed.starts_with("bash-")
        || trimmed.starts_with("ash-")
}

fn is_valid_dollar_prompt(prefix: &str) -> bool {
    if prefix.chars().count() > MAX_HEURISTIC_PROMPT_CHARS
        || looks_like_interactive_or_non_shell_prefix(prefix, false)
    {
        return false;
    }
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return true;
    }
    if prefix.ends_with(' ') {
        looks_like_prompt_segment(trimmed)
    } else {
        !matches!(
            prefix.chars().last(),
            Some('\\' | '$' | '(' | '"' | '\'' | '?' | '=')
        )
    }
}

fn is_valid_hash_prompt(prefix: &str) -> bool {
    if prefix.chars().count() > MAX_HEURISTIC_PROMPT_CHARS
        || looks_like_interactive_or_non_shell_prefix(prefix, false)
        || prefix.ends_with('=')
    {
        return false;
    }
    let trimmed = prefix.trim();
    trimmed.is_empty() || looks_like_root_prompt_segment(trimmed)
}

fn is_valid_percent_prompt(prefix: &str) -> bool {
    if prefix.chars().count() > MAX_HEURISTIC_PROMPT_CHARS
        || looks_like_interactive_or_non_shell_prefix(prefix, false)
    {
        return false;
    }
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return true;
    }
    if matches!(trimmed.chars().last(), Some('0'..='9' | '.' | '%')) {
        return false;
    }
    if prefix.ends_with(' ') {
        looks_like_prompt_segment(trimmed)
    } else {
        true
    }
}

fn is_valid_gt_prompt(prefix: &str) -> bool {
    if prefix.chars().count() > MAX_HEURISTIC_PROMPT_CHARS
        || looks_like_interactive_or_non_shell_prefix(prefix, false)
    {
        return false;
    }
    if prefix.ends_with(['-', '=', '>', '[']) {
        return false;
    }
    let body = strip_leading_venv_tag(prefix).trim_start();
    if body.is_empty() {
        return false;
    }
    if body == "PS"
        || body.starts_with("PS ")
        || has_windows_drive_start(body)
        || body.starts_with("\\\\")
        || find_windows_path_offset(body).is_some()
    {
        return true;
    }
    let trimmed_end = body.trim_end();
    if trimmed_end.ends_with("╰─")
        || trimmed_end.ends_with("└─")
        || trimmed_end.ends_with('╰')
        || trimmed_end.ends_with('└')
    {
        return true;
    }
    !body.contains("://") && body.contains(['@', '/', '\\', '~'])
}

/// Strictly locates a recognized interactive shell prompt delimiter (fallback when OSC 133 B is
/// absent). Returns `(delimiter_start_byte, input_start_byte)` or `None` when the line does not
/// clearly start with a shell prompt.
pub(crate) fn find_heuristic_prompt_split(line: &str) -> Option<(usize, usize)> {
    if line.is_empty() {
        return None;
    }

    // Track the earliest valid shell prompt match as `(delimiter_start_byte, input_start_byte)`.
    let mut best: Option<(usize, usize)> = None;
    let mut record = |start: usize, after: usize| {
        if best.is_none_or(|(prev_start, _)| start < prev_start) {
            best = Some((start, after));
        }
    };

    for delim in ["❯ ", "λ ", "› ", "» ", "➔ ", "➤ ", "▶ ", "▸ ", "→ "] {
        if let Some(idx) = line.find(delim) {
            let prefix = &line[..idx];
            if prefix.chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
                && !looks_like_interactive_or_non_shell_prefix(prefix, true)
            {
                record(idx, idx + delim.len());
            }
        }
    }

    if let Some(idx) = line.find("➜ ") {
        let prefix = &line[..idx];
        if prefix.trim().is_empty() {
            let mut after = idx + "➜ ".len();
            let rest = &line[after..];
            // Oh-My-Zsh `robbyrussell` style: `➜  dir git:(main) ✗ cmd`
            if rest.starts_with(' ')
                && let Some(cross_idx) = rest.find("✗ ")
                && rest[..cross_idx].chars().count() <= 80
            {
                after += cross_idx + "✗ ".len();
            }
            record(idx, after);
        } else if prefix.chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
            && !looks_like_interactive_or_non_shell_prefix(prefix, true)
        {
            record(idx, idx + "➜ ".len());
        }
    }

    for (idx, _) in line.match_indices("$ ") {
        if is_valid_dollar_prompt(&line[..idx]) {
            record(idx, idx + 2);
            break;
        }
    }

    for (idx, _) in line.match_indices("# ") {
        if is_valid_hash_prompt(&line[..idx]) {
            record(idx, idx + 2);
            break;
        }
    }

    for (idx, _) in line.match_indices("% ") {
        if is_valid_percent_prompt(&line[..idx]) {
            record(idx, idx + 2);
            break;
        }
    }

    for (idx, _) in line.match_indices("> ") {
        if is_valid_gt_prompt(&line[..idx]) {
            record(idx, idx + 2);
            break;
        }
    }

    // Handle `cmd.exe` prompts without a trailing space, e.g. `C:\Users\dev>dir`
    // or `(.venv) C:\Users\dev>cargo test`.
    let body = strip_leading_venv_tag(line);
    let body_offset = line.len() - body.len();
    if has_windows_drive_start(body)
        && let Some(rel_gt) = body.find('>')
    {
        let prefix = &line[..body_offset + rel_gt];
        if prefix.chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
            && !looks_like_interactive_or_non_shell_prefix(prefix, false)
            && !prefix.ends_with(['-', '=', '>', '['])
        {
            let mut after = body_offset + rel_gt + 1;
            if line[after..].starts_with(' ') {
                after += 1;
            }
            record(body_offset + rel_gt, after);
        }
    }

    best
}

/// Extracts a best-effort local CWD hint directly from a shell prompt prefix (never inspecting
/// Pawsh's own `std::env::current_dir()`). Returns `None` for truncated paths containing `...`.
pub(crate) fn extract_cwd_hint_from_prompt_prefix(prefix: &str) -> Option<String> {
    let trimmed = strip_leading_venv_tag(prefix).trim();
    if trimmed.is_empty() {
        return None;
    }

    // Case A: Windows drive/UNC path (PowerShell, cmd.exe, icon-prefixed prompts).
    let win_body = trimmed.strip_prefix("PS ").map_or(trimmed, str::trim_start);
    if let Some(start) = find_windows_path_offset(win_body) {
        let mut path = &win_body[start..];
        for stop in [" (", " [", " on ", " git:"] {
            if let Some(pos) = path.find(stop) {
                path = &path[..pos];
            }
        }
        if let Some((icon_pos, _)) = path.char_indices().find(|&(_, ch)| is_nerd_font_icon(ch)) {
            path = &path[..icon_pos];
        }
        let cleaned = path.trim_end_matches(|c: char| c.is_whitespace() || c == '>');
        if !cleaned.is_empty() && !cleaned.contains("...") {
            return Some(cleaned.to_string());
        }
        return None;
    }

    // Case B: Unix `user@host:~/path` or `user@host:/path`.
    if let Some(colon_idx) = trimmed.rfind(':') {
        let after_colon = &trimmed[colon_idx + 1..];
        if after_colon.starts_with('~') || after_colon.starts_with('/') {
            let candidate = after_colon.split_whitespace().next().unwrap_or("");
            if !candidate.is_empty() && !candidate.contains("...") {
                return Some(candidate.to_string());
            }
            return None;
        }
    }

    // Case C: Standalone Unix path token (e.g. `user@mac ~ `, `~/GitHub/Pawsh `, `/var/log `).
    for tok in trimmed.split_whitespace().rev() {
        if tok.starts_with("git:") || tok.starts_with('(') || tok.ends_with(')') {
            continue;
        }
        let cleaned = tok.trim_end_matches(['$', '#', '%', '>', ':']);
        if (cleaned == "~" || cleaned.starts_with("~/") || cleaned.starts_with('/'))
            && !cleaned.contains("...")
        {
            return Some(cleaned.to_string());
        }
    }

    None
}
