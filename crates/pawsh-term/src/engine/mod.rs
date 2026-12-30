//! High-performance VT/ANSI terminal emulation engine wrapping `alacritty_terminal::Term`
//! and `vte::ansi::Processor`, decomposed into focused submodules:
//! - [`convert`]: single-pass 16B `CompactCell` + `RowFlags` + OSC 8 hyperlinks + streaming `FxHash64`
//! - [`snapshot`]: `Term::damage()` incremental `Arc<TerminalRow>` snapshot synchronization + DEC 2026 sync freeze
//! - [`input`]: VT/xterm, Kitty Keyboard Protocol (`CSI u`), and `modifyOtherKeys` wire encoding
//! - [`selection`]: viewport/scrollback character, word, line, and block selection
//! - [`vi_mode`]: complete Vi / Copy Mode keyboard navigation, search, visual selection, and yank
//! - [`hyperlinks`]: fast viewport/row OSC 8, bare URL, and local file path (`:line[:col]`) scanner
//! - [`hints`]: Quick Select / Hints viewport scanner with deterministic prefix-free home-row labels
//! - [`search`]: SIMD `memchr::memmem`/`aho_corasick`/`regex` chunked scrollback search
//! - [`minimap`]: strided `O(max_buckets <= 512)` scrollback minimap sampler
//! - [`osc133`]: zero-alloc streaming OSC 133/7/9/99/777 + CSI 16t scanner, exact `TermProxy`, and command blocks

mod click_cursor;
pub(crate) mod convert;
pub mod graphics;
pub mod hints;
pub mod hyperlinks;
mod input;
pub(crate) mod line_timestamps;
mod minimap;
mod osc133;
mod search;
mod selection;
mod snapshot;
pub mod vi_mode;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Column;
use alacritty_terminal::term::cell::Flags as AlacFlags;
use alacritty_terminal::term::color::COUNT as ALAC_COLOR_COUNT;
use alacritty_terminal::term::{ClipboardType, Config as TermConfig, Osc52, TermMode};
use alacritty_terminal::vte::ansi::{ClearMode, Handler, NamedColor, Processor, Rgb, Timeout};
use parking_lot::Mutex;
use pawsh_core::{
    AmbiguousWidth, CapturedPromptCommand, ClipboardLoadRequest, ClipboardTarget, CommandBlock,
    CommandBlockId, CommandBlockState, InlineImageData, KittyKeyboardFlags, ModifyOtherKeysMode,
    Osc133Marker, RgbColor, SessionId, TerminalInputEvent, TerminalModeFlags, TerminalNotification,
    TerminalProgress, TerminalRow, TerminalSize, TerminalSnapshot, ThemePalette,
    VisibleImagePlacement, resolve_xterm_256,
};

pub use click_cursor::{ClickCursorMove, MAX_CLICK_CURSOR_STEPS};
pub use graphics::{
    AnimationPlaybackState, DEFAULT_FRAME_GAP_MS, DecodedSixel, GraphicsError, ITerm2Dimension,
    ITerm2FileArgs, InlineGraphicsStore, KITTY_DIACRITICS, KITTY_TEMP_PATH_MARKER,
    MAX_ANIMATION_FRAMES_PER_IMAGE, ParsedPlaceholderCell, PlaceholderCellInput,
    UNICODE_PLACEHOLDER_CHAR, VirtualPlacement, decode_base64_bounded, decode_bmp, decode_png,
    decode_sixel, decompress_zlib_bounded, diacritic_to_index, index_to_diacritic,
    load_kitty_medium_payload, parse_iterm2_file_payload, parse_placeholder_cell,
};
pub use hints::{
    DEFAULT_HINT_ALPHABET, DEFAULT_MAX_HINTS, HintCategories, HintCategory, HintInputOutcome,
    HintMatch, HintScanConfig, HintSession, generate_hint_labels, scan_viewport_hints,
};
pub use hyperlinks::{
    DetectedLink, LinkTarget, link_at_cell, parse_file_path_target, scan_row_links,
    scan_viewport_links,
};
pub use input::{
    ExtraMouseModes, encode_input_with_extra_mouse_modes, encode_input_with_mouse_mode,
    encode_input_with_protocols, encode_key_event,
};
pub use minimap::MAX_MINIMAP_BUCKETS;
pub use osc133::{
    MAX_COMMAND_BLOCKS, PromptJumpOutcome, SelectOutputOutcome, char_display_width,
    is_ambiguous_wide_char, is_interactive_remote_command, is_interactive_subshell_command,
};
pub use search::{
    EXTRACT_SLICE_ROWS, MAX_SEARCH_MATCHES, SEARCH_PAGE_LINES, SearchIndex, TextPage,
    nearest_match_index,
};
pub use vi_mode::{ViKeyOutcome, ViModeState, ViMotionKind, ViSearchDirection, ViSelectionMode};

use crate::observers::{
    ObservedLine, ObservedRawOutput, ObserverHub, ObserverId, ObserverSubscription,
};

/// Saturating `usize` -> `u16` narrowing helper for terminal grid column/row coordinates.
#[inline]
pub(crate) fn usize_to_u16_sat(v: usize) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

/// Saturating `usize` -> `i32` narrowing helper for `alacritty_terminal::index::Line` arithmetic.
#[inline]
pub(crate) fn usize_to_i32_sat(v: usize) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

/// Default scrollback history capacity (10,000 lines).
pub const DEFAULT_SCROLLBACK_LINES: usize = 10_000;

/// Default safety timeout cap (`250 ms`) for DEC Mode 2026 synchronized output frames.
pub const DEFAULT_SYNC_UPDATE_TIMEOUT: Duration = Duration::from_millis(250);

/// Custom `vte::ansi::Timeout` handler enforcing a configurable DEC Mode 2026 safety timeout cap
/// (default `250 ms`) so stalled TUIs never freeze snapshot publication indefinitely.
pub(crate) struct PawshSyncTimeout {
    deadline: Option<Instant>,
    cap_us: AtomicU64,
}

impl Default for PawshSyncTimeout {
    fn default() -> Self {
        Self {
            deadline: None,
            cap_us: AtomicU64::new(
                u64::try_from(DEFAULT_SYNC_UPDATE_TIMEOUT.as_micros()).unwrap_or(u64::MAX),
            ),
        }
    }
}

impl PawshSyncTimeout {
    #[inline]
    pub(crate) fn set_cap(&self, timeout: Duration) {
        let us = u64::try_from(timeout.as_micros())
            .unwrap_or(u64::MAX)
            .max(1);
        self.cap_us.store(us, Ordering::Relaxed);
    }

    #[inline]
    pub(crate) fn cap(&self) -> Duration {
        Duration::from_micros(self.cap_us.load(Ordering::Relaxed))
    }

    #[inline]
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    #[inline]
    pub(crate) fn is_expired(&self, now: Instant) -> bool {
        self.deadline.is_some_and(|d| now >= d)
    }
}

impl Timeout for PawshSyncTimeout {
    #[inline]
    fn set_timeout(&mut self, _duration: Duration) {
        let cap = Duration::from_micros(self.cap_us.load(Ordering::Relaxed));
        self.deadline = Some(Instant::now() + cap);
    }

    #[inline]
    fn clear_timeout(&mut self) {
        self.deadline = None;
    }

    #[inline]
    fn pending_timeout(&self) -> bool {
        self.deadline.is_some()
    }
}

/// Active theme RGB color state consulted when answering OSC 4/10/11/12 color queries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TerminalColorState {
    fg: RgbColor,
    bg: RgbColor,
    cursor: RgbColor,
    ansi16: [RgbColor; 16],
}

impl Default for TerminalColorState {
    fn default() -> Self {
        Self::from_palette(&ThemePalette::core_default())
    }
}

impl TerminalColorState {
    fn from_palette(palette: &ThemePalette) -> Self {
        Self {
            fg: palette.colors.term_fg,
            bg: palette.colors.term_bg,
            cursor: palette.colors.cursor,
            ansi16: palette.ansi.as_array(),
        }
    }

    fn resolve_index(&self, index: usize) -> RgbColor {
        if let Ok(idx) = u8::try_from(index) {
            resolve_xterm_256(idx, &self.ansi16)
        } else if index == NamedColor::Foreground as usize
            || index == NamedColor::BrightForeground as usize
            || index == NamedColor::DimForeground as usize
        {
            self.fg
        } else if index == NamedColor::Background as usize {
            self.bg
        } else if index == NamedColor::Cursor as usize {
            self.cursor
        } else if index >= NamedColor::DimBlack as usize && index <= NamedColor::DimWhite as usize {
            let base = u8::try_from(index - NamedColor::DimBlack as usize).unwrap_or(0);
            resolve_xterm_256(base, &self.ansi16)
        } else {
            self.fg
        }
    }
}

/// Immutable snapshot of the active interactive shell prompt input and optional prompt-derived
/// CWD hint, published lock-freely via `ArcSwap` for zero-blocking IntelliSense reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptSnapshot {
    pub input: Arc<str>,
    pub line_after_cursor: Arc<str>,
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

type ColorFormatter = Arc<dyn Fn(Rgb) -> String + Sync + Send + 'static>;
type SizeFormatter = Arc<dyn Fn(WindowSize) -> String + Sync + Send + 'static>;
type ClipboardFormatter = Arc<dyn Fn(&str) -> String + Sync + Send + 'static>;

enum PendingPtyReply {
    Raw(Vec<u8>),
    Color(usize, ColorFormatter),
    TextAreaSize(SizeFormatter),
}

