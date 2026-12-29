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

mod heuristics;
mod parser;
mod reflow;
mod scanner;
mod term_proxy;
mod tracker;

#[cfg(test)]
mod tests;

use pawsh_core::{CommandBlockId, Osc133Marker, TerminalNotification, TerminalProgress};

pub(crate) use heuristics::{
    extract_cwd_hint_from_prompt_prefix, find_heuristic_prompt_split,
    looks_like_multiline_prompt_header,
};
pub use heuristics::{is_interactive_remote_command, is_interactive_subshell_command};
pub(crate) use parser::{KeyboardProtocolState, NotificationAssembler};
pub(crate) use reflow::{PreAltPrimaryState, ReflowAnchorSet};
pub(crate) use scanner::OscScanner;
pub(crate) use term_proxy::{
    AbsLineTracker, DIRTY_VIEWPORT_ROW, PromptCommandCaptureState, TermProxy,
};
pub use term_proxy::{char_display_width, is_ambiguous_wide_char};
pub(crate) use tracker::{CommandBlockTracker, format_duration_compact};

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
