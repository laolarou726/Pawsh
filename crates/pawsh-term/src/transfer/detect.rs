//! Chunk-boundary-safe streaming detector for ZMODEM (`**\x18B00...`, `**\x18B01...`,
//! `ZBIN`, `ZBIN32`) and trzsz (`::TRZSZ:TRANSFER:...`) start sequences in terminal output.
//!
//! Guarantees:
//! - Works across arbitrary 1-byte or multi-kilobyte PTY/TCP/SSH chunk boundaries.
//! - Zero allocations and SIMD-fast (`memchr2`) passthrough when normal output contains no
//!   potential introducer bytes (`*` or `:`).
//! - Verifies full ZMODEM CRC-16/CRC-32 checksums and strict trzsz header grammar before
//!   triggering, eliminating false positives on normal terminal output.
//! - Enforces a bounded candidate timeout ([`DETECT_CANDIDATE_TIMEOUT`]) so stray/partial
//!   introducer bytes are flushed back to the terminal engine and can NEVER wedge rendering.

use std::time::{Duration, Instant};

use crate::transfer::zmodem_codec::{
    ZBIN, ZBIN32, ZDLE, ZHEX, ZPAD, ZmodemEncoding, ZmodemFrame, ZmodemFrameType,
    try_parse_complete_zmodem_frame,
};
use crate::transfer::{TransferDirection, TransferProtocol};

/// Maximum time a partial candidate prefix (`*`, `**\x18...`, `::TRZSZ:...`) may wait for
/// completing bytes before being flushed back to the terminal engine verbatim.
pub const DETECT_CANDIDATE_TIMEOUT: Duration = Duration::from_millis(300);

/// Hard cap on buffered bytes while parsing a candidate ZMODEM start header.
const MAX_ZMODEM_CANDIDATE_BYTES: usize = 40;

/// Hard cap on buffered bytes while parsing a candidate `::TRZSZ:TRANSFER:...` line.
const MAX_TRZSZ_CANDIDATE_BYTES: usize = 160;

/// Literal prefix introducing a trzsz transfer session.
const TRZSZ_PREFIX: &[u8] = b"::TRZSZ:TRANSFER:";

/// Mode advertised in a `::TRZSZ:TRANSFER:<mode>:<version>:<unique_id>` introducer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrzszMode {
    /// Remote `trz` wants to receive files (local client uploads files).
    UploadFiles,
    /// Remote `trz -d` wants to receive directories and files (local client uploads trees).
    UploadDir,
    /// Remote `tsz` / `tsz -d` wants to send files/directories (local client downloads).
    Download,
}

/// Parsed metadata from a `::TRZSZ:TRANSFER:<mode>:<version>:<unique_id>` magic header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrzszMagic {
    pub mode: TrzszMode,
    pub version: String,
    pub unique_id: String,
    pub is_windows: bool,
}

/// Trigger payload emitted when [`TransferDetector`] recognizes a validated transfer header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedTransfer {
    pub protocol: TransferProtocol,
    pub direction: TransferDirection,
    pub allow_directories: bool,
    /// Remaining unread wire bytes from the chunk right after the matched header (for trzsz)
    /// or trailing bytes following the ZMODEM start frame.
    pub initial_wire_bytes: Vec<u8>,
    pub zmodem_frame: Option<ZmodemFrame>,
    pub trzsz_magic: Option<TrzszMagic>,
}

/// Output produced by [`TransferDetector::feed`] or [`TransferDetector::flush_expired`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DetectResult {
    /// Bytes guaranteed not to be part of an active transfer header; feed to `TerminalEngine`.
    pub passthrough: Vec<u8>,
    /// Validated transfer trigger, if detected in this chunk.
    pub detected: Option<DetectedTransfer>,
    /// Deadline at which buffered candidate bytes must be flushed if no more bytes arrive.
    pub pending_deadline: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CandidateKind {
    None,
    Zmodem,
    Trzsz,
}

/// Stateful streaming detector for ZMODEM and trzsz magic sequences.
#[derive(Clone, Debug)]
pub struct TransferDetector {
    kind: CandidateKind,
    buf: Vec<u8>,
    /// Reusable scratch buffer for [`Self::reject_head_and_rescan`] so rejecting false-positive
    /// candidate prefixes never frees and reallocates `self.buf`.
    rescan_scratch: Vec<u8>,
    started_at: Option<Instant>,
    timeout: Duration,
}

