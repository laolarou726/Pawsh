//! Zero-allocation streaming OSC 133 (FinalTerm / shell integration semantic prompts)
//! and OSC 7 (current working directory URI) scanner, exact `TermProxy` scroll tracker,
//! and bounded [`CommandBlockTracker`].
//!
//! # Performance Guarantee
//! `vte 0.15`'s `ansi::Processor::osc_dispatch` silently discards OSC `133` and OSC `7`
//! into `_ => unhandled(params)` without invoking `Handler`. To intercept them cleanly at
//! exact grid line/column positions with minimal overhead on raw VTE floods:
//! - [`OscScanner`] performs a single linear SIMD `memchr::memchr(0x1b, ...)` pass,
//!   inspecting the byte immediately following `ESC` for `]` (OSC), `_` (APC), `P` (DCS),
//!   or `[16t` (CSI 16t).
//! - When no intercepted introducer exists in a chunk, the entire chunk passes straight to
//!   `vte::ansi::Processor::advance` with zero allocations and strict O(N) scanning.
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
use pawsh_core::{
    CommandBlock, CommandBlockId, CommandBlockState, KittyKeyboardFlags, ModifyOtherKeysMode,
    NotificationProtocol, Osc133Marker, PromptMark, PromptMarkStatus, TerminalNotification,
    TerminalNotificationUrgency, TerminalProgress, TerminalProgressState, empty_prompt_marks,
};

/// Result of navigating to the previous or next OSC 133 prompt mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptJumpOutcome {
    /// Viewport scrolled to the OSC 133 prompt mark at `abs_line`.
    Jumped {
        abs_line: u64,
        block_id: CommandBlockId,
    },
    /// Scrolled back to live bottom (no later prompt above live bottom).
    JumpedToBottom,
    /// Already at the oldest retained prompt (cannot jump further up).
    AtFirstPrompt,
    /// Already at the latest prompt / live bottom (cannot jump further down).
    AtLastPrompt,
    /// Session has no retained OSC 133 prompt marks (or is in alternate screen).
    NoMarks,
}

/// Result of selecting the last completed OSC 133 command block's output (`C..D` span).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectOutputOutcome {
    /// Selected retained output lines `[start_abs_line..=end_abs_line]` for `block_id`.
    Selected {
        block_id: CommandBlockId,
        start_abs_line: u64,
        end_abs_line: u64,
    },
    /// The last completed command produced no output (or its output scrolled out of history).
    EmptyOutput { block_id: CommandBlockId },
    /// No completed OSC 133 command block exists in this session (or in alternate screen).
    NoCompletedCommand,
}

/// Maximum number of command blocks retained per terminal session.
pub const MAX_COMMAND_BLOCKS: usize = 2_000;

/// Maximum OSC payload size buffered (`8 KiB`) before discarding overflowed sequence.
const MAX_OSC_PAYLOAD_LEN: usize = 8_192;

/// Maximum graphics wire payload buffered for Kitty APC, Sixel DCS, or iTerm2 OSC 1337 (`24 MiB`,
/// accommodating base64-encoded payloads up to 16 MiB decoded).
const MAX_GRAPHICS_WIRE_LEN: usize = 24 * 1024 * 1024;

/// Maximum DCS parameter bytes buffered before `q` for Sixel (`P1;P2;P3`).
const MAX_DCS_PARAM_LEN: usize = 32;

/// Maximum OSC numeric prefix digits buffered before `;` (e.g. `1337` = 4 bytes).
const MAX_OSC_CODE_LEN: usize = 8;

/// Maximum Kitty keyboard mode stack depth per screen buffer.
const MAX_KEYBOARD_STACK_DEPTH: usize = 4_096;

/// Maximum concurrent in-flight multi-chunk OSC 99 notifications retained per session.
const MAX_PENDING_OSC99: usize = 16;

/// Exact CSI 16t cell-pixel-size query sequence (`\x1b[16t`), intercepted because `vte 0.15`
/// only dispatches CSI `14t` and `18t`.
const CSI_16T: &[u8] = b"\x1b[16t";

/// Kind of OSC sequence intercepted by [`OscScanner`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InterceptedOscKind {
    Osc133,
    Osc7,
    Osc9,
    Osc99,
    Osc777,
    Osc1337CurrentDir,
}

