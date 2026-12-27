//! Priority tiers, zero-alloc ASCII/Unicode fuzzy matching, and history ranking.

use crate::history::HistoryEntry;
use memchr::memmem;
use pawsh_core::usize_to_i32_sat;
use std::cmp::Ordering;

// ---------------------------------------------------------------------------
// Non-Inverted Contextual Priority Tier Constants
// ---------------------------------------------------------------------------

/// Active subcommand in subcommand slot (always beats history).
pub(super) const TIER_SUBCOMMAND: i32 = 600;
/// Active typed argument value: Enum, Git ref, SSH host, task target, env var, or typed flag.
pub(super) const TIER_LIVE_VALUE: i32 = 580;
/// Actively typed flag (`-...` / `/...` / `+...`).
pub(super) const TIER_ACTIVE_FLAG: i32 = 580;
/// Live directory in a path-expecting or explicit path slot.
pub(super) const TIER_DIRECTORY: i32 = 560;
/// Live file in a path-expecting or explicit path slot.
pub(super) const TIER_FILE: i32 = 540;
/// Installed spec command or active shell builtin in command position.
pub(super) const TIER_COMMAND_SPEC: i32 = 520;
/// Proactive `common: true` flag surfaced after a trailing space.
pub(super) const TIER_PROACTIVE_FLAG: i32 = 460;
/// Installed `$PATH` executable (without a static spec) in command position.
pub(super) const TIER_PATH_EXECUTABLE: i32 = 440;
/// Secondary non-common flags surfaced on manual `Ctrl+Space`.
pub(super) const TIER_MANUAL_FLAG: i32 = 420;
/// Shell history base (strictly secondary: capped in `200..=360` so it NEVER outranks live state).
pub(super) const TIER_HISTORY_BASE: i32 = 200;
pub(super) const HISTORY_MAX_TOTAL_SCORE: i32 = 360;
/// Maximum history items included when live contextual/spec suggestions are already present.
pub(super) const MAX_SECONDARY_HISTORY_ITEMS: usize = 2;

/// Precomputed `((f as f32).ln_1p() * 9.0) as i32` for `f = 0..=64` (bounded in `0..=37`).
const FREQ_BONUS_TABLE: [i32; 65] = [
    0, 6, 9, 12, 14, 16, 17, 18, 19, 20, 21, 22, 23, 23, 24, 24, 25, 25, 26, 26, 27, 27, 27, 28,
    28, 28, 29, 29, 29, 30, 30, 30, 30, 31, 31, 31, 31, 31, 32, 32, 32, 32, 32, 33, 33, 33, 33, 33,
    33, 34, 34, 34, 34, 34, 34, 34, 35, 35, 35, 35, 35, 35, 35, 35, 36,
];

/// Bounded history frequency + recency bonus strictly in `0..=60`.
#[inline]
pub(super) fn history_meta_bonus(frequency: u32, last_used_seq: u64, latest_seq: u64) -> i32 {
    let freq_bonus = FREQ_BONUS_TABLE[frequency.min(64) as usize];
    let age = latest_seq.saturating_sub(last_used_seq);
    let recency_bonus = if age == 0 {
        24
    } else if age < 32 {
        18
    } else if age < 256 {
        11
    } else if age < 1024 {
        5
    } else {
        0
    };
    (freq_bonus + recency_bonus).min(60)
}

/// Scales raw `FuzzyMatcher::score_fast` output into a bounded `0..=250` contribution so fuzzy
/// matching refines ordering within a tier without breaking tier invariants.
#[inline]
pub(super) fn scale_fuzzy_score(raw: i32) -> i32 {
    (raw.clamp(0, 400) * 250) / 400
}

/// Scales raw history match quality (`20..=1100`) into `0..=100` so total history score stays
/// strictly within `200..=360`.
#[inline]
pub(super) fn scale_history_match(raw: i32) -> i32 {
    (raw.clamp(0, 600) * 100) / 600
}

// ---------------------------------------------------------------------------
// Zero-Alloc High-Performance Fuzzy Matcher
// ---------------------------------------------------------------------------

/// High-performance fuzzy & prefix scorer with zero heap allocation in the scoring hot path.
#[derive(Clone, Copy, Debug, Default)]
pub struct FuzzyMatcher;