impl Default for TransferDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferDetector {
    /// Creates a new detector with the default [`DETECT_CANDIDATE_TIMEOUT`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_timeout(DETECT_CANDIDATE_TIMEOUT)
    }

    /// Creates a new detector with a custom candidate expiration timeout (useful in tests).
    #[must_use]
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            kind: CandidateKind::None,
            buf: Vec::new(),
            rescan_scratch: Vec::new(),
            started_at: None,
            timeout,
        }
    }

    /// Returns `true` when no partial candidate bytes are currently buffered.
    #[inline]
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.kind == CandidateKind::None && self.buf.is_empty()
    }

    /// Returns the instant at which currently buffered partial candidate bytes expire.
    #[inline]
    #[must_use]
    pub fn pending_deadline(&self) -> Option<Instant> {
        self.started_at.map(|t| t + self.timeout)
    }

    /// Clears all buffered candidate state (called when hijacking or resetting a stream).
    pub fn reset(&mut self) {
        self.kind = CandidateKind::None;
        self.buf.clear();
        self.started_at = None;
    }

    /// Flushes buffered partial candidate bytes if `now` has reached the candidate timeout.
    pub fn flush_expired(&mut self, now: Instant) -> Vec<u8> {
        let Some(started) = self.started_at else {
            return Vec::new();
        };
        if now.saturating_duration_since(started) >= self.timeout {
            self.kind = CandidateKind::None;
            self.started_at = None;
            return std::mem::take(&mut self.buf);
        }
        Vec::new()
    }

    /// Fast-path check: returns `true` if `chunk` can bypass [`Self::feed`] completely with
    /// zero allocations.
    ///
    /// Uses SIMD `memchr2` to jump between `*` (`ZPAD`) and `:` bytes and verifies with bounded
    /// 2-byte lookahead that no ZMODEM (`*\x18`, `**\x18`), trzsz (`::T...`), or trailing
    /// chunk-boundary partial prefix (`*`, `**`, `:`, `::`) is present. Common terminal output
    /// containing single `:` (timestamps, SGR subparams `\x1b[4:3m`, statuslines), `::foo` (Rust),
    /// or `*` / `/** */` comments bypasses with zero copies!
    #[inline]
    #[must_use]
    pub fn can_bypass_fast(&self, chunk: &[u8]) -> bool {
        if !self.is_idle() {
            return false;
        }
        let mut i = 0usize;
        while let Some(rel) = memchr::memchr2(ZPAD, b':', &chunk[i..]) {
            let pos = i + rel;
            if chunk[pos] == ZPAD {
                match chunk.get(pos + 1) {
                    None | Some(&ZDLE) => return false,
                    Some(&ZPAD) => match chunk.get(pos + 2) {
                        None | Some(&ZDLE) => return false,
                        Some(&ZPAD) => i = pos + 1,
                        Some(_) => i = pos + 2,
                    },
                    Some(_) => i = pos + 1,
                }
            } else {
                match chunk.get(pos + 1) {
                    None => return false,
                    Some(&b':') => match chunk.get(pos + 2) {
                        None | Some(&b'T') => return false,
                        Some(&b':') => i = pos + 1,
                        Some(_) => i = pos + 2,
                    },
                    Some(_) => i = pos + 1,
                }
            }
        }
        true
    }

    /// Processes `chunk` at timestamp `now`, returning safe `passthrough` bytes and any
    /// validated [`DetectedTransfer`].
    pub fn feed(&mut self, chunk: &[u8], now: Instant) -> DetectResult {
        let mut out = DetectResult::default();
        if !self.buf.is_empty()
            && self
                .started_at
                .is_some_and(|t| now.saturating_duration_since(t) >= self.timeout)
        {
            out.passthrough.extend_from_slice(&self.buf);
            self.reset();
        }

        let mut i = 0usize;
        while i < chunk.len() {
            if self.kind == CandidateKind::None {
                let slice = &chunk[i..];
                let Some(rel) = memchr::memchr2(ZPAD, b':', slice) else {
                    out.passthrough.extend_from_slice(slice);
                    break;
                };
                if rel > 0 {
                    out.passthrough.extend_from_slice(&slice[..rel]);
                }
                i += rel;
                let trigger = chunk[i];
                self.kind = if trigger == ZPAD {
                    CandidateKind::Zmodem
                } else {
                    CandidateKind::Trzsz
                };
                self.buf.clear();
                self.buf.push(trigger);
                self.started_at = Some(now);
                i += 1;
                continue;
            }

            let byte = chunk[i];
            self.buf.push(byte);
            i += 1;

            match self.kind {
                CandidateKind::Zmodem => match eval_zmodem_candidate(&self.buf) {
                    CandidateEval::NeedMore => {}
                    CandidateEval::Match {
                        frame,
                        consumed_len,
                    } => {
                        let direction = match frame.frame_type {
                            ZmodemFrameType::RqInit => TransferDirection::Download,
                            ZmodemFrameType::RInit => TransferDirection::Upload,
                            _ => {
                                // Only ZRQINIT / ZRINIT trigger a fresh transfer session.
                                self.reject_head_and_rescan(&mut out.passthrough, now);
                                continue;
                            }
                        };
                        let mut initial_wire = Vec::new();
                        if consumed_len < self.buf.len() {
                            initial_wire.extend_from_slice(&self.buf[consumed_len..]);
                        }
                        if i < chunk.len() {
                            initial_wire.extend_from_slice(&chunk[i..]);
                        }
                        self.reset();
                        out.detected = Some(DetectedTransfer {
                            protocol: TransferProtocol::Zmodem,
                            direction,
                            allow_directories: false,
                            initial_wire_bytes: initial_wire,
                            zmodem_frame: Some(frame),
                            trzsz_magic: None,
                        });
                        out.pending_deadline = None;
                        return out;
                    }
                    CandidateEval::Reject => {
                        self.reject_head_and_rescan(&mut out.passthrough, now);
                    }
                },
                CandidateKind::Trzsz => match eval_trzsz_candidate(&self.buf) {
                    TrzszEval::NeedMore => {}
                    TrzszEval::Match(magic) => {
                        let (direction, allow_directories) = match magic.mode {
                            TrzszMode::UploadFiles => (TransferDirection::Upload, false),
                            TrzszMode::UploadDir => (TransferDirection::Upload, true),
                            TrzszMode::Download => (TransferDirection::Download, true),
                        };
                        let initial_wire = if i < chunk.len() {
                            chunk[i..].to_vec()
                        } else {
                            Vec::new()
                        };
                        self.reset();
                        out.detected = Some(DetectedTransfer {
                            protocol: TransferProtocol::Trzsz,
                            direction,
                            allow_directories,
                            initial_wire_bytes: initial_wire,
                            zmodem_frame: None,
                            trzsz_magic: Some(magic),
                        });
                        out.pending_deadline = None;
                        return out;
                    }
                    TrzszEval::Reject => {
                        self.reject_head_and_rescan(&mut out.passthrough, now);
                    }
                },
                CandidateKind::None => {}
            }
        }

        out.pending_deadline = self.pending_deadline();
        out
    }

    /// Emits the first byte of a rejected candidate buffer to `passthrough` and re-evaluates
    /// any remaining buffered bytes so overlapping prefixes (e.g., `***\x18B00...` or
    /// `:::TRZSZ:TRANSFER:...`) are never skipped.
    fn reject_head_and_rescan(&mut self, passthrough: &mut Vec<u8>, now: Instant) {
        self.rescan_scratch.clear();
        std::mem::swap(&mut self.buf, &mut self.rescan_scratch);
        self.kind = CandidateKind::None;
        self.started_at = None;
        if self.rescan_scratch.is_empty() {
            return;
        }
        passthrough.push(self.rescan_scratch[0]);
        let mut idx = 1usize;
        while idx < self.rescan_scratch.len() {
            let slice = &self.rescan_scratch[idx..];
            let Some(rel) = memchr::memchr2(ZPAD, b':', slice) else {
                passthrough.extend_from_slice(slice);
                self.rescan_scratch.clear();
                return;
            };
            if rel > 0 {
                passthrough.extend_from_slice(&slice[..rel]);
            }
            idx += rel;
            let candidate = &self.rescan_scratch[idx..];
            let kind = if candidate[0] == ZPAD {
                CandidateKind::Zmodem
            } else {
                CandidateKind::Trzsz
            };
            let keep = match kind {
                CandidateKind::Zmodem => {
                    !matches!(eval_zmodem_candidate(candidate), CandidateEval::Reject)
                }
                CandidateKind::Trzsz => {
                    !matches!(eval_trzsz_candidate(candidate), TrzszEval::Reject)
                }
                CandidateKind::None => false,
            };
            if keep {
                self.kind = kind;
                self.buf.extend_from_slice(candidate);
                self.started_at = Some(now);
                self.rescan_scratch.clear();
                return;
            }
            passthrough.push(self.rescan_scratch[idx]);
            idx += 1;
        }
        self.rescan_scratch.clear();
    }
}