#[derive(Default)]
struct EngineEventBuffer {
    #[allow(
        clippy::option_option,
        reason = "tri-state: None = unchanged, Some(None) = title cleared, Some(Some(t)) = new title"
    )]
    pending_title: Option<Option<String>>,
    bell_count: u64,
    pty_replies: Vec<PendingPtyReply>,
    clipboard_store: Option<String>,
    clipboard_loads: Vec<(ClipboardType, ClipboardFormatter)>,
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

    #[inline]
    pub(crate) fn push_raw_reply(&self, bytes: Vec<u8>) {
        self.buffer
            .lock()
            .pty_replies
            .push(PendingPtyReply::Raw(bytes));
        self.has_events.store(true, Ordering::Release);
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
                self.buffer
                    .lock()
                    .pty_replies
                    .push(PendingPtyReply::Raw(text.into_bytes()));
                self.has_events.store(true, Ordering::Release);
            }
            TermEvent::ClipboardStore(_, text) => {
                self.buffer.lock().clipboard_store = Some(text);
                self.has_events.store(true, Ordering::Release);
            }
            TermEvent::ClipboardLoad(target, formatter) => {
                self.buffer.lock().clipboard_loads.push((target, formatter));
                self.has_events.store(true, Ordering::Release);
            }
            TermEvent::ColorRequest(index, formatter) => {
                self.buffer
                    .lock()
                    .pty_replies
                    .push(PendingPtyReply::Color(index, formatter));
                self.has_events.store(true, Ordering::Release);
            }
            TermEvent::TextAreaSizeRequest(formatter) => {
                self.buffer
                    .lock()
                    .pty_replies
                    .push(PendingPtyReply::TextAreaSize(formatter));
                self.has_events.store(true, Ordering::Release);
            }
            TermEvent::Wakeup
            | TermEvent::MouseCursorDirty
            | TermEvent::CursorBlinkingChange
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
    word_separators: String,
    ambiguous_width: AmbiguousWidth,
    extra_mouse_modes: ExtraMouseModes,
    pub(crate) term: Term<EngineEventProxy>,
    parser: Processor<PawshSyncTimeout>,
    event_proxy: EngineEventProxy,
    pub(crate) title: Option<Arc<str>>,
    title_dirty: bool,
    bell_pending: bool,
    bell_count: u64,
    pty_writes: Vec<Vec<u8>>,
    clipboard_store: Option<String>,
    clipboard_loads: Vec<ClipboardLoadRequest>,
    next_clipboard_load_id: u64,
    color_state: TerminalColorState,
    pub(crate) keyboard_protocol: osc133::KeyboardProtocolState,
    progress: TerminalProgress,
    progress_dirty: bool,
    notifications: Vec<TerminalNotification>,
    notification_assembler: osc133::NotificationAssembler,
    pub(crate) vi: vi_mode::ViController,
    pub(crate) observers: Arc<ObserverHub>,
    pub(crate) generation: u64,
    /// Monotonically bumped ONLY on grid content/layout mutations (NOT scroll/focus/selection),
    /// keeping `cached_minimap` hits O(1) while scrolling or dragging the minimap thumb.
    pub(crate) content_generation: u64,
    /// Monotonically bumped on reflow/reset/clear-scrollback/capacity changes to invalidate
    /// cached historical search pages cleanly without affecting normal output bursts.
    pub(crate) layout_epoch: u64,
    /// Lazily populated minimap cache keyed by `(content_generation, max_buckets, highlight_rev)`
    /// plus layout/column invariants for incremental bucket reuse — `None` unless queried.
    pub(crate) cached_minimap: Option<minimap::CachedMinimap>,

    // OSC 133 semantic command block + OSC 7 CWD + per-line output timestamp tracking
    osc_scanner: osc133::OscScanner,
    pub(crate) abs_tracker: osc133::AbsLineTracker,
    pub(crate) blocks: osc133::CommandBlockTracker,
    prompt_capture: osc133::PromptCommandCaptureState,
    pub(crate) line_timestamps: line_timestamps::LineTimestampStore,
    pre_alt_primary: Option<osc133::PreAltPrimaryState>,
    pub(crate) graphics: InlineGraphicsStore,

    // Incremental snapshot row cache state
    pub(crate) cached_rows: Vec<Arc<TerminalRow>>,
    pub(crate) last_display_offset: usize,
    pub(crate) last_history_size: usize,
    pub(crate) last_dims: (usize, usize),
    pub(crate) last_snapshot: Option<Arc<TerminalSnapshot>>,
    pub(crate) last_graphics_revision: u64,
    pub(crate) force_full_damage: bool,
    pub(crate) grid_mutated_since_snapshot: bool,
    pub(crate) last_was_collapsed: bool,
}

impl TerminalEngine {
    /// Creates a new terminal engine with the specified initial grid size and scrollback capacity.
    pub fn new(size: TerminalSize, scrollback_lines: usize) -> Self {
        Self::with_observers(size, scrollback_lines, Arc::new(ObserverHub::default()))
    }

    pub(crate) fn with_observers(
        size: TerminalSize,
        scrollback_lines: usize,
        observers: Arc<ObserverHub>,
    ) -> Self {
        let sanitized = sanitize_size(size);
        let dims = TermDimensions::from_terminal_size(sanitized);
        let event_proxy = EngineEventProxy::default();
        let default_word_separators = TermConfig::default().semantic_escape_chars;
        let config = TermConfig {
            scrolling_history: scrollback_lines,
            semantic_escape_chars: default_word_separators.clone(),
            kitty_keyboard: true,
            osc52: Osc52::CopyPaste,
            ..TermConfig::default()
        };
        let mut term = Term::new(config, &dims, event_proxy.clone());
        term.is_focused = true;

        Self {
            size: sanitized,
            scrollback_lines,
            word_separators: default_word_separators,
            ambiguous_width: AmbiguousWidth::Narrow,
            extra_mouse_modes: ExtraMouseModes::default(),
            term,
            parser: Processor::new(),
            event_proxy,
            title: None,
            title_dirty: false,
            bell_pending: false,
            bell_count: 0,
            pty_writes: Vec::new(),
            clipboard_store: None,
            clipboard_loads: Vec::new(),
            next_clipboard_load_id: 1,
            color_state: TerminalColorState::default(),
            keyboard_protocol: osc133::KeyboardProtocolState::default(),
            progress: TerminalProgress::HIDDEN,
            progress_dirty: false,
            notifications: Vec::new(),
            notification_assembler: osc133::NotificationAssembler::default(),
            vi: vi_mode::ViController::default(),
            observers,
            generation: 0,
            content_generation: 0,
            layout_epoch: 0,
            cached_minimap: None,
            osc_scanner: osc133::OscScanner::new(),
            abs_tracker: osc133::AbsLineTracker::new(dims.rows),
            blocks: osc133::CommandBlockTracker::new(),
            prompt_capture: osc133::PromptCommandCaptureState::default(),
            line_timestamps: line_timestamps::LineTimestampStore::new(),
            pre_alt_primary: None,
            graphics: InlineGraphicsStore::default(),
            cached_rows: Vec::with_capacity(dims.rows),
            last_display_offset: 0,
            last_history_size: 0,
            last_dims: (0, 0),
            last_snapshot: None,
            last_graphics_revision: 0,
            force_full_damage: true,
            grid_mutated_since_snapshot: true,
            last_was_collapsed: false,
        }
    }

    /// Creates a new terminal engine with [`DEFAULT_SCROLLBACK_LINES`] (10,000 lines).
    pub fn with_default_scrollback(size: TerminalSize) -> Self {
        Self::new(size, DEFAULT_SCROLLBACK_LINES)
    }

    /// Updates the [`SessionId`] stamped on non-blocking line/raw-output observer events.
    pub fn set_session_id(&self, session_id: SessionId) {
        self.observers.set_session_id(session_id);
    }

    /// Subscribes a non-blocking, bounded line observer (e.g. for trigger evaluation).
    pub fn subscribe_line_observer(&self, capacity: usize) -> ObserverSubscription<ObservedLine> {
        self.observers.subscribe_line(capacity)
    }

    /// Unsubscribes a previously registered line observer.
    pub fn unsubscribe_line_observer(&self, id: ObserverId) -> bool {
        self.observers.unsubscribe_line(id)
    }

    /// Subscribes a non-blocking, bounded raw-output observer (e.g. for asciinema recording).
    pub fn subscribe_raw_output_observer(
        &self,
        capacity: usize,
    ) -> ObserverSubscription<ObservedRawOutput> {
        self.observers.subscribe_raw_output(capacity)
    }

    /// Unsubscribes a previously registered raw-output observer.
    pub fn unsubscribe_raw_output_observer(&self, id: ObserverId) -> bool {
        self.observers.unsubscribe_raw_output(id)
    }