/// Chunk emitted in strict byte order by [`OscScanner::scan`].
#[derive(Clone, Copy, Debug)]
pub(crate) enum OscScanChunk<'a> {
    Passthrough(&'a [u8]),
    Osc(InterceptedOscKind, &'a [u8]),
    Csi16tCellSizeQuery,
    KittyApc(&'a [u8]),
    SixelDcs { params: &'a [u8], body: &'a [u8] },
    ITerm2Osc1337(&'a [u8]),
}

/// Parsed semantic OSC event emitted by [`OscScanner`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ParsedOscEvent {
    Osc133 {
        marker: Osc133Marker,
        cmdline_hint: Option<String>,
    },
    Osc7Cwd(String),
    Osc9Progress(TerminalProgress),
    Notification(TerminalNotification),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GraphicsStringKind {
    KittyApc,
    SixelDcs,
    ITerm2Osc1337,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScannerState {
    Ground,
    SawEsc,
    /// Saw `\x1b_` (APC introducer); expecting `G` for Kitty graphics.
    SawApc,
    /// Saw `\x1bP` (DCS introducer); collecting `[0-9;]*` before `q` for Sixel.
    CollectingDcsParams,
    /// Matched `len` (`2..=4`) prefix bytes of `\x1b[16t` across a chunk boundary.
    MatchingCsi16t(u8),
    CollectingCode,
    CollectingPayload {
        kind: InterceptedOscKind,
        saw_esc: bool,
        overflowed: bool,
    },
    CollectingGraphics {
        kind: GraphicsStringKind,
        saw_esc: bool,
        overflowed: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroundMatch {
    Osc,
    Csi16t,
    Apc,
    Dcs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroundScanResult {
    /// No trigger or trailing partial prefix anywhere in the slice.
    None,
    /// Trailing partial prefix (`1..=4` bytes) of `\x1b[16t` (or lone `\x1b`) at slice end.
    TrailingPrefix(usize),
    /// Exact trigger match at relative byte offset within the scanned slice.
    Match(usize, GroundMatch),
}

/// Scalar / `memchr` fallback locating the earliest `\x1b]`, `\x1b[16t`, `\x1b_`, `\x1bP`,
/// or trailing partial prefix at or after `start` within `rem`.
#[inline]
fn find_next_ground_trigger_scalar(rem: &[u8], start: usize) -> GroundScanResult {
    let len = rem.len();
    let mut cursor = start;

    while let Some(rel) = memchr::memchr(0x1b, &rem[cursor..]) {
        let pos = cursor + rel;
        let next_idx = pos + 1;
        if next_idx >= len {
            return GroundScanResult::TrailingPrefix(1);
        }
        match rem[next_idx] {
            b']' => return GroundScanResult::Match(pos, GroundMatch::Osc),
            b'_' => return GroundScanResult::Match(pos, GroundMatch::Apc),
            b'P' => return GroundScanResult::Match(pos, GroundMatch::Dcs),
            b'[' => {
                let tail_len = len - pos;
                if tail_len >= CSI_16T.len() {
                    if rem[pos + 2] == b'1' && rem[pos + 3] == b'6' && rem[pos + 4] == b't' {
                        return GroundScanResult::Match(pos, GroundMatch::Csi16t);
                    }
                    cursor = pos + 2;
                } else if rem[pos..] == CSI_16T[..tail_len] {
                    return GroundScanResult::TrailingPrefix(tail_len);
                } else {
                    cursor = pos + 2;
                }
            }
            0x1b => {
                // Consecutive ESC (`\x1b\x1b]`): do not skip the second ESC byte.
                cursor = next_idx;
            }
            _ => {
                cursor = pos + 2;
            }
        }
    }

    GroundScanResult::None
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(
    clippy::cast_ptr_alignment,
    reason = "_mm256_loadu_si256 performs unaligned 32-byte loads"
)]
unsafe fn find_next_ground_trigger_avx2(rem: &[u8]) -> (usize, Option<GroundScanResult>) {
    use std::arch::x86_64::{
        __m256i, _mm256_and_si256, _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8,
        _mm256_or_si256, _mm256_set1_epi8,
    };

    let len = rem.len();
    let ptr = rem.as_ptr();
    let v_esc = _mm256_set1_epi8(0x1b_u8.cast_signed());
    let v_rbracket = _mm256_set1_epi8(b']'.cast_signed());
    let v_underscore = _mm256_set1_epi8(b'_'.cast_signed());
    let v_cap_p = _mm256_set1_epi8(b'P'.cast_signed());
    let v_lbracket = _mm256_set1_epi8(b'['.cast_signed());
    let v_t = _mm256_set1_epi8(b't'.cast_signed());

    let mut cursor = 0usize;
    // Each iteration loads 32 bytes at `cursor`, `cursor + 1`, and `cursor + 4`
    // (requiring `cursor + 36 <= len`). Ordinary CSI/SGR (`\x1b[...m`) never exits SIMD.
    while cursor + 36 <= len {
        // SAFETY: `cursor + 36 <= len` guarantees all three 32-byte unaligned loads stay in bounds.
        let (b0, b1, b4) = unsafe {
            (
                _mm256_loadu_si256(ptr.add(cursor).cast::<__m256i>()),
                _mm256_loadu_si256(ptr.add(cursor + 1).cast::<__m256i>()),
                _mm256_loadu_si256(ptr.add(cursor + 4).cast::<__m256i>()),
            )
        };

        let is_esc = _mm256_cmpeq_epi8(b0, v_esc);
        let is_2byte = _mm256_or_si256(
            _mm256_cmpeq_epi8(b1, v_rbracket),
            _mm256_or_si256(
                _mm256_cmpeq_epi8(b1, v_underscore),
                _mm256_cmpeq_epi8(b1, v_cap_p),
            ),
        );
        let is_csi16t_cand = _mm256_and_si256(
            _mm256_cmpeq_epi8(b1, v_lbracket),
            _mm256_cmpeq_epi8(b4, v_t),
        );
        let hit = _mm256_and_si256(is_esc, _mm256_or_si256(is_2byte, is_csi16t_cand));
        let mut bits = _mm256_movemask_epi8(hit).cast_unsigned();
        while bits != 0 {
            let lane = bits.trailing_zeros() as usize;
            let pos = cursor + lane;
            match rem[pos + 1] {
                b']' => return (cursor, Some(GroundScanResult::Match(pos, GroundMatch::Osc))),
                b'_' => return (cursor, Some(GroundScanResult::Match(pos, GroundMatch::Apc))),
                b'P' => return (cursor, Some(GroundScanResult::Match(pos, GroundMatch::Dcs))),
                b'[' if rem[pos + 2] == b'1' && rem[pos + 3] == b'6' && rem[pos + 4] == b't' => {
                    return (
                        cursor,
                        Some(GroundScanResult::Match(pos, GroundMatch::Csi16t)),
                    );
                }
                _ => {
                    bits &= bits - 1;
                }
            }
        }

        cursor += 32;
    }

    (cursor, None)
}

#[cfg(target_arch = "x86_64")]
#[inline]
#[allow(
    clippy::cast_ptr_alignment,
    reason = "_mm_loadu_si128 performs unaligned 16-byte loads"
)]
fn find_next_ground_trigger_sse2(rem: &[u8], start: usize) -> (usize, Option<GroundScanResult>) {
    use std::arch::x86_64::{
        __m128i, _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128,
        _mm_set1_epi8,
    };

    let len = rem.len();
    let ptr = rem.as_ptr();
    // SAFETY: SSE2 is guaranteed baseline on all `x86_64` targets.
    unsafe {
        let v_esc = _mm_set1_epi8(0x1b_u8.cast_signed());
        let v_rbracket = _mm_set1_epi8(b']'.cast_signed());
        let v_underscore = _mm_set1_epi8(b'_'.cast_signed());
        let v_cap_p = _mm_set1_epi8(b'P'.cast_signed());
        let v_lbracket = _mm_set1_epi8(b'['.cast_signed());
        let v_t = _mm_set1_epi8(b't'.cast_signed());

        let mut cursor = start;
        // Each iteration loads 16 bytes at `cursor`, `cursor + 1`, and `cursor + 4`
        // (requiring `cursor + 20 <= len`).
        while cursor + 20 <= len {
            let b0 = _mm_loadu_si128(ptr.add(cursor).cast::<__m128i>());
            let b1 = _mm_loadu_si128(ptr.add(cursor + 1).cast::<__m128i>());
            let b4 = _mm_loadu_si128(ptr.add(cursor + 4).cast::<__m128i>());

            let is_esc = _mm_cmpeq_epi8(b0, v_esc);
            let is_2byte = _mm_or_si128(
                _mm_cmpeq_epi8(b1, v_rbracket),
                _mm_or_si128(
                    _mm_cmpeq_epi8(b1, v_underscore),
                    _mm_cmpeq_epi8(b1, v_cap_p),
                ),
            );
            let is_csi16t_cand =
                _mm_and_si128(_mm_cmpeq_epi8(b1, v_lbracket), _mm_cmpeq_epi8(b4, v_t));
            let hit = _mm_and_si128(is_esc, _mm_or_si128(is_2byte, is_csi16t_cand));
            let mut bits = _mm_movemask_epi8(hit).cast_unsigned();
            while bits != 0 {
                let lane = bits.trailing_zeros() as usize;
                let pos = cursor + lane;
                match rem[pos + 1] {
                    b']' => return (cursor, Some(GroundScanResult::Match(pos, GroundMatch::Osc))),
                    b'_' => return (cursor, Some(GroundScanResult::Match(pos, GroundMatch::Apc))),
                    b'P' => return (cursor, Some(GroundScanResult::Match(pos, GroundMatch::Dcs))),
                    b'[' if rem[pos + 2] == b'1'
                        && rem[pos + 3] == b'6'
                        && rem[pos + 4] == b't' =>
                    {
                        return (
                            cursor,
                            Some(GroundScanResult::Match(pos, GroundMatch::Csi16t)),
                        );
                    }
                    _ => {
                        bits &= bits - 1;
                    }
                }
            }

            cursor += 16;
        }

        (cursor, None)
    }
}

/// Single-pass O(N) SIMD scanner locating the earliest `\x1b]`, `\x1b[16t`, `\x1b_`, `\x1bP`,
/// or trailing partial prefix at the end of `rem`.
///
/// On `x86_64`, uses AVX2 (32 B/iter) + SSE2 (16 B/iter) to match `(ESC, next)` pairs directly
/// in vector registers so heavy `\x1b[...m` SGR/CSI streams never exit the SIMD loop.
#[inline]
fn find_next_ground_trigger(rem: &[u8]) -> GroundScanResult {
    #[cfg(target_arch = "x86_64")]
    {
        let mut cursor = 0usize;
        if rem.len() >= 36 && std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: Guarded by runtime `avx2` feature detection.
            let (next_cursor, res) = unsafe { find_next_ground_trigger_avx2(rem) };
            if let Some(found) = res {
                return found;
            }
            cursor = next_cursor;
        }
        if rem.len().saturating_sub(cursor) >= 20 {
            let (next_cursor, res) = find_next_ground_trigger_sse2(rem, cursor);
            if let Some(found) = res {
                return found;
            }
            cursor = next_cursor;
        }
        find_next_ground_trigger_scalar(rem, cursor)
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        find_next_ground_trigger_scalar(rem, 0)
    }
}

/// Zero-allocation streaming byte scanner intercepting `OSC 133`, `OSC 7`, `OSC 9`,
/// `OSC 99`, `OSC 777`, `OSC 1337;File=...`, `APC G` (Kitty Graphics), `DCS q` (Sixel),
/// and `CSI 16t` across arbitrary chunk boundaries while forwarding all other terminal
/// bytes verbatim.
pub(crate) struct OscScanner {
    state: ScannerState,
    code_buf: [u8; MAX_OSC_CODE_LEN],
    code_len: usize,
    dcs_param_buf: [u8; MAX_DCS_PARAM_LEN],
    dcs_param_len: usize,
    payload_buf: Box<[u8; MAX_OSC_PAYLOAD_LEN]>,
    payload_len: usize,
    /// Lazily allocated buffer for Kitty/Sixel/iTerm2 payloads (0 bytes when unused).
    graphics_buf: Vec<u8>,
}

impl Default for OscScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl OscScanner {
    pub(crate) fn new() -> Self {
        Self {
            state: ScannerState::Ground,
            code_buf: [0u8; MAX_OSC_CODE_LEN],
            code_len: 0,
            dcs_param_buf: [0u8; MAX_DCS_PARAM_LEN],
            dcs_param_len: 0,
            payload_buf: Box::new([0u8; MAX_OSC_PAYLOAD_LEN]),
            payload_len: 0,
            graphics_buf: Vec::new(),
        }
    }

    /// Resets scanner state (called on terminal RIS reset).
    pub(crate) fn reset(&mut self) {
        self.state = ScannerState::Ground;
        self.code_len = 0;
        self.dcs_param_len = 0;
        self.payload_len = 0;
        self.clear_graphics_buf();
    }

    #[inline]
    fn clear_graphics_buf(&mut self) {
        self.graphics_buf.clear();
        if self.graphics_buf.capacity() > 65_536 {
            self.graphics_buf.shrink_to(0);
        }
    }

    #[inline]
    fn emit_graphics_chunk<F>(
        &mut self,
        kind: GraphicsStringKind,
        overflowed: bool,
        on_chunk: &mut F,
    ) where
        F: FnMut(OscScanChunk<'_>),
    {
        if !overflowed {
            match kind {
                GraphicsStringKind::KittyApc => {
                    on_chunk(OscScanChunk::KittyApc(&self.graphics_buf));
                }
                GraphicsStringKind::SixelDcs => {
                    on_chunk(OscScanChunk::SixelDcs {
                        params: &self.dcs_param_buf[..self.dcs_param_len],
                        body: &self.graphics_buf,
                    });
                }
                GraphicsStringKind::ITerm2Osc1337 => {
                    if self.graphics_buf.starts_with(b"File=") {
                        on_chunk(OscScanChunk::ITerm2Osc1337(&self.graphics_buf));
                    } else if let Some(cwd_payload) = self.graphics_buf.strip_prefix(b"CurrentDir=")
                    {
                        on_chunk(OscScanChunk::Osc(
                            InterceptedOscKind::Osc1337CurrentDir,
                            cwd_payload,
                        ));
                    }
                }
            }
        }
        self.dcs_param_len = 0;
        self.clear_graphics_buf();
    }

    #[inline]
    fn apply_ground_match<F>(
        &mut self,
        rem: &[u8],
        pos: usize,
        kind: GroundMatch,
        on_chunk: &mut F,
    ) -> usize
    where
        F: FnMut(OscScanChunk<'_>),
    {
        if pos > 0 {
            on_chunk(OscScanChunk::Passthrough(&rem[..pos]));
        }
        match kind {
            GroundMatch::Osc => {
                self.code_len = 0;
                self.state = ScannerState::CollectingCode;
                pos + 2
            }
            GroundMatch::Csi16t => {
                on_chunk(OscScanChunk::Csi16tCellSizeQuery);
                pos + CSI_16T.len()
            }
            GroundMatch::Apc => {
                self.state = ScannerState::SawApc;
                pos + 2
            }
            GroundMatch::Dcs => {
                self.dcs_param_len = 0;
                self.state = ScannerState::CollectingDcsParams;
                pos + 2
            }
        }
    }

    #[inline]
    fn apply_trailing_prefix<F>(&mut self, rem: &[u8], tail_prefix: usize, on_chunk: &mut F)
    where
        F: FnMut(OscScanChunk<'_>),
    {
        let split = rem.len() - tail_prefix;
        if split > 0 {
            on_chunk(OscScanChunk::Passthrough(&rem[..split]));
        }
        self.state = if tail_prefix == 1 {
            ScannerState::SawEsc
        } else {
            ScannerState::MatchingCsi16t(u8::try_from(tail_prefix).unwrap_or(1))
        };
    }

    /// Feeds `bytes` through the scanner, invoking `on_chunk` in strict byte order for
    /// non-intercepted slices, intercepted OSC/APC/DCS payloads, and `CSI 16t` queries.
    #[inline]
    pub(crate) fn scan<F>(&mut self, bytes: &[u8], mut on_chunk: F)
    where
        F: FnMut(OscScanChunk<'_>),
    {
        if bytes.is_empty() {
            return;
        }

        // Single-pass Ground fast path: zero re-scanning when no trigger is present,
        // and immediate continuation from the first match offset without restarting at 0.
        if self.state == ScannerState::Ground {
            match find_next_ground_trigger(bytes) {
                GroundScanResult::None => {
                    on_chunk(OscScanChunk::Passthrough(bytes));
                    return;
                }
                GroundScanResult::TrailingPrefix(tail_prefix) => {
                    self.apply_trailing_prefix(bytes, tail_prefix, &mut on_chunk);
                    return;
                }
                GroundScanResult::Match(pos, kind) => {
                    self.scan_slow_from(bytes, Some((pos, kind)), &mut on_chunk);
                    return;
                }
            }
        }

        self.scan_slow_from(bytes, None, &mut on_chunk);
    }

    fn scan_slow_from<F>(
        &mut self,
        bytes: &[u8],
        first_match: Option<(usize, GroundMatch)>,
        on_chunk: &mut F,
    ) where
        F: FnMut(OscScanChunk<'_>),
    {
        let mut i = match first_match {
            Some((pos, kind)) => self.apply_ground_match(bytes, pos, kind, on_chunk),
            None => 0,
        };
        let len = bytes.len();

        while i < len {
            match self.state {
                ScannerState::Ground => {
                    let rem = &bytes[i..];
                    match find_next_ground_trigger(rem) {
                        GroundScanResult::Match(pos, kind) => {
                            i += self.apply_ground_match(rem, pos, kind, on_chunk);
                        }
                        GroundScanResult::TrailingPrefix(tail_prefix) => {
                            self.apply_trailing_prefix(rem, tail_prefix, on_chunk);
                            i = len;
                        }
                        GroundScanResult::None => {
                            on_chunk(OscScanChunk::Passthrough(rem));
                            i = len;
                        }
                    }
                }
                ScannerState::SawEsc => {
                    match bytes[i] {
                        b']' => {
                            i += 1;
                            self.code_len = 0;
                            self.state = ScannerState::CollectingCode;
                        }
                        b'[' => {
                            i += 1;
                            self.state = ScannerState::MatchingCsi16t(2);
                        }
                        b'_' => {
                            i += 1;
                            self.state = ScannerState::SawApc;
                        }
                        b'P' => {
                            i += 1;
                            self.dcs_param_len = 0;
                            self.state = ScannerState::CollectingDcsParams;
                        }
                        _ => {
                            on_chunk(OscScanChunk::Passthrough(&[0x1b]));
                            self.state = ScannerState::Ground;
                            // Do not consume `bytes[i]`; re-process it in Ground state.
                        }
                    }
                }
                ScannerState::SawApc => {
                    if bytes[i] == b'G' {
                        i += 1;
                        self.graphics_buf.clear();
                        self.state = ScannerState::CollectingGraphics {
                            kind: GraphicsStringKind::KittyApc,
                            saw_esc: false,
                            overflowed: false,
                        };
                    } else {
                        on_chunk(OscScanChunk::Passthrough(b"\x1b_"));
                        self.state = ScannerState::Ground;
                        // Re-process `bytes[i]` in Ground state.
                    }
                }
                ScannerState::CollectingDcsParams => {
                    let b = bytes[i];
                    if (b.is_ascii_digit() || b == b';') && self.dcs_param_len < MAX_DCS_PARAM_LEN {
                        self.dcs_param_buf[self.dcs_param_len] = b;
                        self.dcs_param_len += 1;
                        i += 1;
                    } else if b == b'q' {
                        i += 1;
                        self.graphics_buf.clear();
                        self.state = ScannerState::CollectingGraphics {
                            kind: GraphicsStringKind::SixelDcs,
                            saw_esc: false,
                            overflowed: false,
                        };
                    } else {
                        // Not a Sixel DCS (`DCS [0-9;]* q`): replay buffered `\x1bP<params>`.
                        let mut replay = [0u8; MAX_DCS_PARAM_LEN + 2];
                        replay[0] = 0x1b;
                        replay[1] = b'P';
                        replay[2..2 + self.dcs_param_len]
                            .copy_from_slice(&self.dcs_param_buf[..self.dcs_param_len]);
                        on_chunk(OscScanChunk::Passthrough(&replay[..2 + self.dcs_param_len]));
                        self.dcs_param_len = 0;
                        self.state = ScannerState::Ground;
                        // Re-process `bytes[i]` in Ground state.
                    }
                }
                ScannerState::MatchingCsi16t(matched) => {
                    let m = usize::from(matched);
                    if bytes[i] == CSI_16T[m] {
                        i += 1;
                        if m + 1 == CSI_16T.len() {
                            on_chunk(OscScanChunk::Csi16tCellSizeQuery);
                            self.state = ScannerState::Ground;
                        } else {
                            self.state = ScannerState::MatchingCsi16t(matched + 1);
                        }
                    } else {
                        on_chunk(OscScanChunk::Passthrough(&CSI_16T[..m]));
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
                        if code == b"1337" {
                            self.graphics_buf.clear();
                            self.state = ScannerState::CollectingGraphics {
                                kind: GraphicsStringKind::ITerm2Osc1337,
                                saw_esc: false,
                                overflowed: false,
                            };
                        } else {
                            let intercepted = match code {
                                b"133" => Some(InterceptedOscKind::Osc133),
                                b"7" => Some(InterceptedOscKind::Osc7),
                                b"9" => Some(InterceptedOscKind::Osc9),
                                b"99" => Some(InterceptedOscKind::Osc99),
                                b"777" => Some(InterceptedOscKind::Osc777),
                                _ => None,
                            };
                            if let Some(kind) = intercepted {
                                self.payload_len = 0;
                                self.state = ScannerState::CollectingPayload {
                                    kind,
                                    saw_esc: false,
                                    overflowed: false,
                                };
                            } else {
                                // Replay normal OSC prefix (e.g. `\x1b]0;`, `\x1b]8;`, `\x1b]52;`) to VTE.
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
                        }
                    } else {
                        // Not a semicolon-delimited intercepted OSC: replay buffered `\x1b]<code>`.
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
                ScannerState::CollectingGraphics {
                    kind,
                    mut saw_esc,
                    mut overflowed,
                } => {
                    if saw_esc {
                        let b = bytes[i];
                        if b == b'\\' {
                            i += 1;
                            self.emit_graphics_chunk(kind, overflowed, on_chunk);
                            self.state = ScannerState::Ground;
                        } else if b == 0x1b {
                            i += 1;
                            self.state = ScannerState::CollectingGraphics {
                                kind,
                                saw_esc: true,
                                overflowed,
                            };
                        } else {
                            // Interrupted control string: abort cleanly and inspect new ESC sequence.
                            self.dcs_param_len = 0;
                            self.clear_graphics_buf();
                            self.state = ScannerState::SawEsc;
                        }
                    } else {
                        let rem = &bytes[i..];
                        // Locate earliest terminator/abort byte: ESC (0x1b), CAN (0x18), SUB (0x1a),
                        // plus BEL (0x07) for iTerm2 OSC 1337 or 8-bit ST (0x9c) for APC/DCS.
                        let found = match kind {
                            GraphicsStringKind::ITerm2Osc1337 => {
                                let p1 = memchr::memchr3(0x07, 0x1b, 0x18, rem);
                                match p1 {
                                    Some(a) => memchr::memchr(0x1a, &rem[..a]).or(Some(a)),
                                    None => memchr::memchr(0x1a, rem),
                                }
                            }
                            GraphicsStringKind::KittyApc | GraphicsStringKind::SixelDcs => {
                                let p1 = memchr::memchr3(0x1b, 0x9c, 0x18, rem);
                                match p1 {
                                    Some(a) => memchr::memchr(0x1a, &rem[..a]).or(Some(a)),
                                    None => memchr::memchr(0x1a, rem),
                                }
                            }
                        };

                        let append_slice = |buf: &mut Vec<u8>, ovf: &mut bool, slice: &[u8]| {
                            if *ovf || slice.is_empty() {
                                return;
                            }
                            if buf.len().saturating_add(slice.len()) <= MAX_GRAPHICS_WIRE_LEN {
                                buf.extend_from_slice(slice);
                                if kind == GraphicsStringKind::ITerm2Osc1337 {
                                    const FILE_PREFIX: &[u8] = b"File=";
                                    const CWD_PREFIX: &[u8] = b"CurrentDir=";
                                    let matches_file = buf.starts_with(FILE_PREFIX)
                                        || FILE_PREFIX.starts_with(buf);
                                    let matches_cwd =
                                        buf.starts_with(CWD_PREFIX) || CWD_PREFIX.starts_with(buf);
                                    if !matches_file
                                        && (!matches_cwd || buf.len() > MAX_OSC_PAYLOAD_LEN)
                                    {
                                        // Unhandled or oversized OSC 1337 subcommand: stop buffering immediately.
                                        *ovf = true;
                                        buf.clear();
                                    }
                                }
                            } else {
                                *ovf = true;
                                buf.clear();
                            }
                        };

                        if let Some(rel) = found {
                            append_slice(&mut self.graphics_buf, &mut overflowed, &rem[..rel]);
                            let term_byte = rem[rel];
                            i += rel + 1;
                            match term_byte {
                                0x1b => {
                                    saw_esc = true;
                                    self.state = ScannerState::CollectingGraphics {
                                        kind,
                                        saw_esc,
                                        overflowed,
                                    };
                                }
                                0x07 | 0x9c => {
                                    self.emit_graphics_chunk(kind, overflowed, on_chunk);
                                    self.state = ScannerState::Ground;
                                }
                                // CAN (0x18) / SUB (0x1a) aborts the control string cleanly.
                                _ => {
                                    self.dcs_param_len = 0;
                                    self.clear_graphics_buf();
                                    self.state = ScannerState::Ground;
                                }
                            }
                        } else {
                            append_slice(&mut self.graphics_buf, &mut overflowed, rem);
                            i = len;
                            self.state = ScannerState::CollectingGraphics {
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

/// Bounded assembler for multi-chunk Kitty OSC 99 notifications alongside single-shot
/// OSC 9 and OSC 777 notifications.
#[derive(Default)]
pub(crate) struct NotificationAssembler {
    pending_osc99: Vec<PendingOsc99>,
}

struct PendingOsc99 {
    id: String,
    title: Option<String>,
    body: String,
    urgency: TerminalNotificationUrgency,
    occasion: Option<String>,
}

impl NotificationAssembler {
    pub(crate) fn clear(&mut self) {
        self.pending_osc99.clear();
    }

    /// Parses an intercepted `OSC 133`, `OSC 7`, `OSC 9`, `OSC 99`, `OSC 777`,
    /// or `OSC 1337;CurrentDir=` payload.
    pub(crate) fn parse_osc_payload(
        &mut self,
        kind: InterceptedOscKind,
        payload: &[u8],
    ) -> Option<ParsedOscEvent> {
        match kind {
            InterceptedOscKind::Osc133 => parse_osc133_payload(payload),
            InterceptedOscKind::Osc7 => parse_osc7_cwd(payload).map(ParsedOscEvent::Osc7Cwd),
            InterceptedOscKind::Osc9 => parse_osc9_payload(payload),
            InterceptedOscKind::Osc99 => self
                .parse_osc99_payload(payload)
                .map(ParsedOscEvent::Notification),
            InterceptedOscKind::Osc777 => {
                parse_osc777_payload(payload).map(ParsedOscEvent::Notification)
            }
            InterceptedOscKind::Osc1337CurrentDir => {
                parse_osc1337_current_dir(payload).map(ParsedOscEvent::Osc7Cwd)
            }
        }
    }

    fn parse_osc99_payload(&mut self, payload: &[u8]) -> Option<TerminalNotification> {
        let raw = std::str::from_utf8(payload).ok()?;
        let (meta_str, data_str) = raw.split_once(';')?;

        let mut id: Option<String> = None;
        let mut done = true;
        let mut payload_type = "title";
        let mut base64_encoded = false;
        let mut urgency: Option<TerminalNotificationUrgency> = None;
        let mut occasion: Option<String> = None;

        for pair in meta_str.split(':').filter(|p| !p.is_empty()) {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            match k {
                "i" if !v.is_empty() => id = Some(v.to_string()),
                "d" => done = v != "0",
                "p" if !v.is_empty() => payload_type = v,
                "e" => base64_encoded = v == "1",
                "u" => {
                    urgency = match v {
                        "0" => Some(TerminalNotificationUrgency::Low),
                        "1" => Some(TerminalNotificationUrgency::Normal),
                        "2" => Some(TerminalNotificationUrgency::Critical),
                        _ => None,
                    };
                }
                "o" if !v.is_empty() => occasion = Some(v.to_string()),
                _ => {}
            }
        }

        // Ignore Kitty control/query notification payloads (`alive`, `close`, `icon`, `buttons`).
        if !matches!(payload_type, "title" | "body") {
            if payload_type == "close"
                && let Some(ref target_id) = id
            {
                self.pending_osc99.retain(|p| p.id != *target_id);
            }
            return None;
        }

        let decoded_text = if base64_encoded {
            decode_base64_utf8(data_str)?
        } else {
            data_str.to_string()
        };

        // Chunked / multi-part notification keyed by `i=<id>` (or anonymous `""` while `d=0`).
        let key = id.clone().unwrap_or_default();
        let existing_idx = self.pending_osc99.iter().position(|p| p.id == key);

        if !done {
            let idx = if let Some(idx) = existing_idx {
                idx
            } else {
                if self.pending_osc99.len() >= MAX_PENDING_OSC99 {
                    self.pending_osc99.remove(0);
                }
                let idx = self.pending_osc99.len();
                self.pending_osc99.push(PendingOsc99 {
                    id: key,
                    title: None,
                    body: String::new(),
                    urgency: TerminalNotificationUrgency::Normal,
                    occasion: None,
                });
                idx
            };
            let entry = &mut self.pending_osc99[idx];
            if let Some(u) = urgency {
                entry.urgency = u;
            }
            if let Some(occ) = occasion {
                entry.occasion = Some(occ);
            }
            match payload_type {
                "title" => {
                    entry
                        .title
                        .get_or_insert_with(String::new)
                        .push_str(&decoded_text);
                }
                "body" => entry.body.push_str(&decoded_text),
                _ => {}
            }
            return None;
        }

        // Final chunk (`d=1` or omitted): merge any buffered fragments for this `id`.
        let mut pending = existing_idx.map(|idx| self.pending_osc99.remove(idx));
        let mut title = pending.as_mut().and_then(|p| p.title.take());
        let mut body = pending
            .as_mut()
            .map_or_else(String::new, |p| std::mem::take(&mut p.body));
        let final_urgency = urgency
            .or_else(|| pending.as_ref().map(|p| p.urgency))
            .unwrap_or(TerminalNotificationUrgency::Normal);
        let final_occasion = occasion.or_else(|| pending.and_then(|p| p.occasion));

        match payload_type {
            "title" => {
                if !decoded_text.is_empty() {
                    title
                        .get_or_insert_with(String::new)
                        .push_str(&decoded_text);
                }
            }
            "body" => body.push_str(&decoded_text),
            _ => {}
        }

        if title.as_deref().is_none_or(str::is_empty) && body.is_empty() {
            return None;
        }

        Some(TerminalNotification {
            protocol: NotificationProtocol::Osc99,
            id,
            title,
            body,
            urgency: final_urgency,
            occasion: final_occasion,
        })
    }
}

/// Parses `OSC 9 ; 4 ; <state> [; <progress>]` (progress bar) or `OSC 9 ; <message>` (notification).
fn parse_osc9_payload(payload: &[u8]) -> Option<ParsedOscEvent> {
    let raw = std::str::from_utf8(payload).ok()?;
    if raw == "4" || raw.starts_with("4;") {
        let mut parts = raw.split(';');
        let _four = parts.next()?;
        let state_code = parts
            .next()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(0);
        let state = TerminalProgressState::from_osc_code(state_code)?;
        let progress = parts
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| s.parse::<u8>().ok());
        return Some(ParsedOscEvent::Osc9Progress(TerminalProgress::new(
            state, progress,
        )));
    }

    // ConEmu / Windows Terminal CWD notification: `OSC 9 ; 9 ; <path>` (quoted or unquoted).
    if let Some(cwd_raw) = raw.strip_prefix("9;") {
        return parse_osc9_9_cwd(cwd_raw).map(ParsedOscEvent::Osc7Cwd);
    }

    let msg = raw.trim();
    if msg.is_empty() {
        return None;
    }
    Some(ParsedOscEvent::Notification(TerminalNotification {
        protocol: NotificationProtocol::Osc9,
        id: None,
        title: None,
        body: msg.to_string(),
        urgency: TerminalNotificationUrgency::Normal,
        occasion: None,
    }))
}

/// Parses `OSC 777 ; notify ; <title> ; <body>`.
fn parse_osc777_payload(payload: &[u8]) -> Option<TerminalNotification> {
    let raw = std::str::from_utf8(payload).ok()?;
    let mut parts = raw.splitn(3, ';');
    let subcmd = parts.next()?.trim();
    if !subcmd.eq_ignore_ascii_case("notify") {
        return None;
    }
    let title = parts.next().unwrap_or("").trim();
    let body = parts.next().unwrap_or("").trim();
    if title.is_empty() && body.is_empty() {
        return None;
    }
    Some(TerminalNotification {
        protocol: NotificationProtocol::Osc777,
        id: None,
        title: (!title.is_empty()).then(|| title.to_string()),
        body: body.to_string(),
        urgency: TerminalNotificationUrgency::Normal,
        occasion: None,
    })
}

/// Pure-Rust RFC 4648 base64 decoder (handles padded & unpadded input, ignores ASCII whitespace).
fn decode_base64_utf8(input: &str) -> Option<String> {
    #[inline]
    const fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }

    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for &b in input.as_bytes() {
        if b == b'=' || b.is_ascii_whitespace() {
            continue;
        }
        let v = val(b)?;
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    String::from_utf8(out).ok()
}

/// Tracks the Kitty Keyboard Protocol progressive enhancement stack (separate stacks for
/// primary and alternate screens per spec) and xterm `modifyOtherKeys` mode.
#[derive(Clone, Debug, Default)]
pub(crate) struct KeyboardProtocolState {
    primary_stack: Vec<KittyKeyboardFlags>,
    alt_stack: Vec<KittyKeyboardFlags>,
    in_alt_screen: bool,
    modify_other_keys: ModifyOtherKeysMode,
}

impl KeyboardProtocolState {
    #[inline]
    fn active_stack(&self) -> &[KittyKeyboardFlags] {
        if self.in_alt_screen {
            &self.alt_stack
        } else {
            &self.primary_stack
        }
    }

    #[inline]
    fn active_stack_mut(&mut self) -> &mut Vec<KittyKeyboardFlags> {
        if self.in_alt_screen {
            &mut self.alt_stack
        } else {
            &mut self.primary_stack
        }
    }

    #[inline]
    pub(crate) fn active_kitty_flags(&self) -> KittyKeyboardFlags {
        self.active_stack()
            .last()
            .copied()
            .unwrap_or_else(KittyKeyboardFlags::empty)
    }

    #[inline]
    pub(crate) fn modify_other_keys(&self) -> ModifyOtherKeysMode {
        self.modify_other_keys
    }

    pub(crate) fn push_kitty(&mut self, flags: KittyKeyboardFlags) {
        let stack = self.active_stack_mut();
        if stack.len() >= MAX_KEYBOARD_STACK_DEPTH {
            stack.remove(0);
        }
        stack.push(flags);
    }

    pub(crate) fn pop_kitty(&mut self, count: u16) {
        let stack = self.active_stack_mut();
        let new_len = stack.len().saturating_sub(usize::from(count));
        stack.truncate(new_len);
    }

    pub(crate) fn set_kitty(
        &mut self,
        flags: KittyKeyboardFlags,
        behavior: KeyboardModesApplyBehavior,
    ) {
        let stack = self.active_stack_mut();
        let current = stack
            .last()
            .copied()
            .unwrap_or_else(KittyKeyboardFlags::empty);
        let next = match behavior {
            KeyboardModesApplyBehavior::Replace => flags,
            KeyboardModesApplyBehavior::Union => current.union(flags),
            KeyboardModesApplyBehavior::Difference => current.difference(flags),
        };
        if let Some(top) = stack.last_mut() {
            *top = next;
        } else {
            stack.push(next);
        }
    }

    #[inline]
    pub(crate) fn query_kitty_reply(&self) -> Vec<u8> {
        format!("\x1b[?{}u", self.active_kitty_flags().bits()).into_bytes()
    }

    #[inline]
    pub(crate) fn set_modify_other_keys(&mut self, mode: ModifyOtherKeysMode) {
        self.modify_other_keys = mode;
    }

    #[inline]
    pub(crate) fn query_modify_other_keys_reply(&self) -> Vec<u8> {
        format!("\x1b[>4;{}m", self.modify_other_keys as u8).into_bytes()
    }

    #[inline]
    pub(crate) fn set_alt_screen(&mut self, in_alt: bool) {
        self.in_alt_screen = in_alt;
    }

    pub(crate) fn reset(&mut self) {
        self.primary_stack.clear();
        self.alt_stack.clear();
        self.in_alt_screen = false;
        self.modify_other_keys = ModifyOtherKeysMode::Disabled;
    }

    /// Packs `(kitty_flags, modify_other_keys)` into a single `u16` for lock-free atomic mirroring.
    #[inline]
    pub(crate) fn pack_u16(&self) -> u16 {
        u16::from(self.active_kitty_flags().bits()) | (u16::from(self.modify_other_keys as u8) << 8)
    }

    /// Unpacks a value produced by [`Self::pack_u16`].
    #[inline]
    pub(crate) fn unpack_u16(packed: u16) -> (KittyKeyboardFlags, ModifyOtherKeysMode) {
        let kitty = KittyKeyboardFlags::from_bits_truncate((packed & 0xFF) as u8);
        let mok = match (packed >> 8) as u8 {
            1 => ModifyOtherKeysMode::ExceptWellDefined,
            2 => ModifyOtherKeysMode::All,
            _ => ModifyOtherKeysMode::Disabled,
        };
        (kitty, mok)
    }
}

#[inline]
fn convert_vte_keyboard_modes(mode: KeyboardModes) -> KittyKeyboardFlags {
    let mut flags = KittyKeyboardFlags::empty();
    if mode.contains(KeyboardModes::DISAMBIGUATE_ESC_CODES) {
        flags.insert(KittyKeyboardFlags::DISAMBIGUATE_ESC_CODES);
    }
    if mode.contains(KeyboardModes::REPORT_EVENT_TYPES) {
        flags.insert(KittyKeyboardFlags::REPORT_EVENT_TYPES);
    }
    if mode.contains(KeyboardModes::REPORT_ALTERNATE_KEYS) {
        flags.insert(KittyKeyboardFlags::REPORT_ALTERNATE_KEYS);
    }
    if mode.contains(KeyboardModes::REPORT_ALL_KEYS_AS_ESC) {
        flags.insert(KittyKeyboardFlags::REPORT_ALL_KEYS_AS_ESC);
    }
    if mode.contains(KeyboardModes::REPORT_ASSOCIATED_TEXT) {
        flags.insert(KittyKeyboardFlags::REPORT_ASSOCIATED_TEXT);
    }
    flags
}

#[inline]
fn convert_vte_modify_other_keys(mode: ModifyOtherKeys) -> ModifyOtherKeysMode {
    match mode {
        ModifyOtherKeys::Reset => ModifyOtherKeysMode::Disabled,
        ModifyOtherKeys::EnableExceptWellDefined => ModifyOtherKeysMode::ExceptWellDefined,
        ModifyOtherKeys::EnableAll => ModifyOtherKeysMode::All,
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
        return u32::from_str_radix(hex, 16).ok().map(u32::cast_signed);
    }
    // Accept both signed decimal (PowerShell `$LASTEXITCODE`, POSIX) and unsigned 32-bit
    // decimal (Windows HRESULT/NTSTATUS values > i32::MAX emitted as u32 by some shells).
    trimmed
        .parse::<i32>()
        .ok()
        .or_else(|| trimmed.parse::<u32>().ok().map(u32::cast_signed))
}

/// Parses a ConEmu / Windows Terminal `OSC 9;9;<path>` working-directory payload.
pub(crate) fn parse_osc9_9_cwd(raw: &str) -> Option<String> {
    parse_cwd_path_string(raw, true)
}

/// Parses an iTerm2 `OSC 1337;CurrentDir=<path>` working-directory payload.
pub(crate) fn parse_osc1337_current_dir(payload: &[u8]) -> Option<String> {
    let raw = std::str::from_utf8(payload).ok()?;
    parse_cwd_path_string(raw, true)
}

/// Normalizes a raw `OSC 9;9` or `OSC 1337;CurrentDir=` path payload into a clean CWD string.
///
/// Supports `file://` URIs (with percent-decoding and Windows `/C:/` normalization), Unix/WSL
/// paths (`/home/user`, `~/proj`), Windows drive paths (`C:\Users\dev`, `C:/Users/dev`),
/// and Windows/WSL UNC paths (`\\wsl$\Ubuntu\home\user`, `\\wsl.localhost\Arch\home\user`).
fn parse_cwd_path_string(raw: &str, allow_tilde: bool) -> Option<String> {
    let mut trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed = trimmed[1..trimmed.len() - 1].trim();
    }
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    if trimmed
        .as_bytes()
        .get(..7)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"file://"))
    {
        return parse_osc7_cwd(trimmed.as_bytes());
    }
    let bytes = trimmed.as_bytes();
    let is_windows_drive = bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/');
    let is_unc = trimmed.starts_with("\\\\") && trimmed.len() > 2;
    let is_posix_abs = trimmed.starts_with('/');
    let is_tilde =
        allow_tilde && (trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with("~\\"));
    if is_posix_abs || is_windows_drive || is_unc || is_tilde {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// Parses an OSC 7 payload (`file://host/path`, `file:///C:/Users/foo%20bar`, or raw path)
/// into a clean percent-decoded working directory string.
pub(crate) fn parse_osc7_cwd(payload: &[u8]) -> Option<String> {
    let raw = std::str::from_utf8(payload).ok()?.trim();
    if raw.is_empty() {
        return None;
    }

    let path_part = if raw
        .as_bytes()
        .get(..7)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"file://"))
    {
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
}

impl AbsLineTracker {
    pub(crate) fn new(screen_lines: usize) -> Self {
        Self {
            abs_line_zero: 0,
            scroll_region_top: 0,
            scroll_region_bottom: super::usize_to_i32_sat(screen_lines),
            saw_reset: false,
            saw_clear_saved: false,
            saw_clear_all: false,
            saw_alt_clear_all: false,
            min_dirty_abs_line: 0,
            live_scroll_invalidated: true,
        }
    }

    #[inline]
    pub(crate) fn on_resize(&mut self, new_screen_lines: usize, history_delta: i64) {
        if history_delta > 0 {
            self.abs_line_zero = self
                .abs_line_zero
                .saturating_add(history_delta.cast_unsigned());
        } else if history_delta < 0 {
            self.abs_line_zero = self
                .abs_line_zero
                .saturating_sub(history_delta.unsigned_abs());
        }
        self.scroll_region_top = 0;
        self.scroll_region_bottom = super::usize_to_i32_sat(new_screen_lines);
        self.live_scroll_invalidated = true;
    }

    #[inline]
    pub(crate) fn on_reset(&mut self, screen_lines: usize) {
        self.abs_line_zero = 0;
        self.scroll_region_top = 0;
        self.scroll_region_bottom = super::usize_to_i32_sat(screen_lines);
        self.saw_reset = false;
        self.saw_clear_saved = false;
        self.saw_clear_all = false;
        self.saw_alt_clear_all = false;
        self.min_dirty_abs_line = 0;
        self.live_scroll_invalidated = true;
    }

    #[inline]
    pub(crate) fn reset_live_scroll_tracking(&mut self, cursor_abs_line: u64, screen_lines: usize) {
        self.min_dirty_abs_line = cursor_abs_line;
        self.live_scroll_invalidated = self.scroll_region_top != 0
            || self.scroll_region_bottom != super::usize_to_i32_sat(screen_lines);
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
/// and `modifyOtherKeys` state, DECSET 1016 SGR-Pixel mouse mode, East Asian Ambiguous width,
/// and accurate DEC 2026 DECRQM responses.
pub(crate) struct TermProxy<'a, T: EventListener> {
    pub(crate) term: &'a mut Term<T>,
    pub(crate) tracker: &'a mut AbsLineTracker,
    pub(crate) kbd: &'a mut KeyboardProtocolState,
    pub(crate) event_proxy: &'a super::EngineEventProxy,
    pub(crate) sync_update_active: bool,
    pub(crate) sgr_pixel_mouse: &'a mut bool,
    pub(crate) ambiguous_width: pawsh_core::AmbiguousWidth,
    cols: usize,
}

impl<'a, T: EventListener> TermProxy<'a, T> {
    #[inline]
    pub(crate) fn new(
        term: &'a mut Term<T>,
        tracker: &'a mut AbsLineTracker,
        kbd: &'a mut KeyboardProtocolState,
        event_proxy: &'a super::EngineEventProxy,
        sync_update_active: bool,
        sgr_pixel_mouse: &'a mut bool,
        ambiguous_width: pawsh_core::AmbiguousWidth,
    ) -> Self {
        let cols = term.columns();
        Self {
            term,
            tracker,
            kbd,
            event_proxy,
            sync_update_active,
            sgr_pixel_mouse,
            ambiguous_width,
            cols,
        }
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
        if c.is_ascii() {
            if self.term.grid().cursor.input_needs_wrap {
                self.input_slow(c);
                return;
            }
            self.term.input(c);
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
        self.term.input(c);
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
            let region_len =
                usize::try_from(self.tracker.scroll_region_bottom - self.tracker.scroll_region_top)
                    .unwrap_or(0);
            cmp::min(lines, region_len)
        } else {
            0
        };
        self.term.scroll_up(lines);
        self.record_primary_scroll_up(positions);
    }

    #[inline(always)]
    fn scroll_down(&mut self, lines: usize) {
        self.tracker.live_scroll_invalidated = true;
        self.term.scroll_down(lines);
    }

    #[inline(always)]
    fn insert_blank_lines(&mut self, lines: usize) {
        self.tracker.live_scroll_invalidated = true;
        self.term.insert_blank_lines(lines);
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
        self.tracker
            .note_cursor_line(self.term.grid().cursor.point.line);
    }

    #[inline(always)]
    fn clear_line(&mut self, mode: LineClearMode) {
        self.term.clear_line(mode);
    }

    #[inline(always)]
    fn clear_screen(&mut self, mode: ClearMode) {
        self.tracker.live_scroll_invalidated = true;
        match mode {
            ClearMode::All if !self.term.mode().contains(TermMode::ALT_SCREEN) => {
                // Mirror `alacritty_terminal::Grid::clear_viewport` exact scroll line count.
                let grid = self.term.grid();
                let screen_lines = grid.screen_lines();
                let end = Point::new(
                    Line(super::usize_to_i32_sat(screen_lines) - 1),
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
                self.tracker.saw_clear_all = true;
            }
            ClearMode::All => {
                self.term.clear_screen(mode);
                self.tracker.saw_alt_clear_all = true;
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
        self.kbd.reset();
        *self.sgr_pixel_mouse = false;
    }

    #[inline(always)]
    fn reverse_index(&mut self) {
        self.tracker.live_scroll_invalidated = true;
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
        match mode {
            PrivateMode::Named(NamedPrivateMode::ColumnMode) => {
                self.tracker.scroll_region_top = 0;
                self.tracker.scroll_region_bottom =
                    super::usize_to_i32_sat(self.term.screen_lines());
                self.tracker.live_scroll_invalidated = true;
            }
            PrivateMode::Named(NamedPrivateMode::SwapScreenAndSetRestoreCursor) => {
                self.kbd.set_alt_screen(true);
                self.tracker.live_scroll_invalidated = true;
            }
            PrivateMode::Named(NamedPrivateMode::Origin) => {
                self.tracker.live_scroll_invalidated = true;
            }
            PrivateMode::Named(NamedPrivateMode::SyncUpdate) => {
                self.sync_update_active = true;
            }
            PrivateMode::Named(NamedPrivateMode::SgrMouse | NamedPrivateMode::Utf8Mouse) => {
                *self.sgr_pixel_mouse = false;
            }
            PrivateMode::Unknown(1016) => {
                // Mouse coordinate encodings (1005/1006/1016) are mutually exclusive per xterm spec.
                *self.sgr_pixel_mouse = true;
                self.term
                    .unset_private_mode(PrivateMode::Named(NamedPrivateMode::SgrMouse));
                self.term
                    .unset_private_mode(PrivateMode::Named(NamedPrivateMode::Utf8Mouse));
                return;
            }
            _ => {}
        }
        self.term.set_private_mode(mode);
    }

    #[inline(always)]
    fn unset_private_mode(&mut self, mode: PrivateMode) {
        match mode {
            PrivateMode::Named(NamedPrivateMode::ColumnMode) => {
                self.tracker.scroll_region_top = 0;
                self.tracker.scroll_region_bottom =
                    super::usize_to_i32_sat(self.term.screen_lines());
                self.tracker.live_scroll_invalidated = true;
            }
            PrivateMode::Named(NamedPrivateMode::SwapScreenAndSetRestoreCursor) => {
                self.kbd.set_alt_screen(false);
                self.tracker.live_scroll_invalidated = true;
            }
            PrivateMode::Named(NamedPrivateMode::Origin) => {
                self.tracker.live_scroll_invalidated = true;
            }
            PrivateMode::Named(NamedPrivateMode::SyncUpdate) => {
                self.sync_update_active = false;
            }
            PrivateMode::Unknown(1016) => {
                *self.sgr_pixel_mouse = false;
                return;
            }
            _ => {}
        }
        self.term.unset_private_mode(mode);
    }

    #[inline(always)]
    fn report_private_mode(&mut self, mode: PrivateMode) {
        if matches!(mode, PrivateMode::Named(NamedPrivateMode::SyncUpdate)) {
            let state = if self.sync_update_active { 1u8 } else { 2u8 };
            self.event_proxy
                .push_raw_reply(format!("\x1b[?2026;{state}$y").into_bytes());
            return;
        }
        if matches!(mode, PrivateMode::Unknown(1016)) {
            let state = if *self.sgr_pixel_mouse { 1u8 } else { 2u8 };
            self.event_proxy
                .push_raw_reply(format!("\x1b[?1016;{state}$y").into_bytes());
            return;
        }
        self.term.report_private_mode(mode);
    }

    #[inline(always)]
    fn set_scrolling_region(&mut self, top: usize, bottom: Option<usize>) {
        self.tracker.live_scroll_invalidated = true;
        let screen_lines = self.term.screen_lines();
        let resolved_bottom = bottom.unwrap_or(screen_lines);
        if top < resolved_bottom {
            let screen_i32 = super::usize_to_i32_sat(screen_lines);
            let start = (super::usize_to_i32_sat(top) - 1).min(screen_i32);
            let end = super::usize_to_i32_sat(resolved_bottom).min(screen_i32);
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
        self.tracker.live_scroll_invalidated = true;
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

#[inline]
fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Tracks semantic shell [`CommandBlock`]s from OSC 133 A/B/C/D markers with a bounded
/// [`MAX_COMMAND_BLOCKS`] ring, collapse/expand counts, cached prompt mark coordinates,
/// and pending control events.
pub(crate) struct CommandBlockTracker {
    blocks: Vec<CommandBlock>,
    next_id: u64,
    collapsed_count: usize,
    pending_events: Vec<(CommandBlockId, Osc133Marker)>,
    leading_space_blocks: Vec<CommandBlockId>,
    cwd: Option<Arc<str>>,
    cwd_dirty: bool,
    active_prompt_has_b: bool,
    cached_prompt_marks: Arc<[PromptMark]>,
    prompt_marks_revision: u64,
    prompt_marks_dirty: bool,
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
            leading_space_blocks: Vec::new(),
            cwd: None,
            cwd_dirty: false,
            active_prompt_has_b: false,
            cached_prompt_marks: empty_prompt_marks(),
            prompt_marks_revision: 0,
            prompt_marks_dirty: false,
        }
    }

    #[inline]
    fn mark_prompt_marks_dirty(&mut self) {
        self.prompt_marks_dirty = true;
        self.prompt_marks_revision = self.prompt_marks_revision.saturating_add(1);
    }

    pub(crate) fn clear(&mut self) {
        let had_blocks = !self.blocks.is_empty();
        self.blocks.clear();
        self.collapsed_count = 0;
        self.pending_events.clear();
        self.leading_space_blocks.clear();
        self.active_prompt_has_b = false;
        self.cached_prompt_marks = empty_prompt_marks();
        self.prompt_marks_dirty = false;
        if had_blocks {
            self.prompt_marks_revision = self.prompt_marks_revision.saturating_add(1);
        }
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
        F: FnOnce(u64, u16, u64, u16) -> (String, bool),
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
                            self.mark_prompt_marks_dirty();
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
                self.mark_prompt_marks_dirty();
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
                    self.mark_prompt_marks_dirty();
                    id
                };
                self.active_prompt_has_b = true;
                self.pending_events.push((id, marker));
                Some(id)
            }
            Osc133Marker::CommandExecuted => {
                let (id, started_with_space) = if let Some(last) = self.blocks.last_mut()
                    && last.state == CommandBlockState::Prompting
                {
                    let (extracted, grid_leading_space) = extract_cmd(
                        last.command_start_abs_line,
                        last.command_start_col,
                        cursor_abs_line,
                        cursor_col,
                    );
                    let leading_space = if extracted.is_empty() {
                        let space = cmdline_hint.as_deref().is_some_and(|s| s.starts_with(' '));
                        last.command_text = cmdline_hint.map_or_default(|s| s.trim().to_string());
                        space
                    } else {
                        last.command_text = extracted;
                        grid_leading_space
                    };
                    last.output_start_abs_line = Some(if cursor_col > 0 {
                        cursor_abs_line.saturating_add(1)
                    } else {
                        cursor_abs_line
                    });
                    last.state = CommandBlockState::Running;
                    last.started_at_unix_ms = now;
                    (last.id, leading_space)
                } else {
                    // Shell emitted `C` directly without `A`/`B`.
                    let leading_space = cmdline_hint.as_deref().is_some_and(|s| s.starts_with(' '));
                    let id = self.alloc_block_id();
                    self.blocks.push(CommandBlock {
                        id,
                        prompt_start_abs_line: cursor_abs_line,
                        command_start_abs_line: cursor_abs_line,
                        command_start_col: 0,
                        output_start_abs_line: Some(cursor_abs_line),
                        end_abs_line: None,
                        command_text: cmdline_hint.map_or_default(|s| s.trim().to_string()),
                        cwd: self.cwd.as_deref().map(ToOwned::to_owned),
                        state: CommandBlockState::Running,
                        started_at_unix_ms: now,
                        finished_at_unix_ms: None,
                        duration_ms: None,
                        collapsed: false,
                    });
                    self.enforce_cap();
                    (id, leading_space)
                };
                if started_with_space {
                    self.leading_space_blocks.push(id);
                }
                self.active_prompt_has_b = false;
                self.mark_prompt_marks_dirty();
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
                self.mark_prompt_marks_dirty();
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

    /// Returns `true` if `id`'s raw entered command line began with an ASCII space `' '`
    /// (used by Pawsh's command history `ignore_space_prefix` privacy control).
    #[inline]
    pub(crate) fn block_started_with_space(&self, id: CommandBlockId) -> bool {
        self.leading_space_blocks
            .binary_search_by_key(&id.0, |b| b.0)
            .is_ok()
    }

    fn prune_leading_space_markers(&mut self) {
        if let Some(first_id) = self.blocks.first().map(|b| b.id.0) {
            let drop_n = self
                .leading_space_blocks
                .partition_point(|b| b.0 < first_id);
            if drop_n > 0 {
                self.leading_space_blocks.drain(..drop_n);
            }
        } else {
            self.leading_space_blocks.clear();
        }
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
            self.mark_prompt_marks_dirty();
            self.prune_leading_space_markers();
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
            self.mark_prompt_marks_dirty();
            self.prune_leading_space_markers();
        }
    }

    /// Returns `true` if any OSC 133 markers have been observed in this session.
    #[inline]
    pub(crate) fn has_osc133(&self) -> bool {
        !self.blocks.is_empty()
    }

    /// Monotonic revision bumped whenever prompt mark coordinates or statuses change.
    #[inline]
    pub(crate) fn prompt_marks_revision(&self) -> u64 {
        self.prompt_marks_revision
    }

    /// Returns a cached `Arc<[PromptMark]>` of all tracked OSC 133 prompt marks (rebuilt lazily
    /// only when blocks change; O(1) `Arc::clone` on steady-state frames).
    pub(crate) fn prompt_marks_arc(&mut self) -> Arc<[PromptMark]> {
        if self.prompt_marks_dirty {
            self.cached_prompt_marks = self.build_prompt_marks_arc();
            self.prompt_marks_dirty = false;
        }
        Arc::clone(&self.cached_prompt_marks)
    }

    /// Read-only snapshot of prompt marks for `&self` callers (reuses cached `Arc` when clean).
    pub(crate) fn prompt_marks_snapshot(&self) -> Arc<[PromptMark]> {
        if self.prompt_marks_dirty {
            self.build_prompt_marks_arc()
        } else {
            Arc::clone(&self.cached_prompt_marks)
        }
    }

    fn build_prompt_marks_arc(&self) -> Arc<[PromptMark]> {
        if self.blocks.is_empty() {
            return empty_prompt_marks();
        }
        let mut marks: Vec<PromptMark> = Vec::with_capacity(self.blocks.len());
        for block in &self.blocks {
            let status = prompt_mark_status_for(block.state);
            let abs_line = block.prompt_start_abs_line;
            if let Some(last) = marks.last_mut()
                && last.abs_line == abs_line
            {
                last.status = status;
            } else {
                marks.push(PromptMark { abs_line, status });
            }
        }
        Arc::from(marks)
    }

    /// Returns `true` if at least one tracked OSC 133 prompt row lies within retained scrollback
    /// (`prompt_start_abs_line >= oldest_retained`).
    #[inline]
    pub(crate) fn has_retained_prompts(&self, oldest_retained: u64) -> bool {
        self.blocks
            .iter()
            .rev()
            .any(|b| b.prompt_start_abs_line >= oldest_retained)
    }

    /// Locates the nearest previous retained OSC 133 prompt mark strictly above `current_abs_top`.
    pub(crate) fn prev_prompt_target(
        &self,
        current_abs_top: u64,
        oldest_retained: u64,
    ) -> Option<(CommandBlockId, u64)> {
        self.blocks
            .iter()
            .rev()
            .find(|b| {
                b.prompt_start_abs_line >= oldest_retained
                    && b.prompt_start_abs_line < current_abs_top
            })
            .map(|b| (b.id, b.prompt_start_abs_line))
    }

    /// Locates the nearest next retained OSC 133 prompt mark strictly below `current_abs_top`.
    pub(crate) fn next_prompt_target(
        &self,
        current_abs_top: u64,
        oldest_retained: u64,
    ) -> Option<(CommandBlockId, u64)> {
        self.blocks
            .iter()
            .find(|b| {
                b.prompt_start_abs_line >= oldest_retained
                    && b.prompt_start_abs_line > current_abs_top
            })
            .map(|b| (b.id, b.prompt_start_abs_line))
    }

    /// Returns the most recently completed (`Finished`) command block (ignoring spurious blank
    /// `C`/`D` blocks that had neither command text nor any output lines).
    pub(crate) fn last_completed_block(&self) -> Option<&CommandBlock> {
        self.blocks.iter().rev().find(|b| {
            matches!(b.state, CommandBlockState::Finished { .. })
                && (!b.command_text.trim().is_empty() || b.output_start_abs_line.is_some())
        })
    }

    /// Returns the most recently executed (`Running` or `Finished`) command block that has
    /// non-empty command text (from `B..C` or `cmdline` hint).
    pub(crate) fn last_executed_block(&self) -> Option<&CommandBlock> {
        self.blocks.iter().rev().find(|b| {
            !matches!(b.state, CommandBlockState::Prompting) && !b.command_text.trim().is_empty()
        })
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
            self.prune_leading_space_markers();
        }
    }
}

#[inline]
const fn prompt_mark_status_for(state: CommandBlockState) -> PromptMarkStatus {
    match state {
        CommandBlockState::Running => PromptMarkStatus::Running,
        CommandBlockState::Finished { exit_code: Some(0) } => PromptMarkStatus::Success,
        CommandBlockState::Finished { exit_code: Some(_) } => PromptMarkStatus::Failed,
        CommandBlockState::Prompting | CommandBlockState::Finished { exit_code: None } => {
            PromptMarkStatus::Neutral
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
    if trimmed.is_empty() || looks_like_root_prompt_segment(trimmed) {
        return true;
    }
    // Single-token root host prompts such as `alpine# `, `openwrt# `, `prod-01# `.
    !prefix.ends_with(' ')
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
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

/// Parses Oh-My-Zsh `robbyrussell`-style prompts (`➜  ~ cmd`, `➜  proj git:(main) cmd`,
/// `➜  proj git:(main) ✗ cmd`), returning the byte offset immediately after the prompt prefix
/// (where user command input begins).
fn parse_robbyrussell_prompt_end(line: &str, after_arrow: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut pos = after_arrow;
    // Skip spaces between `➜` and the directory segment.
    while pos < len && bytes[pos] == b' ' {
        pos += 1;
    }
    if pos >= len {
        return None;
    }

    // Consume directory segment token (must be terminated by whitespace).
    let dir_start = pos;
    while pos < len && !bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    if pos == dir_start || pos >= len {
        return None;
    }
    if line[..pos].chars().count() > MAX_HEURISTIC_PROMPT_CHARS {
        return None;
    }
    while pos < len && bytes[pos] == b' ' {
        pos += 1;
    }

    // Optional VCS status tag: `git:(branch)`, `hg:(branch)`, `svn:(rev)` followed by space.
    let rem = &line[pos..];
    if rem.starts_with("git:(") || rem.starts_with("hg:(") || rem.starts_with("svn:(") {
        let mut vcs_end = pos;
        while vcs_end < len && !bytes[vcs_end].is_ascii_whitespace() {
            vcs_end += 1;
        }
        if vcs_end < len && line[..vcs_end].chars().count() <= MAX_HEURISTIC_PROMPT_CHARS {
            pos = vcs_end;
            while pos < len && bytes[pos] == b' ' {
                pos += 1;
            }
        }
    }

    // Optional dirty indicator (`✗ `, `✘ `, `⚡ `) followed by space.
    for dirty in ["✗ ", "✘ ", "⚡ "] {
        if line[pos..].starts_with(dirty)
            && line[..pos + dirty.len()].chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
        {
            pos += dirty.len();
            while pos < len && bytes[pos] == b' ' {
                pos += 1;
            }
            break;
        }
    }

    Some(pos)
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

    for delim in ["❯ ", "λ ", "› ", "» ", "➔ ", "➤ ", "▶ ", "▸ "] {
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
            let after_arrow = idx + "➜ ".len();
            if line[after_arrow..].starts_with(' ') {
                if let Some(after) = parse_robbyrussell_prompt_end(line, after_arrow) {
                    // Use `after` for both prefix-end and input-start so CWD hint extraction sees
                    // the directory segment between `➜  ` and the command.
                    record(after, after);
                }
            } else {
                record(idx, after_arrow);
            }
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

    // Fallback for weaker `→ ` arrow prompts (avoid stealing splits from `main → origin ❯ cmd`).
    if best.is_none()
        && let Some(idx) = line.find("→ ")
    {
        let prefix = &line[..idx];
        if prefix.chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
            && !looks_like_interactive_or_non_shell_prefix(prefix, true)
        {
            best = Some((idx, idx + "→ ".len()));
        }
    }

    // Fallback for Powerline / Agnoster / Powerlevel10k segmented prompts (`user@host  ~  cmd`):
    // pick the LAST Powerline terminator within `MAX_HEURISTIC_PROMPT_CHARS`.
    if best.is_none() {
        let mut last_pl: Option<(usize, usize)> = None;
        for delim in ["\u{e0b0} ", "\u{e0b4} ", "\u{e0b8} ", "\u{e0bc} "] {
            for (idx, _) in line.match_indices(delim) {
                let prefix = &line[..idx];
                if prefix.chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
                    && !looks_like_interactive_or_non_shell_prefix(prefix, true)
                    && last_pl.is_none_or(|(prev_idx, _)| idx > prev_idx)
                {
                    last_pl = Some((idx, idx + delim.len()));
                }
            }
        }
        best = last_pl;
    }

    best
}

/// Returns `true` when `line` resembles the upper header line of a multi-line shell prompt
/// (e.g. Starship `~/app on  main`, Powerlevel10k `╭─ user@host ~/proj`, Kali `┌──(u㉿h)-[~]`).
pub(crate) fn looks_like_multiline_prompt_header(prev_line: &str, cur_prefix: &str) -> bool {
    let trimmed_prev = prev_line.trim();
    if trimmed_prev.is_empty() || trimmed_prev.chars().count() > MAX_HEURISTIC_PROMPT_CHARS {
        return false;
    }
    let cur_t = cur_prefix.trim();
    if cur_t.chars().count() > 16 {
        return false;
    }
    let cur_has_multiline_marker = cur_t.is_empty()
        || cur_t.contains(['╰', '└', '❯', '➜', 'λ', '›', '»'])
        || matches!(cur_t, "$" | "#" | "%" | ">");
    if !cur_has_multiline_marker {
        return false;
    }
    cur_t.contains(['╰', '└'])
        || trimmed_prev.contains(['┌', '╭', '@', '\u{e0b0}', '\u{e0b4}'])
        || trimmed_prev.contains(" on ")
        || trimmed_prev.contains(" in ")
        || trimmed_prev.contains("git:")
        || trimmed_prev.chars().any(is_nerd_font_icon)
}

/// Extracts the primary executable and first non-flag subcommand token from a command line,
/// skipping leading `KEY=VAL` environment assignments and common wrappers (`sudo`, `env`, `time`).
fn parse_command_head(cmd: &str) -> Option<(&str, Option<&str>, bool)> {
    let mut iter = cmd.split_whitespace();
    let mut saw_sudo_shell = false;
    while let Some(tok) = iter.next() {
        // Skip leading `KEY=VAL` assignments.
        if let Some((k, _)) = tok.split_once('=')
            && !k.is_empty()
            && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            continue;
        }
        let base = tok.rsplit(['/', '\\']).next().unwrap_or(tok);
        if base.eq_ignore_ascii_case("sudo") {
            let mut next_tok = iter.next();
            while let Some(arg) = next_tok {
                if arg == "-i" || arg == "-s" || arg == "--login" || arg == "--shell" {
                    saw_sudo_shell = true;
                    next_tok = iter.next();
                } else if matches!(arg, "-u" | "-g" | "-C" | "-n" | "-p" | "-h") {
                    let _ = iter.next();
                    next_tok = iter.next();
                } else if arg.starts_with('-') {
                    next_tok = iter.next();
                } else {
                    let sub_base = arg.rsplit(['/', '\\']).next().unwrap_or(arg);
                    let first_sub = iter.find(|t| !t.starts_with('-'));
                    return Some((sub_base, first_sub, saw_sudo_shell));
                }
            }
            return saw_sudo_shell.then_some(("sudo", None, true));
        }
        if matches!(
            base.to_ascii_lowercase().as_str(),
            "env" | "time" | "command" | "exec" | "nice"
        ) {
            continue;
        }
        let first_sub = iter.find(|t| !t.starts_with('-'));
        return Some((base, first_sub, saw_sudo_shell));
    }
    None
}

/// Returns `true` when `cmd` is an interactive remote or WSL session launcher (`ssh`, `mosh`,
/// `telnet`, `wsl`, `docker exec`, `podman exec`, `kubectl exec`) run inside a local terminal.
pub fn is_interactive_remote_command(cmd: &str) -> bool {
    let Some((exe, sub, _)) = parse_command_head(cmd) else {
        return false;
    };
    let lower = exe.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "ssh" | "ssh.exe" | "mosh" | "slogin" | "telnet" | "telnet.exe" | "wsl" | "wsl.exe"
    ) {
        return true;
    }
    if matches!(
        lower.as_str(),
        "docker" | "docker.exe" | "podman" | "podman.exe" | "kubectl" | "kubectl.exe"
    ) && sub.is_some_and(|s| s.eq_ignore_ascii_case("exec") || s.eq_ignore_ascii_case("attach"))
    {
        return true;
    }
    false
}

/// Returns `true` when `cmd` launches an interactive remote session or nested subshell where the
/// outer shell's OSC 133 `Running` block remains active while an inner prompt is displayed.
pub fn is_interactive_subshell_command(cmd: &str) -> bool {
    if is_interactive_remote_command(cmd) {
        return true;
    }
    let Some((exe, _, saw_sudo_shell)) = parse_command_head(cmd) else {
        return false;
    };
    if saw_sudo_shell {
        return true;
    }
    matches!(
        exe.to_ascii_lowercase().as_str(),
        "su" | "bash" | "zsh" | "fish" | "sh" | "dash" | "ash" | "tmux" | "screen"
    )
}

/// Extracts a best-effort local/remote CWD hint directly from a shell prompt prefix (never inspecting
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

    // Case B: Unix `user@host:~/path` or `user@host:/path` (including bracketed `[user@host:~/path]`).
    if let Some(colon_idx) = trimmed.rfind(':') {
        let after_colon = &trimmed[colon_idx + 1..];
        if after_colon.starts_with('~') || after_colon.starts_with('/') {
            let raw_cand = after_colon.split_whitespace().next().unwrap_or("");
            let candidate = raw_cand.trim_end_matches(|c: char| {
                matches!(c, ']' | ')' | '$' | '#' | '%' | '>' | ':') || is_nerd_font_icon(c)
            });
            if !candidate.is_empty() && !candidate.contains("...") {
                return Some(candidate.to_string());
            }
            return None;
        }
    }

    // Case C: Standalone Unix path token (e.g. `user@mac ~ `, `[user@host ~]`,
    // `[root@host /etc/nginx]`, `┌──(user㉿kali)-[~]`, `user@host  ~/app `).
    for tok in trimmed.split_whitespace().rev() {
        if tok.starts_with("git:")
            || tok.starts_with("hg:")
            || tok.starts_with("svn:")
            || (tok.starts_with('(') && tok.ends_with(')'))
        {
            continue;
        }
        let inner = if let Some(lbr) = tok.rfind('[')
            && let Some(rbr) = tok[lbr + 1..].find(']')
        {
            &tok[lbr + 1..lbr + 1 + rbr]
        } else {
            tok
        };
        let cleaned = inner
            .trim_start_matches(|c: char| matches!(c, '[' | '(') || is_nerd_font_icon(c))
            .trim_end_matches(|c: char| {
                matches!(c, ']' | ')' | '$' | '#' | '%' | '>' | ':') || is_nerd_font_icon(c)
            });
        if (cleaned == "~" || cleaned.starts_with("~/") || cleaned.starts_with('/'))
            && !cleaned.contains("...")
        {
            return Some(cleaned.to_string());
        }
    }

    None
}

#[cfg(test)]
mod simd_tests {
    use super::{
        GroundMatch, GroundScanResult, find_next_ground_trigger, find_next_ground_trigger_scalar,
    };

    #[test]
    fn ground_trigger_simd_matches_scalar_across_all_alignments_and_edge_cases() {
        let triggers: &[(&[u8], GroundMatch)] = &[
            (b"\x1b]", GroundMatch::Osc),
            (b"\x1b_", GroundMatch::Apc),
            (b"\x1bP", GroundMatch::Dcs),
            (b"\x1b[16t", GroundMatch::Csi16t),
        ];

        // Every trigger at every alignment offset 0..=80, with and without trailing padding.
        for &(needle, expected_kind) in triggers {
            for offset in 0..=80 {
                for tail_pad in [0usize, 1, 3, 5, 16, 32, 40] {
                    let mut buf = vec![b'a'; offset];
                    buf.extend_from_slice(needle);
                    buf.resize(buf.len() + tail_pad, b'z');
                    let got = find_next_ground_trigger(&buf);
                    let oracle = find_next_ground_trigger_scalar(&buf, 0);
                    assert_eq!(got, GroundScanResult::Match(offset, expected_kind));
                    assert_eq!(got, oracle);
                }
            }
        }

        // Trailing partial prefixes at every buffer length 0..=80.
        for &(suffix, expected_len) in &[
            (&b"\x1b"[..], 1usize),
            (&b"\x1b["[..], 2),
            (&b"\x1b[1"[..], 3),
            (&b"\x1b[16"[..], 4),
        ] {
            for prefix_len in 0..=80 {
                let mut buf = vec![b'x'; prefix_len];
                buf.extend_from_slice(suffix);
                assert_eq!(
                    find_next_ground_trigger(&buf),
                    GroundScanResult::TrailingPrefix(expected_len),
                    "prefix_len={prefix_len}, suffix={suffix:?}"
                );
                assert_eq!(
                    find_next_ground_trigger(&buf),
                    find_next_ground_trigger_scalar(&buf, 0)
                );
            }
        }

        // Heavy SGR + false-positive `\x1b[22t` + consecutive ESCs (`\x1b\x1b]`) inside same 32-byte lane.
        for prefix_len in 0..=40 {
            let mut buf = vec![b' '; prefix_len];
            buf.extend_from_slice(
                b"\x1b[38;2;255;128;0m\x1b[22t\x1b\x1b]133;A\x07tail_padding_bytes",
            );
            let got = find_next_ground_trigger(&buf);
            let oracle = find_next_ground_trigger_scalar(&buf, 0);
            assert_eq!(got, oracle, "mismatch at prefix_len={prefix_len}");
            assert_eq!(
                got,
                GroundScanResult::Match(prefix_len + 23, GroundMatch::Osc)
            );
        }

        // Pure heavy SGR stream (no intercepted triggers).
        let sgr_only =
            b"\x1b[1;38;2;10;20;30mhello\x1b[0m\x1b[22t\x1b[15t\x1b[17t\x1b[99;1H".repeat(8);
        assert_eq!(find_next_ground_trigger(&sgr_only), GroundScanResult::None);
        assert_eq!(
            find_next_ground_trigger_scalar(&sgr_only, 0),
            GroundScanResult::None
        );
    }
}