#[allow(
    clippy::trivially_copy_pass_by_ref,
    clippy::unused_self,
    reason = "FuzzyMatcher is a zero-sized service type whose &self API allows future configurability"
)]
impl FuzzyMatcher {
    /// Scores `candidate` against `query_lower` (pre-lowercased query bytes) with zero allocations.
    ///
    /// Returns `None` when `query` is not a quality-gated subsequence of `candidate`.
    #[inline]
    pub fn score_fast(&self, query_lower: &[u8], query_raw: &str, candidate: &str) -> Option<i32> {
        if query_lower.is_empty() {
            return Some(0);
        }
        if candidate.is_ascii() && query_raw.is_ascii() {
            score_ascii(query_lower, query_raw.as_bytes(), candidate.as_bytes())
        } else {
            score_unicode(query_raw, candidate)
        }
    }

    /// Collects matched **character** indices inside `candidate` for UI accent highlighting.
    ///
    /// Called ONLY on the top-K winning suggestions after partial selection.
    pub fn collect_match_indices(&self, query: &str, candidate: &str, out: &mut Vec<usize>) {
        out.clear();
        if query.is_empty() {
            return;
        }
        if query.is_ascii() && candidate.is_ascii() {
            collect_match_indices_ascii(query.as_bytes(), candidate.as_bytes(), out);
            return;
        }
        let q_chars: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
        let mut qi = 0usize;
        for (ci, ch) in candidate.chars().enumerate() {
            if qi >= q_chars.len() {
                break;
            }
            if ch.to_lowercase().next() == Some(q_chars[qi]) {
                out.push(ci);
                qi += 1;
            }
        }
    }

    /// Ranks up to `limit` items from a slice of command names using O(N) partial selection.
    pub fn rank_str_slice(
        &self,
        query: &str,
        candidates: &[&str],
        limit: usize,
    ) -> Vec<(usize, i32)> {
        if limit == 0 || candidates.is_empty() {
            return Vec::new();
        }
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let mut scored: Vec<(i32, usize)> = Vec::with_capacity(candidates.len().min(256));

        for (idx, &cand) in candidates.iter().enumerate() {
            if let Some(score) = self.score_fast(q_bytes, query, cand) {
                scored.push((score, idx));
            }
        }

        partial_top_k(&mut scored, limit);
        scored
            .into_iter()
            .map(|(score, idx)| (idx, score))
            .collect()
    }

    /// Ranks up to `limit` shell history entries combining quality-gated command matching
    /// with frequency & recency (`strict_auto = false`).
    pub fn rank_history_entries(
        &self,
        query: &str,
        entries: &[HistoryEntry],
        latest_seq: u64,
        limit: usize,
    ) -> Vec<(usize, i32)> {
        self.rank_history_entries_with_mode(query, entries, latest_seq, limit, false)
    }

    /// Ranks up to `limit` shell history entries using either strict prefix/token matching
    /// (`strict_auto = true`, for auto-trigger) or relaxed word-boundary substring / compact
    /// command-start matching (`strict_auto = false`, for manual `Ctrl+Space`).
    pub fn rank_history_entries_with_mode(
        &self,
        query: &str,
        entries: &[HistoryEntry],
        latest_seq: u64,
        limit: usize,
        strict_auto: bool,
    ) -> Vec<(usize, i32)> {
        let Some(parsed) = PreParsedHistoryQuery::parse(query) else {
            return Vec::new();
        };
        if limit == 0 || entries.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(i32, usize)> = Vec::with_capacity(entries.len().min(512));

        for (idx, entry) in entries.iter().enumerate() {
            if let Some(base) = score_history_entry_parsed(&parsed, &entry.command, strict_auto) {
                scored.push((
                    base + history_meta_bonus(entry.frequency, entry.last_used_seq, latest_seq),
                    idx,
                ));
            }
        }

        partial_top_k(&mut scored, limit);
        scored
            .into_iter()
            .map(|(score, idx)| (idx, score))
            .collect()
    }
}