enum CandidateEval {
    NeedMore,
    Match {
        frame: ZmodemFrame,
        consumed_len: usize,
    },
    Reject,
}

fn eval_zmodem_candidate(buf: &[u8]) -> CandidateEval {
    if buf.is_empty() || buf[0] != ZPAD {
        return CandidateEval::Reject;
    }
    if buf.len() > MAX_ZMODEM_CANDIDATE_BYTES {
        return CandidateEval::Reject;
    }

    // Allow 1 or 2 leading ZPAD (`*`) bytes before ZDLE (`0x18`).
    let zdle_idx = if buf.len() == 1 {
        return CandidateEval::NeedMore;
    } else if buf[1] == ZDLE {
        1
    } else if buf[1] == ZPAD {
        if buf.len() == 2 {
            return CandidateEval::NeedMore;
        }
        if buf[2] == ZDLE {
            2
        } else {
            return CandidateEval::Reject;
        }
    } else {
        return CandidateEval::Reject;
    };

    let enc_idx = zdle_idx + 1;
    if buf.len() <= enc_idx {
        return CandidateEval::NeedMore;
    }

    match buf[enc_idx] {
        ZHEX => {
            // Standard ZHEX introducer requires 2 ZPADs (`**\x18B`), followed by 14 hex digits.
            if zdle_idx != 2 {
                return CandidateEval::Reject;
            }
            let hex_start = enc_idx + 1;
            let hex_part = &buf[hex_start..];
            // Check hex validity eagerly so normal text rejects on byte 1.
            let check_len = hex_part.len().min(14);
            if !hex_part[..check_len]
                .iter()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return CandidateEval::Reject;
            }
            // Reject early once the 2-digit frame type is known if it isn't 00 (ZRQINIT) or 01 (ZRINIT).
            if hex_part.len() >= 2
                && !(hex_part[0] == b'0' && (hex_part[1] == b'0' || hex_part[1] == b'1'))
            {
                return CandidateEval::Reject;
            }
            if hex_part.len() < 14 {
                return CandidateEval::NeedMore;
            }
            let frame_slice = &buf[..hex_start + 14];
            match try_parse_complete_zmodem_frame(frame_slice) {
                Ok(Some((frame, used)))
                    if frame.encoding == ZmodemEncoding::Hex
                        && matches!(
                            frame.frame_type,
                            ZmodemFrameType::RqInit | ZmodemFrameType::RInit
                        ) =>
                {
                    CandidateEval::Match {
                        frame,
                        consumed_len: used,
                    }
                }
                _ => CandidateEval::Reject,
            }
        }
        ZBIN | ZBIN32 => match try_parse_complete_zmodem_frame(buf) {
            Ok(Some((frame, used)))
                if matches!(
                    frame.frame_type,
                    ZmodemFrameType::RqInit | ZmodemFrameType::RInit
                ) =>
            {
                CandidateEval::Match {
                    frame,
                    consumed_len: used,
                }
            }
            Ok(Some(_)) | Err(()) => CandidateEval::Reject,
            Ok(None) => CandidateEval::NeedMore,
        },
        _ => CandidateEval::Reject,
    }
}