    /// Feeds raw VT/ANSI output bytes from a PTY or SSH stream into the terminal parser,
    /// recording per-line wall-clock Unix millisecond timestamps for primary-screen output.
    pub fn process_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.process_bytes_with_timestamp(bytes, pawsh_core::time::unix_epoch_ms());
    }

    /// Feeds raw VT/ANSI output bytes using an explicit Unix millisecond timestamp `now_ms`
    /// (computed once per chunk by [`Self::process_bytes`] or supplied deterministically by tests).
    pub fn process_bytes_with_timestamp(&mut self, bytes: &[u8], now_ms: u64) {
        if bytes.is_empty() {
            return;
        }

        // Safety flush if a prior synchronized update frame exceeded its timeout cap.
        // Gate `Instant::now()` behind the O(1) `Option::is_some()` active check.
        if self.is_sync_update_active() {
            let _ = self.flush_expired_sync_update(Instant::now());
        }

        // Non-blocking, bounded observer hook dispatch (~1 ns when no observers registered).
        self.observers
            .observe_bytes(bytes, self.size, self.abs_tracker.abs_line_zero);

        let mut saw_layout_reset = false;

        {
            let osc_scanner = &mut self.osc_scanner;
            let term = &mut self.term;
            let parser = &mut self.parser;
            let abs_tracker = &mut self.abs_tracker;
            let blocks = &mut self.blocks;
            let prompt_capture = &mut self.prompt_capture;
            let line_timestamps = &mut self.line_timestamps;
            let pre_alt_primary = &mut self.pre_alt_primary;
            let graphics = &mut self.graphics;
            let kbd = &mut self.keyboard_protocol;
            let extra_mouse = &mut self.extra_mouse_modes;
            let ambiguous_width = self.ambiguous_width;
            let event_proxy = &self.event_proxy;
            let progress = &mut self.progress;
            let progress_dirty = &mut self.progress_dirty;
            let notifications = &mut self.notifications;
            let notif_assembler = &mut self.notification_assembler;
            let size = self.size;

            let drain_proxy_side_effects =
                |before_alt: bool,
                 term: &Term<EngineEventProxy>,
                 abs_tracker: &mut osc133::AbsLineTracker,
                 graphics: &mut InlineGraphicsStore,
                 notif_assembler: &mut osc133::NotificationAssembler,
                 progress: &mut TerminalProgress,
                 progress_dirty: &mut bool,
                 saw_layout_reset: &mut bool| {
                    let after_alt = term.mode().contains(TermMode::ALT_SCREEN);
                    if before_alt != after_alt {
                        graphics.set_alt_screen(after_alt);
                    }
                    if abs_tracker.saw_reset {
                        abs_tracker.saw_reset = false;
                        *saw_layout_reset = true;
                        graphics.clear_all();
                        notif_assembler.clear();
                        if *progress != TerminalProgress::HIDDEN {
                            *progress = TerminalProgress::HIDDEN;
                            *progress_dirty = true;
                        }
                    }
                    if abs_tracker.saw_clear_saved {
                        abs_tracker.saw_clear_saved = false;
                        *saw_layout_reset = true;
                        let oldest =
                            abs_tracker.oldest_retained_abs_line(term.grid().history_size());
                        graphics.prune_before(oldest);
                    }
                    if abs_tracker.saw_clear_all {
                        abs_tracker.saw_clear_all = false;
                        *saw_layout_reset = true;
                        graphics.clear_viewport(abs_tracker.abs_line_zero, term.screen_lines());
                    }
                    if abs_tracker.saw_alt_clear_all {
                        abs_tracker.saw_alt_clear_all = false;
                        graphics.clear_viewport(abs_tracker.abs_line_zero, term.screen_lines());
                    }
                };

            let flush_sync_for_cursor_event =
                |term: &mut Term<EngineEventProxy>,
                 parser: &mut Processor<PawshSyncTimeout>,
                 abs_tracker: &mut osc133::AbsLineTracker,
                 blocks: &mut osc133::CommandBlockTracker,
                 prompt_capture: &mut osc133::PromptCommandCaptureState,
                 line_timestamps: &mut line_timestamps::LineTimestampStore,
                 pre_alt_primary: &mut Option<osc133::PreAltPrimaryState>,
                 graphics: &mut InlineGraphicsStore,
                 kbd: &mut osc133::KeyboardProtocolState,
                 extra_mouse: &mut ExtraMouseModes,
                 notif_assembler: &mut osc133::NotificationAssembler,
                 progress: &mut TerminalProgress,
                 progress_dirty: &mut bool,
                 saw_layout_reset: &mut bool|
                 -> Option<Option<Instant>> {
                    if !parser.sync_timeout().pending_timeout() {
                        return None;
                    }
                    let saved_deadline = parser.sync_timeout().deadline();
                    let before_alt = term.mode().contains(TermMode::ALT_SCREEN);
                    {
                        let mut proxy = osc133::TermProxy::new(
                            term,
                            abs_tracker,
                            blocks,
                            prompt_capture,
                            line_timestamps,
                            pre_alt_primary,
                            kbd,
                            event_proxy,
                            true,
                            extra_mouse,
                            ambiguous_width,
                            now_ms,
                        );
                        parser.stop_sync(&mut proxy);
                    }
                    drain_proxy_side_effects(
                        before_alt,
                        term,
                        abs_tracker,
                        graphics,
                        notif_assembler,
                        progress,
                        progress_dirty,
                        saw_layout_reset,
                    );
                    Some(saved_deadline)
                };

            let rearm_sync_after_cursor_event =
                |saved_deadline: Option<Option<Instant>>,
                 term: &mut Term<EngineEventProxy>,
                 parser: &mut Processor<PawshSyncTimeout>,
                 abs_tracker: &mut osc133::AbsLineTracker,
                 blocks: &mut osc133::CommandBlockTracker,
                 prompt_capture: &mut osc133::PromptCommandCaptureState,
                 line_timestamps: &mut line_timestamps::LineTimestampStore,
                 pre_alt_primary: &mut Option<osc133::PreAltPrimaryState>,
                 kbd: &mut osc133::KeyboardProtocolState,
                 extra_mouse: &mut ExtraMouseModes| {
                    let Some(deadline) = saved_deadline else {
                        return;
                    };
                    let orig_cap = parser.sync_timeout().cap();
                    if let Some(d) = deadline {
                        let remaining = d.saturating_duration_since(Instant::now());
                        parser.sync_timeout().set_cap(remaining);
                    }
                    let mut proxy = osc133::TermProxy::new(
                        term,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        kbd,
                        event_proxy,
                        false,
                        extra_mouse,
                        ambiguous_width,
                        now_ms,
                    );
                    parser.advance(&mut proxy, b"\x1b[?2026h");
                    parser.sync_timeout().set_cap(orig_cap);
                };

            let apply_graphics_outcome =
                |outcome: graphics::GraphicsCommandOutcome,
                 term: &mut Term<EngineEventProxy>,
                 abs_tracker: &mut osc133::AbsLineTracker,
                 blocks: &mut osc133::CommandBlockTracker,
                 prompt_capture: &mut osc133::PromptCommandCaptureState,
                 line_timestamps: &mut line_timestamps::LineTimestampStore,
                 pre_alt_primary: &mut Option<osc133::PreAltPrimaryState>,
                 kbd: &mut osc133::KeyboardProtocolState,
                 event_proxy: &EngineEventProxy,
                 sync_active: bool,
                 extra_mouse: &mut ExtraMouseModes,
                 ambiguous_width: AmbiguousWidth| {
                    if let Some(reply) = outcome.pty_reply {
                        event_proxy.push_raw_reply(reply);
                    }
                    if let Some(adv) = outcome.cursor_advance {
                        let mut proxy = osc133::TermProxy::new(
                            term,
                            abs_tracker,
                            blocks,
                            prompt_capture,
                            line_timestamps,
                            pre_alt_primary,
                            kbd,
                            event_proxy,
                            sync_active,
                            extra_mouse,
                            ambiguous_width,
                            now_ms,
                        );
                        for _ in 0..adv.linefeeds {
                            proxy.linefeed();
                        }
                        if let Some(target_col) = adv.target_col {
                            proxy.goto_col(target_col);
                        }
                    }
                };

            osc_scanner.scan(bytes, |chunk| match chunk {
                osc133::OscScanChunk::Passthrough(passthrough) => {
                    let before_alt = term.mode().contains(TermMode::ALT_SCREEN);
                    let sync_active = parser.sync_timeout().pending_timeout();
                    let mut proxy = osc133::TermProxy::new(
                        term,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        kbd,
                        event_proxy,
                        sync_active,
                        extra_mouse,
                        ambiguous_width,
                        now_ms,
                    );
                    parser.advance(&mut proxy, passthrough);
                    drain_proxy_side_effects(
                        before_alt,
                        term,
                        abs_tracker,
                        graphics,
                        notif_assembler,
                        progress,
                        progress_dirty,
                        &mut saw_layout_reset,
                    );
                }
                osc133::OscScanChunk::Csi16tCellSizeQuery => {
                    event_proxy.push_raw_reply(
                        format!("\x1b[6;{};{}t", size.cell_height_px, size.cell_width_px)
                            .into_bytes(),
                    );
                }
                osc133::OscScanChunk::KittyApc(payload) => {
                    let saved_sync = flush_sync_for_cursor_event(
                        term,
                        parser,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        graphics,
                        kbd,
                        extra_mouse,
                        notif_assembler,
                        progress,
                        progress_dirty,
                        &mut saw_layout_reset,
                    );
                    let ctx = build_placement_ctx(term, abs_tracker, size);
                    let outcome = graphics.handle_kitty_apc(payload, ctx);
                    apply_graphics_outcome(
                        outcome,
                        term,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        kbd,
                        event_proxy,
                        saved_sync.is_some(),
                        extra_mouse,
                        ambiguous_width,
                    );
                    rearm_sync_after_cursor_event(
                        saved_sync,
                        term,
                        parser,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        kbd,
                        extra_mouse,
                    );
                }
                osc133::OscScanChunk::SixelDcs { params, body } => {
                    let saved_sync = flush_sync_for_cursor_event(
                        term,
                        parser,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        graphics,
                        kbd,
                        extra_mouse,
                        notif_assembler,
                        progress,
                        progress_dirty,
                        &mut saw_layout_reset,
                    );
                    let ctx = build_placement_ctx(term, abs_tracker, size);
                    let outcome = graphics.handle_sixel_dcs(params, body, ctx);
                    apply_graphics_outcome(
                        outcome,
                        term,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        kbd,
                        event_proxy,
                        saved_sync.is_some(),
                        extra_mouse,
                        ambiguous_width,
                    );
                    rearm_sync_after_cursor_event(
                        saved_sync,
                        term,
                        parser,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        kbd,
                        extra_mouse,
                    );
                }
                osc133::OscScanChunk::ITerm2Osc1337(payload) => {
                    let saved_sync = flush_sync_for_cursor_event(
                        term,
                        parser,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        graphics,
                        kbd,
                        extra_mouse,
                        notif_assembler,
                        progress,
                        progress_dirty,
                        &mut saw_layout_reset,
                    );
                    let ctx = build_placement_ctx(term, abs_tracker, size);
                    let outcome = graphics.handle_iterm2_osc1337(payload, ctx);
                    apply_graphics_outcome(
                        outcome,
                        term,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        kbd,
                        event_proxy,
                        saved_sync.is_some(),
                        extra_mouse,
                        ambiguous_width,
                    );
                    rearm_sync_after_cursor_event(
                        saved_sync,
                        term,
                        parser,
                        abs_tracker,
                        blocks,
                        prompt_capture,
                        line_timestamps,
                        pre_alt_primary,
                        kbd,
                        extra_mouse,
                    );
                }
                osc133::OscScanChunk::Osc(kind, payload) => {
                    let Some(ev) = notif_assembler.parse_osc_payload(kind, payload) else {
                        return;
                    };
                    match ev {
                        osc133::ParsedOscEvent::Osc7Cwd(cwd) => {
                            blocks.update_cwd(&cwd);
                        }
                        osc133::ParsedOscEvent::Osc9Progress(next_progress) => {
                            if *progress != next_progress {
                                *progress = next_progress;
                                *progress_dirty = true;
                            }
                        }
                        osc133::ParsedOscEvent::Notification(notif) => {
                            notifications.push(notif);
                        }
                        osc133::ParsedOscEvent::Osc133 {
                            marker,
                            cmdline_hint,
                        } => {
                            // Flush any buffered DEC 2026 sync bytes preceding this OSC 133 marker
                            // so cursor coordinates, alt-screen state, and grid text are byte-exact,
                            // then re-arm sync with the original deadline to preserve tear-free freeze.
                            let saved_sync = flush_sync_for_cursor_event(
                                term,
                                parser,
                                abs_tracker,
                                blocks,
                                prompt_capture,
                                line_timestamps,
                                pre_alt_primary,
                                graphics,
                                kbd,
                                extra_mouse,
                                notif_assembler,
                                progress,
                                progress_dirty,
                                &mut saw_layout_reset,
                            );
                            if matches!(
                                marker,
                                Osc133Marker::CommandExecuted
                                    | Osc133Marker::CommandFinished { .. }
                            ) {
                                // Native OSC 133 is authoritative for this command; cancel any
                                // armed heuristic fallback capture to prevent double-recording.
                                prompt_capture.cancel();
                            }
                            if !term.mode().contains(TermMode::ALT_SCREEN) {
                                // A finished command or fresh prompt guarantees the previous command
                                // is no longer running; clear any stale OSC 9;4 indicator left behind
                                // by an interrupted or crashing process that omitted `OSC 9;4;0`.
                                if matches!(
                                    marker,
                                    Osc133Marker::CommandFinished { .. }
                                        | Osc133Marker::PromptStart
                                ) && *progress != TerminalProgress::HIDDEN
                                {
                                    *progress = TerminalProgress::HIDDEN;
                                    *progress_dirty = true;
                                }
                                let cursor = term.grid().cursor.point;
                                let cursor_abs_line = abs_tracker.line_to_abs(cursor.line);
                                let cursor_col = usize_to_u16_sat(cursor.column.0);
                                let active_has_b = blocks.active_prompt_has_command_start();
                                blocks.handle_marker(
                                    marker,
                                    cmdline_hint,
                                    cursor_abs_line,
                                    cursor_col,
                                    now_ms,
                                    |s_line, s_col, e_line, e_col| {
                                        extract_command_range_with_heuristic(
                                            term,
                                            abs_tracker,
                                            active_has_b,
                                            s_line,
                                            s_col,
                                            e_line,
                                            e_col,
                                        )
                                    },
                                    |s_line, s_col, e_line, e_col| {
                                        extract_logical_command_without_c(
                                            term,
                                            abs_tracker,
                                            line_timestamps,
                                            active_has_b,
                                            s_line,
                                            s_col,
                                            e_line,
                                            e_col,
                                        )
                                    },
                                );
                            }
                            rearm_sync_after_cursor_event(
                                saved_sync,
                                term,
                                parser,
                                abs_tracker,
                                blocks,
                                prompt_capture,
                                line_timestamps,
                                pre_alt_primary,
                                kbd,
                                extra_mouse,
                            );
                        }
                    }
                }
            });
        }

        if saw_layout_reset {
            self.layout_epoch = self.layout_epoch.saturating_add(1);
        }

        if !self.blocks.blocks().is_empty()
            || !self.line_timestamps.is_empty()
            || self.graphics.has_active_placements()
        {
            let history_size = self.term.grid().history_size();
            let oldest = self.abs_tracker.oldest_retained_abs_line(history_size);
            if !self.blocks.blocks().is_empty() {
                self.blocks.prune_evicted(oldest);
            }
            if !self.line_timestamps.is_empty() {
                self.line_timestamps.prune_before(oldest);
            }
            if history_size >= self.scrollback_lines && self.graphics.has_active_placements() {
                self.graphics.prune_scrollback(oldest);
            }
        }

        self.flush_events();
        if !self.is_sync_update_active() {
            self.mark_grid_mutated();
            self.bump_generation();
        }
    }

    /// Resizes the terminal grid and reflows/adjusts visible content.
    pub fn resize(&mut self, size: TerminalSize) {
        let sanitized = sanitize_size(size);
        let dims_changed = sanitized.cols != self.size.cols || sanitized.rows != self.size.rows;
        let px_changed = sanitized.cell_width_px != self.size.cell_width_px
            || sanitized.cell_height_px != self.size.cell_height_px;
        self.size = sanitized;
        if dims_changed {
            self.prompt_capture.cancel();
            let dims = TermDimensions::from_terminal_size(sanitized);
            let old_cols = self.term.columns();
            let old_rows = self.term.screen_lines();

            if self.term.mode().contains(TermMode::ALT_SCREEN) {
                if let Some(pre_alt) = self.pre_alt_primary.as_mut() {
                    pre_alt.resized = true;
                }
                self.term.resize(dims);
                self.abs_tracker.on_resize_viewport_only(dims.rows);
            } else {
                // Phase 1: Vertical resize (exact `from_history` / `required_scrolling` accounting,
                // accurate even when scrollback is at capacity and `hist_delta == 0`).
                if dims.rows != old_rows {
                    let old_hist = self.term.grid().history_size();
                    let old_cursor_line =
                        usize::try_from(self.term.grid().cursor.point.line.0).unwrap_or(0);
                    self.term.resize(TermDimensions {
                        cols: old_cols,
                        rows: dims.rows,
                    });
                    self.abs_tracker.on_vertical_resize(
                        old_rows,
                        dims.rows,
                        old_hist,
                        old_cursor_line,
                    );
                }

                // Phase 2: Horizontal resize with exact logical-line reflow remapping for all
                // retained OSC 133 command blocks and per-line output timestamps.
                if dims.cols != old_cols {
                    let grew_columns = dims.cols > old_cols;
                    let old_hist = self.term.grid().history_size();
                    let anchors = (!self.blocks.blocks().is_empty()
                        || !self.line_timestamps.is_empty())
                    .then(|| {
                        osc133::ReflowAnchorSet::capture(
                            self.term.grid(),
                            self.abs_tracker.abs_line_zero,
                            self.blocks.blocks(),
                            &self.line_timestamps,
                        )
                    });
                    self.term.resize(dims);
                    if let Some(anchors) = anchors {
                        anchors.apply_horizontal_reflow(
                            self.term.grid(),
                            &mut self.abs_tracker.abs_line_zero,
                            grew_columns,
                            &mut self.blocks,
                            &mut self.line_timestamps,
                        );
                    } else {
                        let new_hist = self.term.grid().history_size();
                        let hist_delta = i64::try_from(new_hist).unwrap_or(i64::MAX)
                            - i64::try_from(old_hist).unwrap_or(i64::MAX);
                        self.abs_tracker.abs_line_zero = self
                            .abs_tracker
                            .abs_line_zero
                            .saturating_add_signed(hist_delta)
                            .max(new_hist as u64);
                    }
                    self.abs_tracker.on_resize_viewport_only(dims.rows);
                }

                if !self.blocks.blocks().is_empty() || !self.line_timestamps.is_empty() {
                    let oldest = self
                        .abs_tracker
                        .oldest_retained_abs_line(self.term.grid().history_size());
                    self.blocks.prune_evicted(oldest);
                    self.line_timestamps.prune_before(oldest);
                }
            }

            if self.term.selection.is_none() {
                self.vi.clear_selection();
            }
            self.flush_events();
            self.layout_epoch = self.layout_epoch.saturating_add(1);
            self.force_full_damage = true;
            self.mark_grid_mutated();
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
            semantic_escape_chars: self.word_separators.clone(),
            kitty_keyboard: true,
            osc52: Osc52::CopyPaste,
            ..TermConfig::default()
        };
        self.term.set_options(config);
        let history_size = self.term.grid().history_size();
        let oldest = self.abs_tracker.oldest_retained_abs_line(history_size);
        self.blocks.prune_evicted(oldest);
        self.line_timestamps.prune_before(oldest);
        self.graphics.prune_scrollback(oldest);
        self.flush_events();
        self.layout_epoch = self.layout_epoch.saturating_add(1);
        self.force_full_damage = true;
        self.mark_grid_mutated();
        self.bump_generation();
    }

    /// Updates the semantic word separator characters used by double-click word selection
    /// and Vi word navigation.
    pub fn set_word_separators(&mut self, separators: &str) {
        if self.word_separators == separators {
            return;
        }
        self.word_separators = separators.to_string();
        let config = TermConfig {
            scrolling_history: self.scrollback_lines,
            semantic_escape_chars: self.word_separators.clone(),
            kitty_keyboard: true,
            osc52: Osc52::CopyPaste,
            ..TermConfig::default()
        };
        self.term.set_options(config);
    }

    /// Returns the currently active word separator character string.
    #[inline]
    pub fn word_separators(&self) -> &str {
        &self.word_separators
    }

    /// Updates Unicode East Asian Ambiguous character width handling (`narrow` = 1 col, `wide` = 2 cols).
    pub fn set_ambiguous_width(&mut self, width: AmbiguousWidth) {
        self.ambiguous_width = width;
    }

    /// Returns the currently configured Unicode East Asian Ambiguous width policy.
    #[inline]
    pub const fn ambiguous_width(&self) -> AmbiguousWidth {
        self.ambiguous_width
    }

    /// Returns `true` when DECSET 1016 (SGR-Pixel mouse reporting) is currently active.
    #[inline]
    pub const fn is_sgr_pixel_mouse(&self) -> bool {
        self.extra_mouse_modes.sgr_pixel
    }

    /// Returns `true` when DECSET 1015 (URXVT decimal mouse reporting) is currently active.
    #[inline]
    pub const fn is_urxvt_mouse(&self) -> bool {
        self.extra_mouse_modes.urxvt
    }

    /// Returns packed extra DEC mouse mode bits (`9`/`1015`/`1016`) for lock-free atomic mirroring.
    #[inline]
    pub(crate) const fn extra_mouse_modes_bits(&self) -> u8 {
        self.extra_mouse_modes.pack_u8()
    }

    /// Resets the terminal emulator state (equivalent to RIS).
    pub fn reset(&mut self) {
        let _ = self.force_flush_sync_update();
        self.term.reset_state();
        self.osc_scanner.reset();
        self.abs_tracker.on_reset(self.term.screen_lines());
        self.blocks.clear();
        self.prompt_capture.clear_all();
        self.line_timestamps.clear();
        self.pre_alt_primary = None;
        self.graphics.clear_all();
        self.keyboard_protocol.reset();
        self.extra_mouse_modes = ExtraMouseModes::default();
        self.notification_assembler.clear();
        self.vi.clear_all();
        self.observers.reset_line_buffer();
        if self.progress != TerminalProgress::HIDDEN {
            self.progress = TerminalProgress::HIDDEN;
            self.progress_dirty = true;
        }
        self.title = None;
        self.title_dirty = false;
        self.flush_events();
        self.layout_epoch = self.layout_epoch.saturating_add(1);
        self.force_full_damage = true;
        self.mark_grid_mutated();
        self.bump_generation();
    }

    /// Updates the active theme palette used to answer OSC 4/10/11/12 color queries.
    pub fn set_theme_palette(&mut self, palette: &ThemePalette) {
        self.color_state = TerminalColorState::from_palette(palette);
    }

    /// Updates the default foreground, background, and cursor RGB colors used to answer
    /// OSC 10/11/12 color queries.
    pub fn set_theme_colors(&mut self, fg: RgbColor, bg: RgbColor, cursor: RgbColor) {
        self.color_state.fg = fg;
        self.color_state.bg = bg;
        self.color_state.cursor = cursor;
    }

    /// Returns the active `(foreground, background, cursor)` RGB colors configured for OSC queries.
    pub const fn theme_colors(&self) -> (RgbColor, RgbColor, RgbColor) {
        (
            self.color_state.fg,
            self.color_state.bg,
            self.color_state.cursor,
        )
    }

    /// Updates the cell pixel dimensions used to answer CSI 14t and CSI 16t size queries.
    pub fn set_cell_pixel_size(&mut self, cell_width_px: u16, cell_height_px: u16) {
        if self.size.cell_width_px != cell_width_px || self.size.cell_height_px != cell_height_px {
            self.size.cell_width_px = cell_width_px;
            self.size.cell_height_px = cell_height_px;
            self.bump_generation();
        }
    }

    /// Returns the active Kitty Keyboard Protocol enhancement flags.
    #[inline]
    pub fn kitty_keyboard_flags(&self) -> KittyKeyboardFlags {
        self.keyboard_protocol.active_kitty_flags()
    }

    /// Returns the active xterm `modifyOtherKeys` mode.
    #[inline]
    pub fn modify_other_keys_mode(&self) -> ModifyOtherKeysMode {
        self.keyboard_protocol.modify_other_keys()
    }

    /// Packs `(kitty_flags, modify_other_keys)` for lock-free atomic mirroring in `SessionWorkerHandle`.
    #[inline]
    pub(crate) fn packed_protocol_state(&self) -> u16 {
        self.keyboard_protocol.pack_u16()
    }

    /// Unpacks a value produced by [`Self::packed_protocol_state`].
    #[inline]
    pub(crate) fn unpack_protocol_state(packed: u16) -> (KittyKeyboardFlags, ModifyOtherKeysMode) {
        osc133::KeyboardProtocolState::unpack_u16(packed)
    }

    /// Returns `true` when DEC Mode 2026 synchronized output (`BSU`..`ESU`) is currently holding a frame.
    #[inline]
    pub fn is_sync_update_active(&self) -> bool {
        self.parser.sync_timeout().pending_timeout()
    }

    /// Returns the safety deadline of the currently active DEC Mode 2026 synchronized update, if any.
    #[inline]
    pub fn sync_update_deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().deadline()
    }

    /// Overrides the DEC Mode 2026 synchronized update safety timeout cap (default `250 ms`).
    pub fn set_sync_update_timeout(&mut self, timeout: Duration) {
        self.parser.sync_timeout().set_cap(timeout);
    }

    /// Flushes any buffered DEC Mode 2026 synchronized output frame if `now` has reached its
    /// safety timeout deadline. Returns `true` if a stalled sync frame was flushed.
    pub fn flush_expired_sync_update(&mut self, now: Instant) -> bool {
        if !self.parser.sync_timeout().is_expired(now) {
            return false;
        }
        self.force_flush_sync_update()
    }

    /// Immediately terminates and applies any in-progress DEC Mode 2026 synchronized output buffer.
    pub fn force_flush_sync_update(&mut self) -> bool {
        if !self.is_sync_update_active() {
            return false;
        }
        {
            let before_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
            let now_ms = pawsh_core::time::unix_epoch_ms();
            let mut proxy = osc133::TermProxy::new(
                &mut self.term,
                &mut self.abs_tracker,
                &mut self.blocks,
                &mut self.prompt_capture,
                &mut self.line_timestamps,
                &mut self.pre_alt_primary,
                &mut self.keyboard_protocol,
                &self.event_proxy,
                true,
                &mut self.extra_mouse_modes,
                self.ambiguous_width,
                now_ms,
            );
            self.parser.stop_sync(&mut proxy);
            let after_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
            if before_alt != after_alt {
                self.graphics.set_alt_screen(after_alt);
            }
            if self.abs_tracker.saw_reset {
                self.abs_tracker.saw_reset = false;
                self.layout_epoch = self.layout_epoch.saturating_add(1);
                self.graphics.clear_all();
                self.notification_assembler.clear();
                if self.progress != TerminalProgress::HIDDEN {
                    self.progress = TerminalProgress::HIDDEN;
                    self.progress_dirty = true;
                }
            }
            if self.abs_tracker.saw_clear_saved {
                self.abs_tracker.saw_clear_saved = false;
                self.layout_epoch = self.layout_epoch.saturating_add(1);
                let oldest = self
                    .abs_tracker
                    .oldest_retained_abs_line(self.term.grid().history_size());
                self.graphics.prune_before(oldest);
            }
            if self.abs_tracker.saw_clear_all {
                self.abs_tracker.saw_clear_all = false;
                self.layout_epoch = self.layout_epoch.saturating_add(1);
                self.graphics
                    .clear_viewport(self.abs_tracker.abs_line_zero, self.term.screen_lines());
            }
            if self.abs_tracker.saw_alt_clear_all {
                self.abs_tracker.saw_alt_clear_all = false;
                self.graphics
                    .clear_viewport(self.abs_tracker.abs_line_zero, self.term.screen_lines());
            }
        }
        self.flush_events();
        self.mark_grid_mutated();
        self.bump_generation();
        true
    }

    /// Returns the latest OSC 9;4 progress bar state.
    #[inline]
    pub const fn progress(&self) -> TerminalProgress {
        self.progress
    }

    /// Clears any active OSC 9;4 progress indicator back to [`TerminalProgress::HIDDEN`].
    ///
    /// Returns `true` if a non-hidden progress indicator was cleared.
    pub fn clear_progress(&mut self) -> bool {
        let was_active = self.progress != TerminalProgress::HIDDEN;
        self.progress = TerminalProgress::HIDDEN;
        self.progress_dirty = false;
        was_active
    }

    /// Returns `Some(progress)` if the OSC 9;4 progress state changed since the last call.
    pub fn take_progress_change(&mut self) -> Option<TerminalProgress> {
        if self.progress_dirty {
            self.progress_dirty = false;
            Some(self.progress)
        } else {
            None
        }
    }

    /// Drains all pending OSC 9 / OSC 99 / OSC 777 desktop notifications.
    pub fn take_notifications(&mut self) -> Vec<TerminalNotification> {
        std::mem::take(&mut self.notifications)
    }

    /// Drains all pending OSC 52 clipboard read (`?`) requests awaiting app-layer policy enforcement.
    pub fn take_clipboard_loads(&mut self) -> Vec<ClipboardLoadRequest> {
        std::mem::take(&mut self.clipboard_loads)
    }

    /// Formats an approved OSC 52 clipboard read reply and queues it in pending PTY writes.
    pub fn respond_clipboard_load(
        &mut self,
        request: &ClipboardLoadRequest,
        clipboard_text: &str,
    ) -> Vec<u8> {
        let reply = request.format_response(clipboard_text);
        self.pty_writes.push(reply.clone());
        reply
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
    ///
    /// Always a no-op while in the alternate screen buffer (`ALT_SCREEN` has no scrollback).
    pub fn scroll_lines(&mut self, delta: i32) {
        if delta == 0 || self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let grid = self.term.grid();
        let history = usize_to_i32_sat(grid.history_size());
        let current = usize_to_i32_sat(grid.display_offset());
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

    /// Scrolls up one full viewport page into scrollback history (no-op in alternate screen).
    pub fn scroll_page_up(&mut self) {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let before = self.term.grid().display_offset();
        self.term.scroll_display(Scroll::PageUp);
        self.flush_events();
        if self.term.grid().display_offset() != before {
            self.bump_generation();
        }
    }

    /// Scrolls down one full viewport page toward the live bottom (no-op in alternate screen).
    pub fn scroll_page_down(&mut self) {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let before = self.term.grid().display_offset();
        self.term.scroll_display(Scroll::PageDown);
        self.flush_events();
        if self.term.grid().display_offset() != before {
            self.bump_generation();
        }
    }

    /// Scrolls to the very top of retained scrollback history (no-op in alternate screen).
    pub fn scroll_to_top(&mut self) {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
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
        self.line_timestamps
            .prune_before(self.abs_tracker.abs_line_zero);
        self.graphics.prune_before(self.abs_tracker.abs_line_zero);
        self.flush_events();
        if had_history {
            self.layout_epoch = self.layout_epoch.saturating_add(1);
            self.force_full_damage = true;
            self.mark_grid_mutated();
            self.bump_generation();
        }
    }

    /// Returns all currently tracked OSC 133 command blocks in ascending chronological order.
    pub fn command_blocks(&self) -> &[CommandBlock] {
        self.blocks.blocks()
    }

    /// Returns `true` when OSC 133 command block `id`'s raw input began with ASCII space `' '`.
    pub fn block_started_with_space(&self, id: CommandBlockId) -> bool {
        self.blocks.block_started_with_space(id)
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

    /// Returns `true` if one or more OSC 133 command blocks are currently collapsed.
    #[inline]
    pub(crate) fn has_collapsed_blocks(&self) -> bool {
        self.blocks.collapsed_count() > 0
    }

    /// Toggles the collapsed state of the specified command block, returning `true` if updated.
    pub fn toggle_block_collapsed(&mut self, id: CommandBlockId) -> bool {
        if self.blocks.toggle_collapsed(id) {
            self.force_full_damage = true;
            self.mark_grid_mutated();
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
            self.mark_grid_mutated();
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
        let cur_col = usize_to_u16_sat(cursor.column.0);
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

    /// Returns cached OSC 133 prompt mark coordinates and exit statuses for this session.
    pub fn prompt_marks(&mut self) -> Arc<[pawsh_core::PromptMark]> {
        if self.term.mode().contains(TermMode::ALT_SCREEN) || !self.blocks.has_osc133() {
            pawsh_core::empty_prompt_marks()
        } else {
            self.blocks.prompt_marks_arc()
        }
    }

    /// Jumps the scrollback viewport up to the previous retained OSC 133 prompt mark
    /// strictly above the current viewport top row.
    pub fn jump_to_prev_prompt(&mut self) -> PromptJumpOutcome {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return PromptJumpOutcome::NoMarks;
        }
        let history = self.term.grid().history_size();
        let current_offset = self.term.grid().display_offset().min(history);
        let abs_line_zero = self.abs_tracker.abs_line_zero;
        let current_abs_top = abs_line_zero.saturating_sub(current_offset as u64);
        let oldest_retained = self.abs_tracker.oldest_retained_abs_line(history);

        if !self.blocks.has_retained_prompts(oldest_retained) {
            return PromptJumpOutcome::NoMarks;
        }

        let Some((block_id, target_abs)) = self
            .blocks
            .prev_prompt_target(current_abs_top, oldest_retained)
        else {
            return PromptJumpOutcome::AtFirstPrompt;
        };

        let target_offset = usize::try_from(abs_line_zero.saturating_sub(target_abs))
            .unwrap_or(usize::MAX)
            .min(history);
        if self.set_display_offset(target_offset) {
            PromptJumpOutcome::Jumped {
                abs_line: target_abs,
                block_id,
            }
        } else {
            PromptJumpOutcome::AtFirstPrompt
        }
    }

    /// Jumps the scrollback viewport down to the next retained OSC 133 prompt mark
    /// strictly below the current viewport top row, or back to live bottom when scrolled up.
    pub fn jump_to_next_prompt(&mut self) -> PromptJumpOutcome {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return PromptJumpOutcome::NoMarks;
        }
        let history = self.term.grid().history_size();
        let current_offset = self.term.grid().display_offset().min(history);
        let abs_line_zero = self.abs_tracker.abs_line_zero;
        let current_abs_top = abs_line_zero.saturating_sub(current_offset as u64);
        let oldest_retained = self.abs_tracker.oldest_retained_abs_line(history);

        if !self.blocks.has_retained_prompts(oldest_retained) {
            return PromptJumpOutcome::NoMarks;
        }
        if current_offset == 0 {
            return PromptJumpOutcome::AtLastPrompt;
        }

        if let Some((block_id, target_abs)) = self
            .blocks
            .next_prompt_target(current_abs_top, oldest_retained)
        {
            let target_offset = usize::try_from(abs_line_zero.saturating_sub(target_abs))
                .unwrap_or(usize::MAX)
                .min(history);
            if self.set_display_offset(target_offset) {
                return PromptJumpOutcome::Jumped {
                    abs_line: target_abs,
                    block_id,
                };
            }
            return PromptJumpOutcome::AtLastPrompt;
        }

        if self.set_display_offset(0) {
            PromptJumpOutcome::JumpedToBottom
        } else {
            PromptJumpOutcome::AtLastPrompt
        }
    }

    /// Returns `(block_id, output_text)` for the most recently completed (`Finished`) OSC 133
    /// command block, or `None` if no completed command block exists.
    ///
    /// When the last completed command produced zero output lines (or its output scrolled out of
    /// history), returns `Some((block_id, String::new()))` so callers distinguish empty output
    /// from the absence of OSC 133 marks.
    pub fn last_completed_output(&self) -> Option<(CommandBlockId, String)> {
        let block = self.blocks.last_completed_block()?;
        let id = block.id;
        let text = self.extract_block_output(id).unwrap_or_default();
        Some((id, text))
    }

    /// Returns `(block_id, command_text)` for the most recently executed (`Running` or `Finished`)
    /// OSC 133 command block with non-empty command text (`B..C` or `cmdline` hint).
    pub fn last_executed_command(&self) -> Option<(CommandBlockId, String)> {
        let block = self.blocks.last_executed_block()?;
        Some((block.id, block.command_text.clone()))
    }

    /// Returns `Some(new_cwd)` if the OSC 7 CWD changed since the last call.
    pub fn take_cwd_change(&mut self) -> Option<String> {
        self.blocks.take_cwd_change()
    }

    /// Drains all pending `(CommandBlockId, Osc133Marker)` lifecycle transitions since the last call.
    pub fn take_block_events(&mut self) -> Vec<(CommandBlockId, Osc133Marker)> {
        self.blocks.take_events()
    }

    /// Arms echo-verified command capture for an interactive `Enter` submitted on a session
    /// without OSC 133 shell integration (or inside an interactive nested subshell such as
    /// `sudo -i` / `docker exec` running inside a remote OSC 133 session).
    ///
    /// Returns `true` ONLY when the terminal is currently positioned on a recognized interactive
    /// shell prompt on the primary screen (never in alt-screen, mouse mode, hidden cursor, or on
    /// password/confirmation/REPL prompts). The actual command text is extracted strictly from
    /// echoed terminal grid cells when the PTY commits the line, making no-echo secret capture
    /// impossible.
    pub fn arm_prompt_command_capture(&mut self, input_started_with_space: bool) -> bool {
        let mode = *self.term.mode();
        if mode.contains(TermMode::ALT_SCREEN)
            || !mode.contains(TermMode::SHOW_CURSOR)
            || mode.intersects(
                TermMode::MOUSE_REPORT_CLICK | TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
            )
        {
            self.prompt_capture.cancel();
            return false;
        }

        // When OSC 133 is active on the outer shell, defer to OSC 133 unless an interactive
        // nested subshell (`sudo -i`, `docker exec`, `su`, `bash`, etc.) owns the inner prompt.
        if self.blocks.has_osc133() {
            let in_nested_subshell = self.blocks.active_prompt_block().is_none()
                && self
                    .running_command()
                    .is_some_and(is_interactive_subshell_command);
            if !in_nested_subshell {
                self.prompt_capture.cancel();
                return false;
            }
        }

        let cursor = self.term.grid().cursor.point;
        let cur_abs = self.abs_tracker.line_to_abs(cursor.line);
        let cur_col = usize_to_u16_sat(cursor.column.0);

        let mut prompt_start_abs = cur_abs;
        let min_walk = cur_abs.saturating_sub(16);
        while prompt_start_abs > min_walk
            && is_soft_wrapped_continuation(
                &self.term,
                &self.abs_tracker,
                prompt_start_abs - 1,
                prompt_start_abs,
            )
        {
            prompt_start_abs -= 1;
        }

        let before_cursor = extract_grid_range_text(
            &self.term,
            &self.abs_tracker,
            prompt_start_abs,
            0,
            cur_abs,
            cur_col,
            false,
        );
        let after_cursor =
            extract_line_after_cursor(&self.term, &self.abs_tracker, cur_abs, cur_col);
        let mut combined = String::with_capacity(before_cursor.len() + after_cursor.len());
        combined.push_str(&before_cursor);
        combined.push_str(&after_cursor);

        let Some((delim, _)) = osc133::find_heuristic_prompt_split(&combined) else {
            self.prompt_capture.cancel();
            return false;
        };

        let prefix = &combined[..delim];
        let mut cwd_hint = osc133::extract_cwd_hint_from_prompt_prefix(prefix);
        if cwd_hint.is_none()
            && prompt_start_abs > 0
            && !is_soft_wrapped_continuation(
                &self.term,
                &self.abs_tracker,
                prompt_start_abs - 1,
                prompt_start_abs,
            )
        {
            let cols = usize_to_u16_sat(self.term.grid().columns());
            let prev = extract_grid_range_text(
                &self.term,
                &self.abs_tracker,
                prompt_start_abs - 1,
                0,
                prompt_start_abs - 1,
                cols,
                true,
            );
            if osc133::looks_like_multiline_prompt_header(&prev, prefix) {
                cwd_hint = osc133::extract_cwd_hint_from_prompt_prefix(&prev);
            }
        }

        self.prompt_capture
            .arm(prompt_start_abs, cwd_hint, input_started_with_space);
        true
    }

    /// Cancels any armed non-OSC-133 prompt command capture (e.g. on `Ctrl+C`, `Ctrl+U`, `Ctrl+D`).
    pub fn cancel_prompt_command_capture(&mut self) {
        self.prompt_capture.cancel();
    }

    /// Drains all echo-verified non-OSC-133 prompt commands captured since the last call.
    pub fn take_captured_prompt_commands(&mut self) -> Vec<CapturedPromptCommand> {
        self.prompt_capture.take_captured()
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
        let cur_col = usize_to_u16_sat(cursor.column.0);
        let need_cwd_hint = self.blocks.cwd().is_none();

        let extract_multiline_cwd_hint = |line_abs: u64, cur_prefix: &str| -> Option<Arc<str>> {
            if line_abs == 0
                || is_soft_wrapped_continuation(
                    &self.term,
                    &self.abs_tracker,
                    line_abs - 1,
                    line_abs,
                )
            {
                return None;
            }
            let cols = usize_to_u16_sat(self.term.grid().columns());
            let prev = extract_grid_range_text(
                &self.term,
                &self.abs_tracker,
                line_abs - 1,
                0,
                line_abs - 1,
                cols,
                true,
            );
            if !osc133::looks_like_multiline_prompt_header(&prev, cur_prefix) {
                return None;
            }
            osc133::extract_cwd_hint_from_prompt_prefix(&prev).map(Arc::from)
        };

        let extract_heuristic = |force_cwd_hint: bool| -> Option<PromptSnapshot> {
            // Walk backward across bounded soft-wrapped (`WRAPLINE`) continuation rows so
            // multi-row commands still locate the prompt prefix even when OSC 133 is absent.
            let mut prompt_start_abs = cur_abs;
            let min_walk = cur_abs.saturating_sub(16);
            while prompt_start_abs > min_walk
                && is_soft_wrapped_continuation(
                    &self.term,
                    &self.abs_tracker,
                    prompt_start_abs - 1,
                    prompt_start_abs,
                )
            {
                prompt_start_abs -= 1;
            }
            let raw = extract_grid_range_text(
                &self.term,
                &self.abs_tracker,
                prompt_start_abs,
                0,
                cur_abs,
                cur_col,
                false,
            );
            let (delim, after) = osc133::find_heuristic_prompt_split(&raw)?;
            // Without OSC 133, always refresh the prompt-derived CWD hint even if an outer shell
            // emitted OSC 7 earlier so nested subshells/ssh/wsl never freeze on a stale CWD.
            let want_cwd = need_cwd_hint || force_cwd_hint || !self.blocks.has_osc133();
            let prefix = &raw[..delim];
            let cwd_hint = if want_cwd {
                osc133::extract_cwd_hint_from_prompt_prefix(prefix)
                    .map(Arc::from)
                    .or_else(|| extract_multiline_cwd_hint(prompt_start_abs, prefix))
            } else {
                None
            };
            let line_after_cursor =
                extract_line_after_cursor(&self.term, &self.abs_tracker, cur_abs, cur_col);
            Some(PromptSnapshot {
                input: Arc::from(&raw[after..]),
                line_after_cursor,
                cwd_hint,
            })
        };

        if self.blocks.has_osc133() {
            let Some(prompt_block) = self.blocks.active_prompt_block() else {
                // Inside an interactive remote session or nested subshell (e.g. `ssh`, `sudo -i`,
                // `docker exec`, `wsl`) launched from an OSC 133 shell, the outer block stays
                // `Running` while the inner shell prints its own prompt without OSC 133 markers.
                if self
                    .running_command()
                    .is_some_and(is_interactive_subshell_command)
                {
                    return extract_heuristic(true);
                }
                return None;
            };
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
                    let cwd_hint = if need_cwd_hint {
                        let prefix = if start_col > 0 {
                            extract_grid_range_text(
                                &self.term,
                                &self.abs_tracker,
                                start_abs,
                                0,
                                start_abs,
                                start_col,
                                false,
                            )
                        } else {
                            String::new()
                        };
                        osc133::extract_cwd_hint_from_prompt_prefix(&prefix)
                            .map(Arc::from)
                            .or_else(|| extract_multiline_cwd_hint(start_abs, &prefix))
                    } else {
                        None
                    };
                    let line_after_cursor =
                        extract_line_after_cursor(&self.term, &self.abs_tracker, cur_abs, cur_col);
                    return Some(PromptSnapshot {
                        input: Arc::from(input),
                        line_after_cursor,
                        cwd_hint,
                    });
                }
                // Recover cleanly after `Ctrl+L` or terminal resize moving the cursor above or
                // before the recorded OSC 133 `B` origin, while still rejecting hard `\r\n` lines.
                if cur_abs < start_abs || (cur_abs == start_abs && cur_col < start_col) {
                    return extract_heuristic(false);
                }
                return None;
            }
            return extract_heuristic(false);
        }

        extract_heuristic(false)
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

    /// Encodes a structured [`TerminalInputEvent`] into VT/xterm/Kitty/`modifyOtherKeys` wire bytes
    /// for the active terminal modes (including DECSET 9/1015/1016 mouse reporting modes).
    pub fn encode_input(&self, event: &TerminalInputEvent) -> Vec<u8> {
        encode_input_with_extra_mouse_modes(
            event,
            *self.term.mode(),
            self.kitty_keyboard_flags(),
            self.modify_other_keys_mode(),
            self.extra_mouse_modes,
        )
    }

    /// Returns the active window/tab title set via OSC 0/2, if any.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Returns `Some(new_title)` if the OSC title changed since the last call.
    #[allow(
        clippy::option_option,
        reason = "tri-state: None = unchanged, Some(None) = title cleared, Some(Some(t)) = new title"
    )]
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

    /// Returns active DEC/xterm/Kitty/sync/inline-graphics terminal mode flags.
    pub fn mode_flags(&self) -> TerminalModeFlags {
        let mut flags = convert::convert_mode_with_protocols(
            *self.term.mode(),
            self.kitty_keyboard_flags(),
            self.modify_other_keys_mode(),
            self.is_sync_update_active(),
        );
        if self.extra_mouse_modes.sgr_pixel {
            flags.insert(TerminalModeFlags::SGR_PIXEL_MOUSE);
        }
        if self.graphics.has_active_placements() {
            flags.insert(TerminalModeFlags::HAS_INLINE_GRAPHICS);
        }
        flags
    }

    /// Returns `true` when the active screen currently retains one or more inline image placements.
    #[inline]
    pub fn has_inline_images(&self) -> bool {
        self.graphics.has_active_placements()
    }

    /// Computes all viewport-visible inline image placements (Kitty, Sixel, iTerm2, including
    /// Kitty `U=1` Unicode placeholders) for the current scrollback `display_offset`, sorted by
    /// ascending `(z_index, placement_id)`.
    pub fn visible_placements(&self) -> Vec<VisibleImagePlacement> {
        if !self.graphics.has_active_placements() {
            return Vec::new();
        }
        let grid = self.term.grid();
        let history_size = grid.history_size();
        let display_offset = grid.display_offset().min(history_size);
        let abs_top_line = self
            .abs_tracker
            .abs_line_zero
            .saturating_sub(display_offset as u64);
        let screen_rows = grid.screen_lines();
        if !self.graphics.has_virtual_placements() {
            return self.graphics.visible_placements(abs_top_line, screen_rows);
        }
        let screen_cols = grid.columns();
        let offset_i32 = usize_to_i32_sat(display_offset);
        self.graphics.visible_placements_with_grid(
            abs_top_line,
            screen_rows,
            screen_cols,
            |vp_row, vp_col| {
                let line = alacritty_terminal::index::Line(usize_to_i32_sat(vp_row) - offset_i32);
                let cell = &grid[line][Column(vp_col)];
                PlaceholderCellInput {
                    ch: cell.c,
                    zerowidth: cell.zerowidth(),
                    fg_id_low24: graphics::ansi_color_to_kitty_id(cell.fg),
                    underline_id: cell
                        .underline_color()
                        .and_then(graphics::ansi_color_to_kitty_id),
                }
            },
        )
    }

    /// Returns viewport-visible inline image placements as a shared `Arc` slice (zero allocations
    /// when empty).
    pub fn visible_images(&self) -> Arc<[VisibleImagePlacement]> {
        if !self.graphics.has_active_placements() {
            return pawsh_core::empty_visible_images();
        }
        let list = self.visible_placements();
        if list.is_empty() {
            pawsh_core::empty_visible_images()
        } else {
            Arc::from(list)
        }
    }

    /// Returns the earliest deadline when an actively placed Kitty animation needs its next
    /// frame swap, or `None` when no animation is playing (zero idle wakeups).
    #[inline]
    pub fn next_animation_deadline(&self) -> Option<Instant> {
        self.graphics.next_animation_deadline()
    }

    /// Advances any due Kitty graphics animations at `now`, returning `true` when any visible
    /// frame changed.
    pub fn advance_animations(&mut self, now: Instant) -> bool {
        if self.graphics.advance_animations(now) {
            self.bump_generation();
            true
        } else {
            false
        }
    }

    /// Looks up a decoded inline image stored in this session by its image ID.
    pub fn inline_image(&self, image_id: u32) -> Option<Arc<InlineImageData>> {
        self.graphics.get_image(image_id)
    }

    /// Total decoded RGBA8 bytes currently retained in this session's inline graphics LRU cache.
    #[inline]
    pub const fn inline_graphics_bytes(&self) -> usize {
        self.graphics.used_bytes()
    }

    /// Configured maximum byte budget for this session's inline graphics LRU cache.
    #[inline]
    pub const fn inline_graphics_budget(&self) -> usize {
        self.graphics.max_bytes()
    }

    /// Updates this session's inline graphics memory budget (evicting LRU images if needed).
    pub fn set_inline_graphics_budget(&mut self, max_bytes: usize) {
        let prev_rev = self.graphics.revision();
        self.graphics.set_max_bytes(max_bytes);
        if self.graphics.revision() != prev_rev {
            self.bump_generation();
        }
    }

    /// Clears all stored inline images and placements in this session.
    pub fn clear_inline_graphics(&mut self) {
        let prev_rev = self.graphics.revision();
        self.graphics.clear_all();
        if self.graphics.revision() != prev_rev {
            self.bump_generation();
        }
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

    /// Monotonically increasing counter incremented only on grid content or layout mutations
    /// (unchanged by viewport scrolling, focus, or selection changes).
    #[inline]
    pub fn content_generation(&self) -> u64 {
        self.content_generation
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
        if let Some(clip) = events.clipboard_store {
            self.clipboard_store = Some(clip);
        }
        for reply in events.pty_replies {
            match reply {
                PendingPtyReply::Raw(bytes) => self.pty_writes.push(bytes),
                PendingPtyReply::Color(index, formatter) => {
                    let override_rgb = (index < ALAC_COLOR_COUNT)
                        .then(|| self.term.colors()[index])
                        .flatten();
                    let rgb = override_rgb.unwrap_or_else(|| {
                        let c = self.color_state.resolve_index(index);
                        Rgb {
                            r: c.r,
                            g: c.g,
                            b: c.b,
                        }
                    });
                    self.pty_writes.push(formatter(rgb).into_bytes());
                }
                PendingPtyReply::TextAreaSize(formatter) => {
                    let win_size = WindowSize {
                        num_lines: self.size.rows,
                        num_cols: self.size.cols,
                        cell_width: self.size.cell_width_px,
                        cell_height: self.size.cell_height_px,
                    };
                    self.pty_writes.push(formatter(win_size).into_bytes());
                }
            }
        }
        for (clip_type, formatter) in events.clipboard_loads {
            let id = self.next_clipboard_load_id;
            self.next_clipboard_load_id = self.next_clipboard_load_id.saturating_add(1);
            let target = match clip_type {
                ClipboardType::Clipboard => ClipboardTarget::Clipboard,
                ClipboardType::Selection => ClipboardTarget::Selection,
            };
            self.clipboard_loads
                .push(ClipboardLoadRequest::new(id, target, formatter));
        }
    }

    #[inline]
    pub(crate) fn mark_grid_mutated(&mut self) {
        self.grid_mutated_since_snapshot = true;
        self.content_generation = self.content_generation.saturating_add(1);
    }

    #[inline]
    pub(crate) fn bump_generation(&mut self) {
        self.generation = self.generation.saturating_add(1);
    }
}