#[inline]
pub(super) fn partial_top_k(scored: &mut Vec<(i32, usize)>, limit: usize) {
    let cmp = |a: &(i32, usize), b: &(i32, usize)| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1));
    if scored.len() > limit {
        scored.select_nth_unstable_by(limit, cmp);
        scored.truncate(limit);
    }
    scored.sort_unstable_by(cmp);
}

#[inline]
fn is_boundary_byte(b: u8) -> bool {
    matches!(b, b' ' | b'-' | b'_' | b'/' | b'\\' | b'.' | b':' | b'=')
}

#[inline]
fn score_ascii(query_lower: &[u8], query_raw: &[u8], cand: &[u8]) -> Option<i32> {
    let qlen = query_lower.len();
    let clen = cand.len();
    if qlen > clen {
        return None;
    }

    let mut is_prefix = true;
    let mut exact_case_prefix = true;
    for i in 0..qlen {
        let cb = cand[i];
        if cb.to_ascii_lowercase() != query_lower[i] {
            is_prefix = false;
            break;
        }
        if cb != query_raw[i] {
            exact_case_prefix = false;
        }
    }

    if is_prefix {
        let mut score = 220 + usize_to_i32_sat(qlen) * 18;
        if clen == qlen {
            score += 120;
        }
        if exact_case_prefix {
            score += 16;
        }
        score -= usize_to_i32_sat(clen.saturating_sub(qlen).min(80)) * 2;
        return Some(score);
    }

    if qlen == 1 {
        return None;
    }

    let mut qi = 0usize;
    let mut score = 0i32;
    let mut consecutive = 0i32;
    let mut boundary_hits = 0usize;
    let mut first_pos = 0usize;
    let mut first_is_boundary = false;
    let mut max_gap = 0usize;
    let mut prev_match_pos: Option<usize> = None;

    for (ci, &cb) in cand.iter().enumerate() {
        let c_lower = cb.to_ascii_lowercase();
        if c_lower != query_lower[qi] {
            continue;
        }

        let mut char_score = 12i32;
        if cb == query_raw[qi] {
            char_score += 2;
        }

        let is_boundary = if ci == 0 {
            char_score += 36;
            true
        } else {
            let prev = cand[ci - 1];
            if is_boundary_byte(prev) {
                char_score += 26;
                true
            } else if prev.is_ascii_lowercase() && cb.is_ascii_uppercase() {
                char_score += 22;
                true
            } else {
                false
            }
        };
        if is_boundary {
            boundary_hits += 1;
        }

        if let Some(prev_pos) = prev_match_pos {
            if ci == prev_pos + 1 {
                consecutive += 1;
                char_score += 16 + (consecutive.min(6) * 4);
            } else {
                consecutive = 0;
                let gap = ci - prev_pos - 1;
                if gap > max_gap {
                    max_gap = gap;
                }
                char_score -= usize_to_i32_sat(gap.min(24)) * 2;
            }
        } else {
            first_pos = ci;
            first_is_boundary = is_boundary;
            char_score -= usize_to_i32_sat(ci.min(24)) * 2;
        }

        score += char_score;
        prev_match_pos = Some(ci);
        qi += 1;
        if qi == qlen {
            if first_pos > 0 && !(first_is_boundary && first_pos <= 16) {
                return None;
            }
            let gap_limit = if boundary_hits >= qlen { 16 } else { 10 };
            if max_gap > gap_limit {
                return None;
            }
            let span = ci - first_pos + 1;
            if span > qlen * 4 + 6 && boundary_hits < 2 {
                return None;
            }
            score -= usize_to_i32_sat(clen.saturating_sub(qlen).min(80));
            return (score > 0).then_some(score);
        }
    }

    None
}

fn find_ascii_ci_substring(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let nlen = needle.len();
    if nlen == 0 || nlen > haystack.len() {
        return None;
    }
    let first_lo = needle[0].to_ascii_lowercase();
    let first_hi = needle[0].to_ascii_uppercase();
    let limit = haystack.len() - nlen + 1;
    let mut pos = 0usize;
    while pos < limit {
        let rel = memchr::memchr2(first_lo, first_hi, &haystack[pos..limit])?;
        let idx = pos + rel;
        if haystack[idx..idx + nlen].eq_ignore_ascii_case(needle) {
            return Some(idx);
        }
        pos = idx + 1;
    }
    None
}