enum TrzszEval {
    NeedMore,
    Match(TrzszMagic),
    Reject,
}

fn eval_trzsz_candidate(buf: &[u8]) -> TrzszEval {
    if buf.is_empty() || buf.len() > MAX_TRZSZ_CANDIDATE_BYTES {
        return TrzszEval::Reject;
    }
    if buf.len() <= TRZSZ_PREFIX.len() {
        return if TRZSZ_PREFIX.starts_with(buf) {
            TrzszEval::NeedMore
        } else {
            TrzszEval::Reject
        };
    }
    if !buf.starts_with(TRZSZ_PREFIX) {
        return TrzszEval::Reject;
    }

    let rest = &buf[TRZSZ_PREFIX.len()..];
    // Reject immediately if control bytes other than CR/LF appear before newline.
    let Some(&last) = rest.last() else {
        return TrzszEval::NeedMore;
    };
    if last != b'\n' {
        if last == b'\r' || (0x20..0x7f).contains(&last) {
            return TrzszEval::NeedMore;
        }
        return TrzszEval::Reject;
    }

    let line_bytes = rest.strip_suffix(b"\n").unwrap_or(rest);
    let line_bytes = line_bytes.strip_suffix(b"\r").unwrap_or(line_bytes);
    let Ok(line) = std::str::from_utf8(line_bytes) else {
        return TrzszEval::Reject;
    };

    match parse_trzsz_magic_tail(line) {
        Some(magic) => TrzszEval::Match(magic),
        None => TrzszEval::Reject,
    }
}

