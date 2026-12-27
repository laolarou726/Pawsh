use super::{InterceptedOscKind, OscScanChunk};

const MAX_OSC_PAYLOAD_LEN: usize = 8_192;

/// Maximum graphics wire payload buffered for Kitty APC, Sixel DCS, or iTerm2 OSC 1337 (`24 MiB`,
/// accommodating base64-encoded payloads up to 16 MiB decoded).
const MAX_GRAPHICS_WIRE_LEN: usize = 24 * 1024 * 1024;

/// Maximum DCS parameter bytes buffered before `q` for Sixel (`P1;P2;P3`).
const MAX_DCS_PARAM_LEN: usize = 32;

/// Maximum OSC numeric prefix digits buffered before `;` (e.g. `1337` = 4 bytes).
const MAX_OSC_CODE_LEN: usize = 8;

/// Exact CSI 16t cell-pixel-size query sequence (`\x1b[16t`), intercepted because `vte 0.15`
/// only dispatches CSI `14t` and `18t`.
const CSI_16T: &[u8] = b"\x1b[16t";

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
pub(super) enum GroundMatch {
    Osc,
    Csi16t,
    Apc,
    Dcs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GroundScanResult {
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
pub(super) fn find_next_ground_trigger_scalar(rem: &[u8], start: usize) -> GroundScanResult {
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

/// # Safety
/// Caller must verify runtime CPU support for `avx2` (`is_x86_feature_detected!("avx2")`) before
/// calling this function.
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
pub(super) fn find_next_ground_trigger(rem: &[u8]) -> GroundScanResult {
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