fn find_ascii_ci_boundary_substring(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .enumerate()
        .find_map(|(pos, w)| {
            if !w.eq_ignore_ascii_case(needle) {
                return None;
            }
            let at_boundary = pos == 0
                || is_boundary_byte(haystack[pos - 1])
                || (haystack[pos - 1].is_ascii_lowercase() && haystack[pos].is_ascii_uppercase());
            at_boundary.then_some(pos)
        })
}

fn collect_match_indices_ascii(query_raw: &[u8], cand: &[u8], out: &mut Vec<usize>) {
    let qlen = query_raw.len();
    if qlen == 0 || qlen > cand.len() {
        return;
    }
    if cand[..qlen].eq_ignore_ascii_case(query_raw) {
        out.extend(0..qlen);
        return;
    }
    if let Some(pos) = find_ascii_ci_boundary_substring(cand, query_raw)
        .or_else(|| find_ascii_ci_substring(cand, query_raw))
    {
        out.extend(pos..pos + qlen);
        return;
    }
    let mut qi = 0usize;
    let mut target = query_raw[0].to_ascii_lowercase();
    for (ci, &cb) in cand.iter().enumerate() {
        if cb.to_ascii_lowercase() == target {
            out.push(ci);
            qi += 1;
            if qi == qlen {
                break;
            }
            target = query_raw[qi].to_ascii_lowercase();
        }
    }
}

/// Computes highlight indices specifically for flag labels such as `"--message, -m"` so querying
/// `"-m"` highlights the exact `"-m"` suffix rather than letters inside `"--message"`.
pub(super) fn collect_flag_match_indices(
    matcher: FuzzyMatcher,
    query: &str,
    label: &str,
    out: &mut Vec<usize>,
) {
    out.clear();
    if query.is_empty() || label.is_empty() {
        return;
    }
    if let Some((first, second)) = label.split_once(", ") {
        let prefer_second = query.starts_with('-')
            && !query.starts_with("--")
            && starts_with_ci(second, query)
            && !starts_with_ci(first, query);
        if prefer_second {
            let mut sub = Vec::new();
            matcher.collect_match_indices(query, second, &mut sub);
            let offset = first.chars().count() + 2;
            out.extend(sub.into_iter().map(|i| i + offset));
            return;
        }
        if starts_with_ci(first, query) {
            matcher.collect_match_indices(query, first, out);
            return;
        }
    }
    matcher.collect_match_indices(query, label, out);
}

fn score_unicode(query_raw: &str, candidate: &str) -> Option<i32> {
    let q_lower: Vec<char> = query_raw.chars().flat_map(char::to_lowercase).collect();
    let qlen = q_lower.len();
    if qlen == 0 {
        return Some(0);
    }

    let c_chars: Vec<char> = candidate.chars().collect();
    if qlen > c_chars.len() {
        return None;
    }

    let mut is_prefix = true;
    for i in 0..qlen {
        if c_chars[i].to_lowercase().next() != Some(q_lower[i]) {
            is_prefix = false;
            break;
        }
    }
    if is_prefix {
        let mut score = 220 + usize_to_i32_sat(qlen) * 18;
        if c_chars.len() == qlen {
            score += 120;
        }
        score -= usize_to_i32_sat(c_chars.len().saturating_sub(qlen).min(80)) * 2;
        return Some(score);
    }

    if qlen == 1 {
        return None;
    }

    let mut qi = 0usize;
    let mut score = 0i32;
    let mut boundary_hits = 0usize;
    let mut first_pos = 0usize;
    let mut first_is_boundary = false;
    let mut max_gap = 0usize;
    let mut prev_pos: Option<usize> = None;
    let mut prev_char: Option<char> = None;

    for (ci, &ch) in c_chars.iter().enumerate() {
        if qi < qlen && ch.to_lowercase().next() == Some(q_lower[qi]) {
            let mut cs = 12;
            let is_boundary = if ci == 0 {
                cs += 36;
                true
            } else if prev_char
                .is_some_and(|p| matches!(p, ' ' | '-' | '_' | '/' | '\\' | '.' | ':' | '='))
            {
                cs += 26;
                true
            } else {
                false
            };
            if is_boundary {
                boundary_hits += 1;
            }
            if let Some(pp) = prev_pos {
                if ci == pp + 1 {
                    cs += 18;
                } else {
                    let gap = ci - pp - 1;
                    if gap > max_gap {
                        max_gap = gap;
                    }
                    cs -= usize_to_i32_sat(gap.min(24)) * 2;
                }
            } else {
                first_pos = ci;
                first_is_boundary = is_boundary;
                cs -= usize_to_i32_sat(ci.min(24)) * 2;
            }
            score += cs;
            prev_pos = Some(ci);
            qi += 1;
            if qi == qlen {
                break;
            }
        }
        prev_char = Some(ch);
    }

    if qi == qlen {
        if first_pos > 0 && !(first_is_boundary && first_pos <= 16) {
            return None;
        }
        let gap_limit = if boundary_hits >= qlen { 16 } else { 10 };
        if max_gap > gap_limit {
            return None;
        }
        let last_pos = prev_pos.unwrap_or(first_pos);
        let span = last_pos - first_pos + 1;
        if span > qlen * 4 + 6 && boundary_hits < 2 {
            return None;
        }
        score -= usize_to_i32_sat(c_chars.len().saturating_sub(qlen).min(80));
        (score > 0).then_some(score)
    } else {
        None
    }
}