fn build_placement_ctx(
    term: &Term<EngineEventProxy>,
    abs_tracker: &osc133::AbsLineTracker,
    size: TerminalSize,
) -> graphics::PlacementContext {
    let grid = term.grid();
    let cursor = grid.cursor.point;
    graphics::PlacementContext {
        cursor_abs_line: abs_tracker.line_to_abs(cursor.line),
        cursor_col: cursor.column.0,
        abs_line_zero: abs_tracker.abs_line_zero,
        screen_cols: grid.columns(),
        screen_rows: grid.screen_lines(),
        cell_width_px: size.cell_width_px,
        cell_height_px: size.cell_height_px,
        in_alt_screen: term.mode().contains(TermMode::ALT_SCREEN),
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
    let min_line = -usize_to_i32_sat(grid.history_size());
    let max_line = usize_to_i32_sat(grid.screen_lines()) - 1;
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

/// Extracts command-line text following the cursor across the current row and any bounded
/// soft-wrapped (`WRAPLINE`) continuation rows, trimming trailing blank grid cells while
/// preserving intentional leading whitespace right after the cursor and ignoring right-aligned
/// RPROMPT text separated from the cursor by a wide blank gap.
fn extract_line_after_cursor(
    term: &Term<EngineEventProxy>,
    abs_tracker: &osc133::AbsLineTracker,
    cur_abs: u64,
    cur_col: u16,
) -> Arc<str> {
    let grid = term.grid();
    let cols = grid.columns();
    if cols == 0 {
        return Arc::from("");
    }
    let max_abs = abs_tracker.abs_line_zero + grid.screen_lines().saturating_sub(1) as u64;
    let max_walk = (cur_abs + 16).min(max_abs);
    let mut end_abs = cur_abs;
    while end_abs < max_walk {
        let Some(grid_line) = abs_tracker.abs_to_line(end_abs) else {
            break;
        };
        if !grid[grid_line][Column(cols - 1)]
            .flags
            .contains(AlacFlags::WRAPLINE)
        {
            break;
        }
        end_abs += 1;
    }

    let end_col = usize_to_u16_sat(cols);
    let raw = extract_grid_range_text(term, abs_tracker, cur_abs, cur_col, end_abs, end_col, false);
    let trimmed = raw.trim_end_matches(' ');
    if trimmed.is_empty() {
        return Arc::from("");
    }

    // Ignore right-aligned shell RPROMPT segments (e.g. Starship / Powerlevel10k / Fish) when the
    // cursor is on a single non-wrapped row followed by >= 4 blank cells leading to text flush
    // against the right edge of the terminal.
    if end_abs == cur_abs
        && trimmed.bytes().take_while(|&b| b == b' ').count() >= 4
        && let Some(grid_line) = abs_tracker.abs_to_line(cur_abs)
    {
        let row = &grid[grid_line];
        let mut last_non_blank_col = None;
        for col in (usize::from(cur_col)..cols).rev() {
            let cell = &row[Column(col)];
            if cell.c != ' '
                && !cell
                    .flags
                    .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
            {
                last_non_blank_col = Some(col);
                break;
            }
        }
        if last_non_blank_col.is_some_and(|last_col| last_col + 2 >= cols) {
            return Arc::from("");
        }
    }

    Arc::from(trimmed)
}

/// Returns `true` when the very first character cell in `(start_abs_line, start_col)..(end_abs_line, end_col)`
/// is an ASCII space `' '` (used for history `ignore_space_prefix` privacy controls).
fn grid_range_starts_with_space(
    term: &Term<EngineEventProxy>,
    abs_tracker: &osc133::AbsLineTracker,
    start_abs_line: u64,
    start_col: u16,
    end_abs_line: u64,
    end_col: u16,
) -> bool {
    if end_abs_line < start_abs_line || (end_abs_line == start_abs_line && end_col <= start_col) {
        return false;
    }
    let grid = term.grid();
    let cols = grid.columns();
    if cols == 0 || usize::from(start_col) >= cols {
        return false;
    }
    let Some(grid_line) = abs_tracker.abs_to_line(start_abs_line) else {
        return false;
    };
    let min_line = -usize_to_i32_sat(grid.history_size());
    let max_line = usize_to_i32_sat(grid.screen_lines()) - 1;
    if grid_line.0 < min_line || grid_line.0 > max_line {
        return false;
    }
    grid[grid_line][Column(usize::from(start_col))].c == ' '
}

fn extract_command_range_with_heuristic(
    term: &Term<EngineEventProxy>,
    abs_tracker: &osc133::AbsLineTracker,
    active_has_b: bool,
    s_line: u64,
    s_col: u16,
    e_line: u64,
    e_col: u16,
) -> (String, bool) {
    let text = extract_grid_range_text(term, abs_tracker, s_line, s_col, e_line, e_col, true);
    if !active_has_b && s_col == 0 && !text.is_empty() {
        let first_end = text.find('\n').unwrap_or(text.len());
        if let Some((_, input_start)) = osc133::find_heuristic_prompt_split(&text[..first_end]) {
            let after_prompt = &text[input_start..];
            let leading_space = after_prompt.starts_with(' ');
            return (after_prompt.trim().to_string(), leading_space);
        }
    }
    let leading_space = !text.is_empty()
        && grid_range_starts_with_space(term, abs_tracker, s_line, s_col, e_line, e_col);
    (text, leading_space)
}

/// Extracts only the logical command line (walking soft-wrapped `WRAPLINE` rows without absorbing
/// subsequent command output) when a shell emits `OSC 133;D` without an intervening `OSC 133;C`.
#[allow(
    clippy::too_many_arguments,
    reason = "helper takes term, tracker, timestamp store, B-marker flag, and command/cursor coordinates"
)]
fn extract_logical_command_without_c(
    term: &Term<EngineEventProxy>,
    abs_tracker: &osc133::AbsLineTracker,
    line_timestamps: &line_timestamps::LineTimestampStore,
    active_has_b: bool,
    s_line: u64,
    s_col: u16,
    cursor_abs_line: u64,
    cursor_col: u16,
) -> (String, bool, u64, u64) {
    let grid = term.grid();
    let cols = grid.columns();
    if cols == 0 {
        return (String::new(), false, s_line, line_timestamps.get(s_line));
    }
    let min_line = -usize_to_i32_sat(grid.history_size());
    let max_line = usize_to_i32_sat(grid.screen_lines()) - 1;
    let max_walk = s_line.saturating_add(16).min(cursor_abs_line);
    let mut cmd_end_line = s_line;
    while cmd_end_line < max_walk {
        let Some(grid_line) = abs_tracker.abs_to_line(cmd_end_line) else {
            break;
        };
        if grid_line.0 < min_line || grid_line.0 > max_line {
            break;
        }
        if !grid[grid_line][Column(cols - 1)]
            .flags
            .contains(AlacFlags::WRAPLINE)
        {
            break;
        }
        cmd_end_line = cmd_end_line.saturating_add(1);
    }

    let (e_line, e_col) = if cmd_end_line < cursor_abs_line {
        (cmd_end_line, usize_to_u16_sat(cols))
    } else {
        (cursor_abs_line, cursor_col)
    };
    let (cmd_text, leading_space) = extract_command_range_with_heuristic(
        term,
        abs_tracker,
        active_has_b,
        s_line,
        s_col,
        e_line,
        e_col,
    );
    let mut cmd_ts = line_timestamps.get(s_line);
    for abs in s_line..=cmd_end_line {
        cmd_ts = cmd_ts.max(line_timestamps.get(abs));
    }
    (cmd_text, leading_space, cmd_end_line, cmd_ts)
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
    let min_line = -usize_to_i32_sat(grid.history_size());
    let max_line = usize_to_i32_sat(grid.screen_lines()) - 1;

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
    let min_line = -usize_to_i32_sat(grid.history_size());
    let max_line = usize_to_i32_sat(grid.screen_lines()) - 1;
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
mod osc133_nav_tests;
#[cfg(test)]
mod tests;