/// Parses `<mode>:<version>:<unique_id>` (the portion after `::TRZSZ:TRANSFER:`).
#[must_use]
pub fn parse_trzsz_magic_tail(tail: &str) -> Option<TrzszMagic> {
    let mut parts = tail.split(':');
    let mode_str = parts.next()?;
    let version = parts.next()?;
    let unique_id = parts.next()?;
    if parts.next().is_some() {
        return None;
    }

    let mode = match mode_str {
        "R" => TrzszMode::UploadFiles,
        "D" => TrzszMode::UploadDir,
        "S" => TrzszMode::Download,
        _ => return None,
    };

    if version.is_empty()
        || version.len() > 24
        || !version
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-' || b.is_ascii_alphabetic())
    {
        return None;
    }

    if unique_id.is_empty()
        || unique_id.len() > 64
        || !unique_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
    {
        return None;
    }

    // Per trzsz specification, unique IDs ending in "10" or "20" (length >= 13) denote Windows servers.
    let is_windows =
        unique_id.len() >= 13 && (unique_id.ends_with("10") || unique_id.ends_with("20"));

    Some(TrzszMagic {
        mode,
        version: version.to_string(),
        unique_id: unique_id.to_string(),
        is_windows,
    })
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn can_bypass_fast_skips_normal_colons_and_stars_but_catches_real_and_boundary_prefixes() {
        let det = TransferDetector::new();

        // Common Neovim / code / statusline / SGR bytes containing `:` and `*` must bypass with 0 copies!
        assert!(det.can_bypass_fast(b"12:34:56 \x1b[4:3mstd::sync::Arc<T>\x1b[0m"));
        assert!(det.can_bypass_fast(b"/* multi-line ** comment */ let x = a * b;"));
        assert!(det.can_bypass_fast(b"::foo::bar::baz **not_zmodem** done"));
        assert!(det.can_bypass_fast(b"fn main() -> Result<(), Box<dyn Error>> { Ok(()) }"));

        // Genuine ZMODEM / trzsz introducers and overlapping prefixes must NOT bypass.
        assert!(!det.can_bypass_fast(b"hello *\x18A00"));
        assert!(!det.can_bypass_fast(b"hello **\x18B00000000000000"));
        assert!(!det.can_bypass_fast(b"***\x18B00000000000000"));
        assert!(!det.can_bypass_fast(b"::TRZSZ:TRANSFER:S:1.1.0:123456\n"));
        assert!(!det.can_bypass_fast(b":::TRZSZ:TRANSFER:S:1.1.0:123456\n"));
        assert!(!det.can_bypass_fast(b"::**\x18B00"));
        assert!(!det.can_bypass_fast(b"**::TRZSZ:TRANSFER:S:1.1.0:1\n"));

        // Trailing partial prefixes at chunk boundaries must NOT bypass (chunk-boundary safety).
        assert!(!det.can_bypass_fast(b"statusline:"));
        assert!(!det.can_bypass_fast(b"rust::"));
        assert!(!det.can_bypass_fast(b"glob*"));
        assert!(!det.can_bypass_fast(b"bold**"));
    }

    #[test]
    fn rescan_scratch_preserves_exact_passthrough_across_false_positives_and_real_triggers() {
        let mut det = TransferDetector::new();
        let now = Instant::now();

        // Feed overlapping false positives `::T` and `**` followed by a real trzsz trigger split mid-prefix.
        let r1 = det.feed(b"a::Test b**x c:::TRZSZ:TRANS", now);
        assert_eq!(r1.passthrough, b"a::Test b**x c:");
        assert!(r1.detected.is_none());
        assert!(!det.is_idle());

        let r2 = det.feed(b"FER:S:1.1.0:1234567890110\ntrail", now);
        assert_eq!(r2.passthrough, b"");
        let detected = r2.detected.expect("expected trzsz trigger");
        assert_eq!(detected.protocol, TransferProtocol::Trzsz);
        assert_eq!(detected.direction, TransferDirection::Download);
        assert_eq!(detected.initial_wire_bytes, b"trail");
        assert!(det.is_idle());
    }
}