fn find_ci_substring_from(
    haystack: &str,
    needle: &str,
    from_byte: usize,
) -> Option<(usize, usize)> {
    if needle.is_empty() || from_byte >= haystack.len() {
        return None;
    }
    let slice = &haystack[from_byte..];
    if slice.is_ascii() && needle.is_ascii() {
        let pos = find_ascii_ci_substring(slice.as_bytes(), needle.as_bytes())?;
        return Some((from_byte + pos, from_byte + pos + needle.len()));
    }
    let h_lower = slice.to_lowercase();
    let n_lower = needle.to_lowercase();
    let byte_pos = h_lower.find(&n_lower)?;
    let start_char = h_lower[..byte_pos].chars().count();
    let len_chars = n_lower.chars().count();
    let start_byte = slice
        .char_indices()
        .nth(start_char)
        .map(|(i, _)| from_byte + i)?;
    let end_byte = slice
        .char_indices()
        .nth(start_char + len_chars)
        .map_or(haystack.len(), |(i, _)| from_byte + i);
    Some((start_byte, end_byte))
}

fn find_ci_boundary_substring_from(
    haystack: &str,
    needle: &str,
    mut from_byte: usize,
) -> Option<(usize, usize)> {
    while let Some((start_b, end_b)) = find_ci_substring_from(haystack, needle, from_byte) {
        let at_boundary = start_b == 0
            || haystack[..start_b]
                .bytes()
                .next_back()
                .is_some_and(is_boundary_byte);
        if at_boundary {
            return Some((start_b, end_b));
        }
        let step = haystack[start_b..].chars().next().map_or(1, char::len_utf8);
        from_byte = start_b + step;
    }
    None
}

#[inline]
pub(super) fn starts_with_ci(candidate: &str, prefix: &str) -> bool {
    if candidate.is_ascii() && prefix.is_ascii() {
        candidate.len() >= prefix.len()
            && candidate.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    } else {
        let mut c_chars = candidate.chars().flat_map(char::to_lowercase);
        let mut p_chars = prefix.chars().flat_map(char::to_lowercase);
        p_chars.all(|pc| c_chars.next() == Some(pc))
    }
}

pub(super) struct PreParsedHistoryQuery {
    pub(super) raw_trimmed: String,
    pub(super) lower_trimmed: String,
    pub(super) lower_q_cmd: String,
    pub(super) lower_extra_tokens: Vec<String>,
    pub(super) trailing_space: bool,
    pub(super) has_ws: bool,
    pub(super) char_count: usize,
    pub(super) first_char_lower: String,
}

impl PreParsedHistoryQuery {
    pub(super) fn parse(query: &str) -> Option<Self> {
        let raw_trimmed = query.trim();
        if raw_trimmed.is_empty() {
            return None;
        }
        let trailing_space = query.chars().last().is_some_and(char::is_whitespace);
        let is_ascii = raw_trimmed.is_ascii();
        let lower_trimmed = if is_ascii {
            raw_trimmed.to_ascii_lowercase()
        } else {
            raw_trimmed.to_lowercase()
        };
        let has_ws = lower_trimmed.contains(char::is_whitespace);
        let mut toks = lower_trimmed.split_whitespace();
        let lower_q_cmd = toks.next()?.to_string();
        let lower_extra_tokens: Vec<String> = toks.map(ToString::to_string).collect();
        let char_count = if is_ascii {
            raw_trimmed.len()
        } else {
            raw_trimmed.chars().count()
        };
        let first_char_lower = lower_trimmed
            .chars()
            .next()
            .map_or_else(String::new, |c| c.to_string());
        Some(Self {
            raw_trimmed: raw_trimmed.to_string(),
            lower_trimmed,
            lower_q_cmd,
            lower_extra_tokens,
            trailing_space,
            has_ws,
            char_count,
            first_char_lower,
        })
    }
}

pub(super) fn score_history_indexed(
    parsed: &PreParsedHistoryQuery,
    cand_lower: &str,
    cand_cmd_end: usize,
    strict_auto: bool,
    single_finder: Option<&memmem::Finder<'_>>,
) -> Option<i32> {
    if cand_lower.is_empty() {
        return None;
    }
    let c_cmd_lower = &cand_lower[..cand_cmd_end.min(cand_lower.len())];

    if parsed.trailing_space && !parsed.has_ws {
        if c_cmd_lower != parsed.lower_q_cmd || cand_lower.len() <= parsed.lower_q_cmd.len() {
            return None;
        }
        let qlen = usize_to_i32_sat(parsed.lower_trimmed.len().min(48));
        let extra = usize_to_i32_sat(
            cand_lower
                .len()
                .saturating_sub(parsed.lower_trimmed.len())
                .min(80),
        );
        return Some(320 + qlen * 16 - extra);
    }

    if cand_lower.starts_with(&parsed.lower_trimmed) {
        let qlen = usize_to_i32_sat(parsed.lower_trimmed.len().min(48));
        let extra = usize_to_i32_sat(
            cand_lower
                .len()
                .saturating_sub(parsed.lower_trimmed.len())
                .min(80),
        );
        return Some(320 + qlen * 16 - extra);
    }

    if parsed.has_ws {
        let mut score = if c_cmd_lower.starts_with(&parsed.lower_q_cmd) {
            let exact_bonus = if c_cmd_lower.len() == parsed.lower_q_cmd.len() {
                40
            } else {
                0
            };
            180 + exact_bonus + usize_to_i32_sat(parsed.lower_q_cmd.len().min(16)) * 8
        } else if !strict_auto
            && parsed.lower_q_cmd.chars().count() >= 2
            && cand_lower.starts_with(&parsed.first_char_lower)
        {
            let prefix_slice_end = if cand_lower.is_ascii() {
                cand_lower.len().min(32)
            } else {
                cand_lower
                    .char_indices()
                    .nth(32)
                    .map_or(cand_lower.len(), |(i, _)| i)
            };
            let fuzzy_score = FuzzyMatcher.score_fast(
                parsed.lower_q_cmd.as_bytes(),
                &parsed.lower_q_cmd,
                &cand_lower[..prefix_slice_end],
            )?;
            90 + fuzzy_score.min(100)
        } else {
            return None;
        };

        let mut search_from = if c_cmd_lower.starts_with(&parsed.lower_q_cmd) {
            cand_cmd_end.min(cand_lower.len())
        } else {
            0
        };

        if parsed.lower_extra_tokens.is_empty() {
            return None;
        }
        for tok in &parsed.lower_extra_tokens {
            let (_, end_b) = find_lower_boundary_substring_from(cand_lower, tok, search_from)?;
            score += 58 + usize_to_i32_sat(tok.len().min(16)) * 6;
            search_from = end_b;
        }
        let extra = usize_to_i32_sat(
            cand_lower
                .len()
                .saturating_sub(parsed.lower_trimmed.len())
                .min(80),
        );
        return Some(score - extra / 2);
    }

    if strict_auto || parsed.char_count < 3 {
        return None;
    }

    let needle_bytes = parsed.lower_trimmed.as_bytes();
    let cand_bytes = cand_lower.as_bytes();
    let mut search_from = 0usize;
    while search_from < cand_bytes.len() {
        let rel = if let Some(finder) = single_finder {
            finder.find(&cand_bytes[search_from..])?
        } else {
            cand_lower[search_from..].find(&parsed.lower_trimmed)?
        };
        let start_b = search_from + rel;
        let end_b = start_b + needle_bytes.len();
        let at_boundary = start_b == 0 || is_boundary_byte(cand_bytes[start_b - 1]);
        if at_boundary {
            let qlen = usize_to_i32_sat(parsed.lower_trimmed.len().min(32));
            let lead_penalty = usize_to_i32_sat(start_b.min(48)) * 2;
            return Some((140 + qlen * 8 - lead_penalty).max(20));
        }
        search_from = end_b;
    }

    None
}

#[inline]
fn find_lower_boundary_substring_from(
    haystack_lower: &str,
    needle_lower: &str,
    mut from_byte: usize,
) -> Option<(usize, usize)> {
    let h_bytes = haystack_lower.as_bytes();
    let n_bytes = needle_lower.as_bytes();
    if n_bytes.is_empty() {
        return None;
    }
    while from_byte < h_bytes.len() {
        let rel = if n_bytes.len() <= 32 {
            memmem::find(&h_bytes[from_byte..], n_bytes)?
        } else {
            haystack_lower[from_byte..].find(needle_lower)?
        };
        let start_b = from_byte + rel;
        let end_b = start_b + n_bytes.len();
        let at_boundary = start_b == 0 || is_boundary_byte(h_bytes[start_b - 1]);
        if at_boundary {
            return Some((start_b, end_b));
        }
        let step = haystack_lower[start_b..]
            .chars()
            .next()
            .map_or(1, char::len_utf8);
        from_byte = start_b + step;
    }
    None
}

fn score_history_entry_parsed(
    parsed: &PreParsedHistoryQuery,
    candidate: &str,
    strict_auto: bool,
) -> Option<i32> {
    if candidate.is_empty() {
        return None;
    }
    let cand_lower = if candidate.is_ascii() {
        candidate.to_ascii_lowercase()
    } else {
        candidate.to_lowercase()
    };
    let c_cmd_end = cand_lower
        .find(char::is_whitespace)
        .unwrap_or(cand_lower.len());
    score_history_indexed(parsed, &cand_lower, c_cmd_end, strict_auto, None)
}

/// Quality-gated history entry scorer preventing scattered subsequence noise.
pub fn score_history_entry(query_trimmed: &str, candidate: &str, strict_auto: bool) -> Option<i32> {
    let parsed = PreParsedHistoryQuery::parse(query_trimmed)?;
    score_history_entry_parsed(&parsed, candidate, strict_auto)
}

pub(super) fn collect_history_match_indices(query: &str, candidate: &str, out: &mut Vec<usize>) {
    out.clear();
    let q_trimmed = query.trim();
    if q_trimmed.is_empty() || candidate.is_empty() {
        return;
    }
    if starts_with_ci(candidate, q_trimmed) {
        let count = q_trimmed.chars().count().min(candidate.chars().count());
        out.extend(0..count);
        return;
    }
    if q_trimmed.contains(char::is_whitespace) {
        let mut cursor_byte = 0usize;
        for tok in q_trimmed.split_whitespace() {
            if let Some((start_b, end_b)) =
                find_ci_boundary_substring_from(candidate, tok, cursor_byte)
                    .or_else(|| find_ci_substring_from(candidate, tok, cursor_byte))
            {
                let start_c = candidate[..start_b].chars().count();
                let len_c = candidate[start_b..end_b].chars().count();
                out.extend(start_c..start_c + len_c);
                cursor_byte = end_b;
            }
        }
        return;
    }
    if let Some((start_b, end_b)) = find_ci_substring_from(candidate, q_trimmed, 0) {
        let start_c = candidate[..start_b].chars().count();
        let len_c = candidate[start_b..end_b].chars().count();
        out.extend(start_c..start_c + len_c);
    }
}

/// Pure helper matching `std::cmp::Ordering` for sorting stability checks in tests.
pub fn score_order(a: i32, b: i32) -> Ordering {
    b.cmp(&a)
}
