//! Unified v2 terminal IntelliSense engine: dialect-aware parsing, non-inverted contextual
//! ranking, platform/distro/`$PATH` capability filtering, live filesystem & dynamic providers,
//! and strict local/remote isolation.

pub use crate::config::IntelliSenseConfig;
use crate::env::{SessionEnvRegistry, is_command_compatible_with_env};
use crate::fig_specs::{
    FigCommandCollectParams, FigEvalContextParams, FigOptionCollectParams, FigSpecRegistry,
    FigSubcommandCollectParams, ResolvedFigContext, TIER_FIG_AUGMENT_FLAG,
    TIER_FIG_AUGMENT_SUBCOMMAND, collect_fig_command_completions, collect_fig_options,
    collect_fig_subcommands, evaluate_fig_context, fig_descended_into_missing_subcommand,
    native_flag_skip_set, native_subcommand_skip_set, resolve_fig_command_context,
};
use crate::history::{HistoryEntry, HistoryStore, is_history_entry_compatible};
use crate::parser::{
    ActiveTokenKind, EnvVarStyle, ParsedCommandLine, QuoteState, compute_item_replacement_bytes,
    escape_for_shell, parse_command_line,
};
use crate::paths::{DynamicProviderRegistry, PathCompleteOptions, PathProvider, complete_env_vars};
use crate::remote::{RemoteIntelliSenseProvider, should_suggest_remote_paths_in_context};
use crate::specs::{
    ResolvedCommandContext, all_specs, lookup_spec, resolve_command_context, specs_for_env,
};
pub use crate::types::{
    ActiveParamHint, CommandSignature, CompletionItem, CompletionKind, CompletionResult,
};
use crate::types::{
    CommandSpec, DynamicProviderKind, EnumValue, FlagSpec, LinuxDistro, ProbeState,
    SessionEnvSnapshot, ShellDialect, SubcommandSpec, TargetOs, ValueSource,
};
use memchr::memmem;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{SessionId, usize_to_i32_sat};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Non-Inverted Contextual Priority Tier Constants
// ---------------------------------------------------------------------------

/// Active subcommand in subcommand slot (always beats history).
const TIER_SUBCOMMAND: i32 = 600;
/// Active typed argument value: Enum, Git ref, SSH host, task target, env var, or typed flag.
const TIER_LIVE_VALUE: i32 = 580;
/// Actively typed flag (`-...` / `/...` / `+...`).
const TIER_ACTIVE_FLAG: i32 = 580;
/// Live directory in a path-expecting or explicit path slot.
const TIER_DIRECTORY: i32 = 560;
/// Live file in a path-expecting or explicit path slot.
const TIER_FILE: i32 = 540;
/// Installed spec command or active shell builtin in command position.
const TIER_COMMAND_SPEC: i32 = 520;
/// Proactive `common: true` flag surfaced after a trailing space.
const TIER_PROACTIVE_FLAG: i32 = 460;
/// Installed `$PATH` executable (without a static spec) in command position.
const TIER_PATH_EXECUTABLE: i32 = 440;
/// Secondary non-common flags surfaced on manual `Ctrl+Space`.
const TIER_MANUAL_FLAG: i32 = 420;
/// Shell history base (strictly secondary: capped in `200..=360` so it NEVER outranks live state).
const TIER_HISTORY_BASE: i32 = 200;
const HISTORY_MAX_TOTAL_SCORE: i32 = 360;
/// Maximum history items included when live contextual/spec suggestions are already present.
const MAX_SECONDARY_HISTORY_ITEMS: usize = 2;

/// Precomputed `((f as f32).ln_1p() * 9.0) as i32` for `f = 0..=64` (bounded in `0..=37`).
const FREQ_BONUS_TABLE: [i32; 65] = [
    0, 6, 9, 12, 14, 16, 17, 18, 19, 20, 21, 22, 23, 23, 24, 24, 25, 25, 26, 26, 27, 27, 27, 28,
    28, 28, 29, 29, 29, 30, 30, 30, 30, 31, 31, 31, 31, 31, 32, 32, 32, 32, 32, 33, 33, 33, 33, 33,
    33, 34, 34, 34, 34, 34, 34, 34, 35, 35, 35, 35, 35, 35, 35, 35, 36,
];

/// Bounded history frequency + recency bonus strictly in `0..=60`.
#[inline]
fn history_meta_bonus(frequency: u32, last_used_seq: u64, latest_seq: u64) -> i32 {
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
fn scale_fuzzy_score(raw: i32) -> i32 {
    (raw.clamp(0, 400) * 250) / 400
}

/// Scales raw history match quality (`20..=1100`) into `0..=100` so total history score stays
/// strictly within `200..=360`.
#[inline]
fn scale_history_match(raw: i32) -> i32 {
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
fn partial_top_k(scored: &mut Vec<(i32, usize)>, limit: usize) {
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
fn collect_flag_match_indices(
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
fn starts_with_ci(candidate: &str, prefix: &str) -> bool {
    if candidate.is_ascii() && prefix.is_ascii() {
        candidate.len() >= prefix.len()
            && candidate.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    } else {
        let mut c_chars = candidate.chars().flat_map(char::to_lowercase);
        let mut p_chars = prefix.chars().flat_map(char::to_lowercase);
        p_chars.all(|pc| c_chars.next() == Some(pc))
    }
}

struct PreParsedHistoryQuery {
    raw_trimmed: String,
    lower_trimmed: String,
    lower_q_cmd: String,
    lower_extra_tokens: Vec<String>,
    trailing_space: bool,
    has_ws: bool,
    char_count: usize,
    first_char_lower: String,
}

impl PreParsedHistoryQuery {
    fn parse(query: &str) -> Option<Self> {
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

fn score_history_indexed(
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

fn collect_history_match_indices(query: &str, candidate: &str, out: &mut Vec<usize>) {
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

// ---------------------------------------------------------------------------
// Unified v2 Completion Engine
// ---------------------------------------------------------------------------

/// Input parameters for a single v2 completion evaluation.
#[derive(Clone, Debug)]
pub struct CompletionRequest<'a> {
    pub line_before_cursor: &'a str,
    pub session_id: Option<SessionId>,
    pub cwd: Option<&'a str>,
    pub transport_id: Option<&'a str>,
    pub env: &'a SessionEnvSnapshot,
    pub config: &'a IntelliSenseConfig,
    pub manual_trigger: bool,
    pub allow_sync_fs: bool,
    pub allow_fast_sync_fallback: bool,
    pub allow_remote_bg_fetch: bool,
    pub bg_ready_notify: Option<&'a Arc<tokio::sync::Notify>>,
}

/// Coordinates platform-filtered CLI specs, `$PATH`/builtins, live local & remote filesystems,
/// dynamic context providers (Git/SSH/Cargo/npm/Make/just/Compose/Kube/systemd/signals/env),
/// and strictly scoped secondary shell history into ranked [`CompletionResult`]s.
pub struct IntelliSenseEngine {
    history: Arc<RwLock<HistoryStore>>,
    paths: Mutex<PathProvider>,
    dynamic: Mutex<DynamicProviderRegistry>,
    env: Arc<SessionEnvRegistry>,
    remote: Arc<RemoteIntelliSenseProvider>,
    fig_specs: Arc<FigSpecRegistry>,
    matcher: FuzzyMatcher,
}

impl Default for IntelliSenseEngine {
    fn default() -> Self {
        Self::new(Arc::new(RwLock::new(HistoryStore::default())))
    }
}

impl IntelliSenseEngine {
    pub fn new(history: Arc<RwLock<HistoryStore>>) -> Self {
        Self::with_components(
            history,
            Arc::new(SessionEnvRegistry::new()),
            Arc::new(RemoteIntelliSenseProvider::new()),
        )
    }

    /// Creates an engine with an explicit [`RemoteIntelliSenseProvider`] (ideal for tests).
    pub fn with_remote(
        history: Arc<RwLock<HistoryStore>>,
        remote: Arc<RemoteIntelliSenseProvider>,
    ) -> Self {
        Self::with_components(history, Arc::new(SessionEnvRegistry::new()), remote)
    }

    /// Creates an engine with explicit history, environment registry, and remote provider.
    pub fn with_components(
        history: Arc<RwLock<HistoryStore>>,
        env: Arc<SessionEnvRegistry>,
        remote: Arc<RemoteIntelliSenseProvider>,
    ) -> Self {
        Self {
            history,
            paths: Mutex::new(PathProvider::new()),
            dynamic: Mutex::new(DynamicProviderRegistry::new()),
            env,
            remote,
            fig_specs: Arc::new(FigSpecRegistry::default()),
            matcher: FuzzyMatcher,
        }
    }

    #[inline]
    pub fn history(&self) -> &Arc<RwLock<HistoryStore>> {
        &self.history
    }

    #[inline]
    pub fn env_registry(&self) -> &Arc<SessionEnvRegistry> {
        &self.env
    }

    #[inline]
    pub fn remote(&self) -> &Arc<RemoteIntelliSenseProvider> {
        &self.remote
    }

    #[inline]
    pub fn fig_specs(&self) -> &Arc<FigSpecRegistry> {
        &self.fig_specs
    }

    #[inline]
    pub fn matcher(&self) -> &FuzzyMatcher {
        &self.matcher
    }

    pub fn clear_path_cache(&self) {
        self.paths.lock().clear_cache();
        self.dynamic.lock().clear_cache();
        self.remote.clear_path_cache();
    }

    pub fn mark_paths_stale(&self) {
        self.paths.lock().mark_all_stale();
        self.dynamic.lock().mark_all_stale();
    }

    pub fn prefetch_local_dir(&self, dir: &str, notify: Option<&Arc<tokio::sync::Notify>>) {
        self.paths.lock().prefetch_dir(dir, notify);
    }

    pub fn path_cache_revision(&self) -> u64 {
        self.paths.lock().revision()
    }

    pub fn dynamic_cache_revision(&self) -> u64 {
        self.dynamic.lock().revision()
    }

    pub fn env_revision(&self) -> u64 {
        self.env.revision()
    }

    pub fn fig_specs_revision(&self) -> u64 {
        self.fig_specs.revision()
    }

    pub fn remote_path_cache_revision(&self) -> u64 {
        self.remote.path_cache_revision()
    }

    pub fn remote_history_revision(&self) -> u64 {
        self.remote.history_revision()
    }

    pub fn remote_git_cache_revision(&self) -> u64 {
        self.remote.git_cache_revision()
    }

    /// Interactive non-blocking v2 completion entry point used by live GPUI overlays.
    #[allow(
        clippy::too_many_arguments,
        reason = "public ergonomic interactive completion wrapper unpacking CompletionRequest fields for GPUI callers"
    )]
    pub fn complete_interactive_v2(
        &self,
        line_before_cursor: &str,
        session_id: Option<SessionId>,
        cwd: Option<&str>,
        env: &SessionEnvSnapshot,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
        bg_ready_notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> CompletionResult {
        self.complete_result(&CompletionRequest {
            line_before_cursor,
            session_id,
            cwd,
            transport_id: None,
            env,
            config,
            manual_trigger,
            allow_sync_fs: false,
            allow_fast_sync_fallback: true,
            allow_remote_bg_fetch: true,
            bg_ready_notify,
        })
    }

    /// Synchronous deterministic v2 completion entry point (ideal for unit tests & benchmarks).
    pub fn complete_sync_v2(
        &self,
        line_before_cursor: &str,
        session_id: Option<SessionId>,
        cwd: Option<&str>,
        env: &SessionEnvSnapshot,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
    ) -> CompletionResult {
        self.complete_result(&CompletionRequest {
            line_before_cursor,
            session_id,
            cwd,
            transport_id: None,
            env,
            config,
            manual_trigger,
            allow_sync_fs: true,
            allow_fast_sync_fallback: true,
            allow_remote_bg_fetch: false,
            bg_ready_notify: None,
        })
    }

    /// Convenience helper returning ranked items for a local session using the registry's default
    /// local environment snapshot.
    pub fn complete(
        &self,
        line_before_cursor: &str,
        cwd: Option<&str>,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
    ) -> Vec<CompletionItem> {
        let env = self
            .env
            .snapshot_for_session(None, true, false, "local", None);
        self.complete_sync_v2(line_before_cursor, None, cwd, &env, config, manual_trigger)
            .items
    }

    /// Primary unified completion pipeline returning ranked items, command signature / active
    /// parameter hint, and background loading status.
    pub fn complete_result(&self, req: &CompletionRequest<'_>) -> CompletionResult {
        let config = req.config;
        if !config.enabled || req.line_before_cursor.trim().is_empty() {
            return CompletionResult::default();
        }
        if !req.manual_trigger && !config.auto_trigger {
            return CompletionResult::default();
        }

        let env = req.env;
        let parsed = parse_command_line(req.line_before_cursor, env.shell);
        if parsed.is_comment {
            return CompletionResult::default();
        }
        if !req.manual_trigger && parsed.command_name.is_none() && parsed.token_unquoted.is_empty()
        {
            return CompletionResult::default();
        }
        if !req.manual_trigger && parsed.command_name.is_none() && parsed.token_unquoted == "/" {
            return CompletionResult::default();
        }

        let limit = config.max_visible_items.clamp(
            IntelliSenseConfig::MIN_VISIBLE_ITEMS,
            IntelliSenseConfig::MAX_VISIBLE_ITEMS,
        );
        let is_local_fs = env.is_local && !env.is_remote_or_wsl;
        let token_query = parsed.token_unquoted.as_str();
        let explicit_path = if is_local_fs {
            PathProvider::should_suggest_paths_in_context(
                token_query,
                false,
                parsed.after_double_dash,
            )
        } else {
            should_suggest_remote_paths_in_context(token_query, false, parsed.after_double_dash)
        };

        // Enforce `min_prefix_chars` strictly on the first command token (never block
        // subcommands/flags/args after space, env vars, redirections, or explicit paths).
        if !req.manual_trigger
            && matches!(parsed.active_kind, ActiveTokenKind::Command)
            && !parsed.trailing_space
            && !explicit_path
            && token_query.chars().count() < config.min_prefix_chars
        {
            return CompletionResult::default();
        }

        let mut items: Vec<CompletionItem> = Vec::with_capacity(limit * 4);
        let mut seen: HashSet<String> = HashSet::with_capacity(limit * 4);
        let mut loading = false;
        let mut signature: Option<CommandSignature> = None;
        let mut highlight_query = token_query.to_string();
        let fig_catalog =
            (config.enable_specs && config.enable_fig_specs).then(|| self.fig_specs.catalog());

        // Dispatch special structural tokens first (`EnvVar`, `RedirTarget`).
        match &parsed.active_kind {
            ActiveTokenKind::EnvVar {
                sigil_start_byte,
                style,
                prefix,
            } => {
                if config.enable_live_context {
                    self.collect_env_var_completions(
                        env,
                        *style,
                        prefix,
                        *sigil_start_byte,
                        &mut seen,
                        &mut items,
                    );
                    highlight_query.clone_from(prefix);
                }
                if config.show_parameter_hints {
                    if let Some(resolved) = Self::resolve_spec(&parsed, env, config) {
                        signature = Some(resolved.build_signature(format_context_label(
                            req.cwd,
                            env,
                            req.transport_id,
                            resolved.expects_path(),
                        )));
                    } else if let Some(ref cat) = fig_catalog
                        && let Some(fig_res) = resolve_fig_command_context(cat, &parsed, env)
                    {
                        signature = Some(fig_res.build_signature(format_context_label(
                            req.cwd,
                            env,
                            req.transport_id,
                            fig_res.expects_path(),
                        )));
                    }
                }
                return self.finalize_result(
                    &parsed,
                    &highlight_query,
                    limit,
                    items,
                    signature,
                    loading,
                    false,
                    config.show_parameter_hints,
                );
            }
            ActiveTokenKind::RedirTarget {
                path_prefix,
                path_start_byte,
                ..
            } => {
                if config.enable_live_context {
                    loading |= self.collect_paths_for_env(
                        req,
                        &parsed,
                        path_prefix,
                        true,
                        false,
                        &[],
                        Some(*path_start_byte),
                        limit,
                        &mut seen,
                        &mut items,
                    );
                    highlight_query.clone_from(path_prefix);
                }
                return self.finalize_result(
                    &parsed,
                    &highlight_query,
                    limit,
                    items,
                    None,
                    loading,
                    false,
                    config.show_parameter_hints,
                );
            }
            _ => {}
        }

        // Command position vs argument/subcommand/flag position.
        if parsed.command_name.is_none() {
            if !req.manual_trigger && parsed.in_open_quote {
                if explicit_path {
                    loading |= self.collect_paths_for_env(
                        req,
                        &parsed,
                        token_query,
                        false,
                        false,
                        &[],
                        None,
                        limit,
                        &mut seen,
                        &mut items,
                    );
                }
            } else {
                if !explicit_path {
                    self.collect_command_position(
                        token_query,
                        env,
                        config,
                        req.manual_trigger,
                        &mut seen,
                        &mut items,
                    );
                }
                if explicit_path {
                    loading |= self.collect_paths_for_env(
                        req,
                        &parsed,
                        token_query,
                        false,
                        false,
                        &[],
                        None,
                        limit,
                        &mut seen,
                        &mut items,
                    );
                }
                let seg_query = parsed.segment_raw.trim_start();
                if req.manual_trigger || seg_query.chars().count() >= 2 {
                    let hist_limit = if items.is_empty() {
                        limit
                    } else {
                        MAX_SECONDARY_HISTORY_ITEMS
                    };
                    self.collect_scoped_history(req, seg_query, hist_limit, &mut seen, &mut items);
                }
            }
            return self.finalize_result(
                &parsed,
                &highlight_query,
                limit,
                items,
                None,
                loading,
                false,
                config.show_parameter_hints,
            );
        }

        // Past the command token: resolve native Rust spec FIRST (strict precedence invariant),
        // then fall back to / augment with external Fig JSON specs without ever overriding native entries.
        let cmd_name = parsed.command_name.as_deref().unwrap_or("");
        let resolved = Self::resolve_spec(&parsed, env, config);
        let fig_resolved = fig_catalog
            .as_deref()
            .and_then(|cat| resolve_fig_command_context(cat, &parsed, env));

        if let Some(ref fig_ctx) = fig_resolved {
            let use_fig_primary = match resolved.as_ref() {
                None => true,
                Some(native_ctx) => fig_descended_into_missing_subcommand(native_ctx, fig_ctx),
            };
            if use_fig_primary {
                return self.complete_with_fig_context(req, &parsed, fig_ctx, explicit_path, limit);
            }
        }

        let mut keep_signature_when_empty = false;

        if config.show_parameter_hints
            && let Some(ref r) = resolved
        {
            let ctx_label = format_context_label(req.cwd, env, req.transport_id, r.expects_path());
            signature = Some(r.build_signature(ctx_label));
        }

        // Case A: Filling a value-taking flag (`-o `, `--output=ya`, `-xzf `, `git commit -m `, `git checkout -b `).
        if let Some(ref r) = resolved
            && let Some(pending_flag) = r.pending_flag
            && let Some(arg_spec) = pending_flag.value.as_ref()
        {
            let (val_query, val_replace_start) = match &parsed.active_kind {
                ActiveTokenKind::FlagValue {
                    value_prefix,
                    value_start_byte,
                    ..
                } => (value_prefix.as_str(), Some(*value_start_byte)),
                _ => (token_query, Some(parsed.replace_start_byte)),
            };
            highlight_query = val_query.to_string();

            if arg_spec.source.is_freeform() {
                // Freeform flag value (e.g. `git commit -m `, `git checkout -b `):
                // emit a clean 1-line Parameter Hint Pill with ZERO path/history noise!
                keep_signature_when_empty = true;
                return self.finalize_result(
                    &parsed,
                    &highlight_query,
                    limit,
                    Vec::new(),
                    signature,
                    false,
                    keep_signature_when_empty,
                    config.show_parameter_hints,
                );
            }

            loading |= self.collect_value_source(
                req,
                &parsed,
                arg_spec.source,
                val_query,
                val_replace_start,
                limit,
                &mut seen,
                &mut items,
            );
            keep_signature_when_empty = items.is_empty();
            return self.finalize_result(
                &parsed,
                &highlight_query,
                limit,
                items,
                signature,
                loading,
                keep_signature_when_empty,
                config.show_parameter_hints,
            );
        }

        // Case B: Actively typing a flag (`-...`, Windows `/...` matching spec, `dig +...`).
        let is_spec_non_dash_flag = resolved.as_ref().is_some_and(|r| {
            !r.after_double_dash
                && !token_query.is_empty()
                && (token_query.starts_with('/') || token_query.starts_with('+'))
                && r.all_applicable_flags().iter().any(|f| {
                    f.short.is_some_and(|s| starts_with_ci(s, token_query))
                        || f.long.is_some_and(|l| starts_with_ci(l, token_query))
                })
        });
        let in_flag_slot =
            (parsed.is_flag_position() && !parsed.after_double_dash) || is_spec_non_dash_flag;

        if in_flag_slot {
            if let Some(ref r) = resolved {
                let exact_value_flag = self.collect_spec_flags(
                    r,
                    token_query,
                    TIER_ACTIVE_FLAG,
                    req.manual_trigger,
                    false,
                    &mut seen,
                    &mut items,
                );
                // If user typed an exact short value flag (`git commit -m`), surface its parameter
                // hint in the signature strip as well!
                if let Some(flag) = exact_value_flag
                    && config.show_parameter_hints
                    && let Some(arg) = flag.value.as_ref()
                    && let Some(ref mut sig) = signature
                {
                    sig.active_param = Some(ActiveParamHint {
                        name: arg.name.to_string(),
                        description: if arg.description.is_empty() {
                            flag.description.to_string()
                        } else {
                            arg.description.to_string()
                        },
                        required: arg.required,
                        flag_label: Some(
                            ResolvedCommandContext::format_flag_aliases(flag)
                                .unwrap_or_else(|| flag.primary_token().to_string()),
                        ),
                    });
                    keep_signature_when_empty = true;
                }
                if let Some(ref fig_ctx) = fig_resolved
                    && fig_ctx.subcommand_chain.len() == r.subcommand_chain.len()
                {
                    let native_flags = native_flag_skip_set(r);
                    let _ = collect_fig_options(
                        fig_ctx,
                        &FigOptionCollectParams {
                            query: token_query,
                            base_tier: TIER_FIG_AUGMENT_FLAG,
                            manual_trigger: req.manual_trigger,
                            proactive_only: false,
                            matcher: self.matcher,
                        },
                        Some(&native_flags),
                        &mut seen,
                        &mut items,
                    );
                }
            } else if config.enable_live_context && is_local_fs {
                // Unknown local command without static spec: try read-only Fish completion flags!
                // Never consult local host Fish completions for remote SSH / WSL sessions.
                self.collect_external_fish_flags(
                    cmd_name,
                    token_query,
                    req.manual_trigger,
                    &mut seen,
                    &mut items,
                );
            }

            // History fallback in flag slot ONLY when no spec/external flags matched.
            if items.is_empty() {
                self.collect_scoped_history(
                    req,
                    parsed.segment_raw.trim_start(),
                    limit,
                    &mut seen,
                    &mut items,
                );
            }
            return self.finalize_result(
                &parsed,
                &highlight_query,
                limit,
                items,
                signature,
                loading,
                keep_signature_when_empty,
                config.show_parameter_hints,
            );
        }

        // Case C: Subcommand, positional argument, trailing space, or after `--`.
        if !req.manual_trigger && parsed.in_open_quote {
            let expect_path = resolved
                .as_ref()
                .is_some_and(ResolvedCommandContext::expects_path);
            let dirs_only = resolved
                .as_ref()
                .is_some_and(ResolvedCommandContext::dirs_only);
            if expect_path || explicit_path {
                loading |= self.collect_paths_for_env(
                    req,
                    &parsed,
                    token_query,
                    expect_path,
                    dirs_only,
                    &[],
                    None,
                    limit,
                    &mut seen,
                    &mut items,
                );
            }
            return self.finalize_result(
                &parsed,
                &highlight_query,
                limit,
                items,
                signature,
                loading,
                false,
                config.show_parameter_hints,
            );
        }

        let mut allow_history = true;
        if let Some(ref r) = resolved {
            // 1. Subcommands (Tier 600; missing Fig subcommands augment at Tier 575 without overriding).
            if !r.after_double_dash && !r.active_subcommands.is_empty() {
                self.collect_subcommands(
                    r.active_subcommands,
                    token_query,
                    req.manual_trigger,
                    &mut seen,
                    &mut items,
                );
                if let Some(ref fig_ctx) = fig_resolved
                    && fig_ctx.subcommand_chain.len() == r.subcommand_chain.len()
                    && !fig_ctx.active_subcommands.is_empty()
                {
                    let native_subs = native_subcommand_skip_set(r);
                    collect_fig_subcommands(
                        fig_ctx.active_subcommands,
                        &FigSubcommandCollectParams {
                            query: token_query,
                            base_tier: TIER_FIG_AUGMENT_SUBCOMMAND,
                            manual_trigger: req.manual_trigger,
                            matcher: self.matcher,
                        },
                        Some(&native_subs),
                        &mut seen,
                        &mut items,
                    );
                }
            }

            // 2. Active positional `ArgSpec` (Tier 540..580).
            if let Some(arg_spec) = r.active_arg_spec() {
                if arg_spec.source.is_freeform() {
                    if explicit_path {
                        loading |= self.collect_paths_for_env(
                            req,
                            &parsed,
                            token_query,
                            false,
                            false,
                            &[],
                            None,
                            limit,
                            &mut seen,
                            &mut items,
                        );
                    }
                    // Show signature pill on trailing space when a command has a named required
                    // positional parameter and no selectable completions were found.
                    if parsed.trailing_space && arg_spec.required {
                        keep_signature_when_empty = true;
                    }
                } else {
                    loading |= self.collect_value_source(
                        req,
                        &parsed,
                        arg_spec.source,
                        token_query,
                        None,
                        limit,
                        &mut seen,
                        &mut items,
                    );
                }
            } else if explicit_path {
                loading |= self.collect_paths_for_env(
                    req,
                    &parsed,
                    token_query,
                    false,
                    false,
                    &[],
                    None,
                    limit,
                    &mut seen,
                    &mut items,
                );
            }

            // If user typed an explicit path prefix (e.g. `./foo`) even when `ArgSpec` wasn't a path:
            if explicit_path && !r.expects_path() {
                loading |= self.collect_paths_for_env(
                    req,
                    &parsed,
                    token_query,
                    false,
                    false,
                    &[],
                    None,
                    limit,
                    &mut seen,
                    &mut items,
                );
            }

            // 3. Proactive common flags after trailing space (Tier 460), or full flags on manual trigger.
            let should_show_proactive_flags = !r.after_double_dash
                && r.active_subcommands.is_empty()
                && (parsed.trailing_space || req.manual_trigger);
            if should_show_proactive_flags {
                let common_only = !req.manual_trigger;
                let base_tier = if common_only {
                    TIER_PROACTIVE_FLAG
                } else {
                    TIER_MANUAL_FLAG
                };
                let _ = self.collect_spec_flags(
                    r,
                    if parsed.trailing_space {
                        ""
                    } else {
                        token_query
                    },
                    base_tier,
                    req.manual_trigger,
                    common_only,
                    &mut seen,
                    &mut items,
                );
            }

            // Do not pollute explicit path or exact-matched freeform commands with unrelated noise.
            if r.active_arg_spec().is_some_and(|a| a.source.is_freeform())
                && !parsed.trailing_space
                && items.is_empty()
                && !req.manual_trigger
                && token_query.len() < 2
            {
                allow_history = false;
            }
        } else if explicit_path || (req.manual_trigger && parsed.trailing_space) {
            loading |= self.collect_paths_for_env(
                req,
                &parsed,
                token_query,
                req.manual_trigger,
                false,
                &[],
                None,
                limit,
                &mut seen,
                &mut items,
            );
        }

        // 4. Secondary scoped history (Tier 200..360 — NEVER outranks live state!).
        if allow_history {
            let hist_limit = if items.is_empty() {
                limit
            } else {
                MAX_SECONDARY_HISTORY_ITEMS
            };
            self.collect_scoped_history(
                req,
                parsed.segment_raw.trim_start(),
                hist_limit,
                &mut seen,
                &mut items,
            );
        }

        self.finalize_result(
            &parsed,
            &highlight_query,
            limit,
            items,
            signature,
            loading,
            keep_signature_when_empty,
            config.show_parameter_hints,
        )
    }

    fn complete_with_fig_context(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        fig: &ResolvedFigContext<'_>,
        explicit_path: bool,
        limit: usize,
    ) -> CompletionResult {
        let mut seen: HashSet<String> = HashSet::with_capacity(limit * 4);
        let mut items: Vec<CompletionItem> = Vec::with_capacity(limit * 4);
        let context_label =
            format_context_label(req.cwd, req.env, req.transport_id, fig.expects_path());
        let plan = evaluate_fig_context(
            fig,
            &FigEvalContextParams {
                parsed,
                dialect: req.env.shell,
                explicit_path,
                manual_trigger: req.manual_trigger,
                show_parameter_hints: req.config.show_parameter_hints,
                context_label,
                limit,
                max_secondary_history: MAX_SECONDARY_HISTORY_ITEMS,
                matcher: self.matcher,
            },
            &mut seen,
            &mut items,
        );

        let mut loading = false;
        if let Some(pr) = plan.path_request {
            loading |= self.collect_paths_for_env(
                req,
                parsed,
                &pr.query,
                pr.expect_path,
                pr.dirs_only,
                &[],
                pr.replace_start_byte,
                limit,
                &mut seen,
                &mut items,
            );
        }
        if let Some(hist_limit) = plan.history_limit {
            self.collect_scoped_history(
                req,
                parsed.segment_raw.trim_start(),
                hist_limit,
                &mut seen,
                &mut items,
            );
        }
        let keep_sig =
            plan.keep_signature_when_empty || (items.is_empty() && fig.pending_option.is_some());
        self.finalize_result(
            parsed,
            &plan.highlight_query,
            limit,
            items,
            plan.signature,
            loading,
            keep_sig,
            req.config.show_parameter_hints,
        )
    }

    // -----------------------------------------------------------------------
    // Internal Collectors
    // -----------------------------------------------------------------------

    fn resolve_spec(
        parsed: &ParsedCommandLine,
        env: &SessionEnvSnapshot,
        config: &IntelliSenseConfig,
    ) -> Option<ResolvedCommandContext<'static>> {
        if !config.enable_specs {
            return None;
        }
        if config.filter_by_environment {
            resolve_command_context(parsed, env)
        } else {
            // Unfiltered fallback: resolve against current env first, else synthesize a permissive
            // snapshot so disabled env-filtering still provides specs for any catalog command.
            resolve_command_context(parsed, env).or_else(|| {
                let cmd_name = parsed.command_name.as_deref()?;
                let matched = all_specs().iter().find(|s| s.matches_token(cmd_name))?;
                let synthetic = permissive_env_for_spec(matched, env);
                resolve_command_context(parsed, &synthetic)
            })
        }
    }

    fn collect_command_position(
        &self,
        query: &str,
        env: &SessionEnvSnapshot,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let case_insensitive =
            env.os.is_case_insensitive_commands() || env.shell.is_windows_shell();

        let exact_known = !manual_trigger
            && (env.is_builtin(query)
                || (config.enable_specs && lookup_spec(query, env).is_some())
                || (env.has_probed_path && env.is_command_available(query)));
        let prefix_only = !manual_trigger && (query.chars().count() <= 2 || exact_known);

        // 1. Platform- and PATH-filtered CLI specs & builtins (Tier 520).
        if config.enable_specs {
            let specs_iter: Vec<&'static CommandSpec> = if config.filter_by_environment {
                specs_for_env(env).collect()
            } else {
                all_specs().iter().collect()
            };

            for spec in specs_iter {
                if !manual_trigger && spec.name.eq_ignore_ascii_case(query) {
                    continue;
                }
                if prefix_only && !starts_with_ci(spec.name, query) {
                    continue;
                }
                let Some(raw_score) = self.matcher.score_fast(q_bytes, query, spec.name) else {
                    continue;
                };
                let dedup_key = if case_insensitive {
                    spec.name.to_ascii_lowercase()
                } else {
                    spec.name.to_string()
                };
                if !seen.insert(dedup_key) {
                    continue;
                }
                let kind = if spec.is_builtin {
                    CompletionKind::Builtin
                } else {
                    CompletionKind::Command
                };
                let prefix_bonus = if starts_with_ci(spec.name, query) {
                    20
                } else {
                    0
                };
                let chains_next = !spec.subcommands.is_empty()
                    || !spec.args.is_empty()
                    || spec.flags.iter().any(|f| f.common);
                out.push(
                    CompletionItem::new(spec.name, spec.name, kind)
                        .with_description(spec.description)
                        .with_score(TIER_COMMAND_SPEC + scale_fuzzy_score(raw_score) + prefix_bonus)
                        .with_source_tag(if spec.is_builtin { "Builtin" } else { "Spec" })
                        .with_append_space(true)
                        .with_chains_next(chains_next),
                );
            }
        }

        // 2. Shell builtins not already emitted from specs (Tier 515).
        for &builtin in env.builtins {
            if !manual_trigger && builtin.eq_ignore_ascii_case(query) {
                continue;
            }
            if prefix_only && !starts_with_ci(builtin, query) {
                continue;
            }
            let Some(raw_score) = self.matcher.score_fast(q_bytes, query, builtin) else {
                continue;
            };
            let dedup_key = if case_insensitive {
                builtin.to_ascii_lowercase()
            } else {
                builtin.to_string()
            };
            if !seen.insert(dedup_key) {
                continue;
            }
            out.push(
                CompletionItem::new(builtin, builtin, CompletionKind::Builtin)
                    .with_description("Shell builtin")
                    .with_score(TIER_COMMAND_SPEC - 5 + scale_fuzzy_score(raw_score))
                    .with_source_tag("Builtin")
                    .with_append_space(true)
                    .with_chains_next(false),
            );
        }

        // 2b. External Fig/withfig JSON specs (Tier 500 — strictly behind native specs & builtins).
        if config.enable_specs && config.enable_fig_specs {
            let catalog = self.fig_specs.catalog();
            collect_fig_command_completions(
                &catalog,
                &FigCommandCollectParams {
                    query,
                    env,
                    filter_by_environment: config.filter_by_environment,
                    manual_trigger,
                    prefix_only,
                    matcher: self.matcher,
                },
                seen,
                out,
            );
        }

        // 3. Installed `$PATH` executables not covered by static specs (Tier 440).
        if config.enable_live_context {
            for exec in env.executables.iter() {
                let name = exec.name.as_ref();
                if !manual_trigger && name.eq_ignore_ascii_case(query) {
                    continue;
                }
                if prefix_only && !starts_with_ci(name, query) {
                    continue;
                }
                if config.filter_by_environment && !is_command_compatible_with_env(name, env) {
                    continue;
                }
                let Some(raw_score) = self.matcher.score_fast(q_bytes, query, name) else {
                    continue;
                };
                let dedup_key = if case_insensitive {
                    name.to_ascii_lowercase()
                } else {
                    name.to_string()
                };
                if !seen.insert(dedup_key) {
                    continue;
                }
                let desc = exec.full_path.as_deref().unwrap_or("Installed executable");
                out.push(
                    CompletionItem::new(name, name, CompletionKind::Command)
                        .with_description(desc)
                        .with_score(TIER_PATH_EXECUTABLE + scale_fuzzy_score(raw_score))
                        .with_source_tag("PATH")
                        .with_append_space(true)
                        .with_chains_next(false),
                );
            }
        }
    }

    fn collect_subcommands(
        &self,
        subcommands: &[SubcommandSpec],
        query: &str,
        manual_trigger: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let prefix_only = !manual_trigger
            && ((!query.is_empty() && query.chars().count() <= 2)
                || subcommands.iter().any(|s| {
                    s.name.eq_ignore_ascii_case(query)
                        || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(query))
                }));

        for (order_idx, sub) in subcommands.iter().enumerate() {
            if !manual_trigger && sub.name.eq_ignore_ascii_case(query) {
                continue;
            }
            if prefix_only && !starts_with_ci(sub.name, query) {
                continue;
            }
            let Some(raw_score) = self.matcher.score_fast(q_bytes, query, sub.name) else {
                continue;
            };
            if !seen.insert(format!("sub:{}", sub.name)) {
                continue;
            }
            let order_bonus = if query.is_empty() {
                usize_to_i32_sat(subcommands.len().saturating_sub(order_idx).min(32))
            } else {
                0
            };
            let chains_next = !sub.subcommands.is_empty()
                || !sub.args.is_empty()
                || sub.flags.iter().any(|f| f.common);
            out.push(
                CompletionItem::new(sub.name, sub.name, CompletionKind::Subcommand)
                    .with_description(sub.description)
                    .with_score(TIER_SUBCOMMAND + scale_fuzzy_score(raw_score) + order_bonus)
                    .with_source_tag("Spec")
                    .with_append_space(true)
                    .with_chains_next(chains_next),
            );
        }
    }

    /// Collects non-excluded spec flags; returns any exact-matched value-taking flag so the caller
    /// can enrich the signature strip with its active parameter hint.
    #[allow(
        clippy::too_many_arguments,
        reason = "internal flag collector threads resolved context, scoring knobs, and mutable dedup/output buffers"
    )]
    fn collect_spec_flags<'a>(
        &self,
        resolved: &ResolvedCommandContext<'a>,
        query: &str,
        base_tier: i32,
        manual_trigger: bool,
        common_only: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> Option<&'a FlagSpec> {
        let flags = resolved.all_applicable_flags();
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let mut exact_value_flag: Option<&'a FlagSpec> = None;

        let exact_exists = !manual_trigger
            && !query.is_empty()
            && flags
                .iter()
                .any(|f| f.short == Some(query) || f.long == Some(query));

        for (order_idx, flag) in flags.iter().enumerate() {
            if common_only && !flag.common {
                continue;
            }
            if resolved.is_flag_excluded(flag) {
                continue;
            }

            let is_exact =
                !query.is_empty() && (flag.short == Some(query) || flag.long == Some(query));
            if is_exact && flag.takes_value() {
                exact_value_flag = Some(flag);
            }
            if !manual_trigger && is_exact && !flag.takes_value() {
                continue;
            }
            if exact_exists
                && !is_exact
                && !flag.long.is_some_and(|l| starts_with_ci(l, query))
                && !flag.short.is_some_and(|s| starts_with_ci(s, query))
            {
                continue;
            }

            let best_score = if query.is_empty() {
                Some(0)
            } else {
                let s_long = flag
                    .long
                    .and_then(|l| self.matcher.score_fast(q_bytes, query, l));
                let s_short = flag
                    .short
                    .and_then(|s| self.matcher.score_fast(q_bytes, query, s));
                match (s_long, s_short) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (Some(a), None) | (None, Some(a)) => Some(a),
                    (None, None) => None,
                }
            };
            let Some(raw_score) = best_score else {
                continue;
            };

            let label = match (flag.short, flag.long) {
                (Some(s), Some(l)) => format!("{l}, {s}"),
                (None, Some(l)) => l.to_string(),
                (Some(s), None) => s.to_string(),
                (None, None) => continue,
            };
            if !seen.insert(format!("flag:{label}")) {
                continue;
            }

            let insert_text = if query.starts_with('-')
                && !query.starts_with("--")
                && let Some(s) = flag.short
                && starts_with_ci(s, query)
            {
                s.to_string()
            } else {
                flag.primary_token().to_string()
            };

            let detail = flag.value.as_ref().map(|arg| format!("<{}>", arg.name));
            let common_bonus = if flag.common { 20 } else { 0 };
            let order_bonus = if query.is_empty() {
                usize_to_i32_sat(flags.len().saturating_sub(order_idx).min(16))
            } else {
                0
            };

            let mut item = CompletionItem::new(label, insert_text, CompletionKind::Flag)
                .with_optional_detail(detail)
                .with_description(flag.description)
                .with_score(base_tier + common_bonus + order_bonus + scale_fuzzy_score(raw_score))
                .with_source_tag("Spec")
                .with_append_space(true)
                .with_common(flag.common)
                .with_chains_next(flag.takes_value());
            if let Some(aliases) = ResolvedCommandContext::format_flag_aliases(flag) {
                item = item.with_flag_aliases(aliases);
            }
            out.push(item);
        }

        exact_value_flag
    }

    fn collect_external_fish_flags(
        &self,
        cmd_name: &str,
        query: &str,
        manual_trigger: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let hints = self.dynamic.lock().lookup_external_flags(cmd_name);
        if hints.is_empty() {
            return;
        }
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();

        for hint in hints.iter() {
            let short = hint.short.as_deref();
            let long = hint.long.as_deref();
            if !manual_trigger && (short == Some(query) || long == Some(query)) {
                continue;
            }
            let score = match (
                long.and_then(|l| self.matcher.score_fast(q_bytes, query, l)),
                short.and_then(|s| self.matcher.score_fast(q_bytes, query, s)),
            ) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            };
            let Some(raw_score) = score else {
                continue;
            };
            let label = match (short, long) {
                (Some(s), Some(l)) => format!("{l}, {s}"),
                (None, Some(l)) => l.to_string(),
                (Some(s), None) => s.to_string(),
                (None, None) => continue,
            };
            if !seen.insert(format!("flag:{label}")) {
                continue;
            }
            let insert_text = if query.starts_with('-')
                && !query.starts_with("--")
                && let Some(s) = short
                && starts_with_ci(s, query)
            {
                s.to_string()
            } else {
                long.or(short).unwrap_or("").to_string()
            };
            let mut item = CompletionItem::new(label, insert_text, CompletionKind::Flag)
                .with_description(&hint.description)
                .with_score(TIER_ACTIVE_FLAG - 20 + scale_fuzzy_score(raw_score))
                .with_source_tag("fish")
                .with_append_space(true)
                .with_chains_next(hint.takes_value);
            if let (Some(s), Some(l)) = (short, long) {
                item = item.with_flag_aliases(format!("{s}, {l}"));
            }
            out.push(item);
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal value-source dispatcher passes request context, slice range, limit, and mutable buffers"
    )]
    fn collect_value_source(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        source: ValueSource,
        query: &str,
        replace_start_byte: Option<usize>,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> bool {
        match source {
            ValueSource::Freeform => false,
            ValueSource::Enum(values) => {
                self.collect_enum_values(
                    values,
                    query,
                    req.env.shell,
                    parsed.quote_state,
                    replace_start_byte,
                    seen,
                    out,
                );
                false
            }
            ValueSource::Path {
                dirs_only,
                extensions,
            } => self.collect_paths_for_env(
                req,
                parsed,
                query,
                true,
                dirs_only,
                extensions,
                replace_start_byte,
                limit,
                seen,
                out,
            ),
            ValueSource::Dynamic(kind) => {
                if !req.config.enable_live_context {
                    return false;
                }
                self.collect_dynamic_provider(
                    req,
                    parsed,
                    kind,
                    query,
                    replace_start_byte,
                    seen,
                    out,
                )
            }
            ValueSource::AnyOf(sources) => {
                let mut any_loading = false;
                for &sub_src in sources {
                    any_loading |= self.collect_value_source(
                        req,
                        parsed,
                        sub_src,
                        query,
                        replace_start_byte,
                        limit,
                        seen,
                        out,
                    );
                }
                any_loading
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal enum value collector passes dialect, quote state, replace offset, and mutable buffers"
    )]
    fn collect_enum_values(
        &self,
        values: &[EnumValue],
        query: &str,
        dialect: ShellDialect,
        quote_state: QuoteState,
        replace_start_byte: Option<usize>,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();

        for (order_idx, ev) in values.iter().enumerate() {
            let Some(raw_score) = self.matcher.score_fast(q_bytes, query, ev.value) else {
                continue;
            };
            if !seen.insert(format!("val:{}", ev.value)) {
                continue;
            }
            let order_bonus = if query.is_empty() {
                usize_to_i32_sat(values.len().saturating_sub(order_idx).min(24))
            } else {
                0
            };
            let append_space = !ev.value.ends_with('=');
            let insert_text = if quote_state == QuoteState::None {
                ev.value.to_string()
            } else {
                escape_for_shell(ev.value, dialect, quote_state, false)
            };
            out.push(
                CompletionItem::new(ev.value, insert_text, CompletionKind::ArgValue)
                    .with_description(ev.description)
                    .with_score(TIER_LIVE_VALUE + scale_fuzzy_score(raw_score) + order_bonus)
                    .with_source_tag("Spec")
                    .with_append_space(append_space)
                    .with_replace_start_byte(replace_start_byte)
                    .with_chains_next(false),
            );
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal dynamic provider collector threads request, parsed state, provider kind, and output buffers"
    )]
    fn collect_dynamic_provider(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        kind: DynamicProviderKind,
        query: &str,
        replace_start_byte: Option<usize>,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> bool {
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let is_local_fs = req.env.is_local && !req.env.is_remote_or_wsl;

        // Remote SSH Git branch/tag probe via `RemoteCommandRunner`.
        if !is_local_fs
            && matches!(
                kind,
                DynamicProviderKind::GitBranches
                    | DynamicProviderKind::GitTags
                    | DynamicProviderKind::GitRefs
            )
            && let Some(sid) = req.session_id
        {
            let (refs, loading) = self.remote.lookup_remote_git_refs(
                sid,
                req.cwd,
                req.allow_remote_bg_fetch,
                req.bg_ready_notify,
            );
            for (idx, r) in refs.iter().enumerate() {
                let wanted = match kind {
                    DynamicProviderKind::GitBranches => !r.is_tag,
                    DynamicProviderKind::GitTags => r.is_tag,
                    DynamicProviderKind::GitRefs => true,
                    _ => false,
                };
                if !wanted {
                    continue;
                }
                let Some(raw_score) = self.matcher.score_fast(q_bytes, query, &r.name) else {
                    continue;
                };
                if !seen.insert(format!("git:{}", r.name)) {
                    continue;
                }
                let primary_bonus = if r.is_head { 20 } else { 0 };
                let order_bonus = if query.is_empty() {
                    usize_to_i32_sat(refs.len().saturating_sub(idx).min(16))
                } else {
                    0
                };
                let desc = if r.is_tag {
                    "Remote git tag"
                } else if r.is_head {
                    "Current remote branch"
                } else {
                    "Remote git branch"
                };
                let mut item = CompletionItem::new(&r.name, &r.name, CompletionKind::GitRef)
                    .with_description(desc)
                    .with_score(
                        TIER_LIVE_VALUE
                            + primary_bonus
                            + order_bonus
                            + scale_fuzzy_score(raw_score),
                    )
                    .with_source_tag("SSH • git")
                    .with_append_space(true)
                    .with_replace_start_byte(replace_start_byte)
                    .with_common(r.is_head);
                if r.is_head {
                    item = item.with_detail("HEAD");
                }
                out.push(item);
            }
            return loading;
        }

        let dyn_res = self.dynamic.lock().query(
            kind,
            req.cwd,
            req.env,
            req.allow_sync_fs || req.allow_fast_sync_fallback,
            req.bg_ready_notify,
        );

        for (idx, cand) in dyn_res.candidates.iter().enumerate() {
            let Some(raw_score) = self.matcher.score_fast(q_bytes, query, &cand.label) else {
                continue;
            };
            let insert_text = if cand.kind.is_path() || parsed.quote_state != QuoteState::None {
                escape_for_shell(
                    &cand.insert_text,
                    req.env.shell,
                    parsed.quote_state,
                    cand.kind == CompletionKind::Directory,
                )
            } else {
                cand.insert_text.clone()
            };
            let dedup_key = if cand.kind.is_path() {
                format!("path:{insert_text}")
            } else {
                format!("dyn:{:?}:{insert_text}", cand.kind)
            };
            if !seen.insert(dedup_key) {
                continue;
            }
            let primary_bonus = if cand.is_primary { 20 } else { 0 };
            let order_bonus = if query.is_empty() {
                usize_to_i32_sat(dyn_res.candidates.len().saturating_sub(idx).min(16))
            } else {
                0
            };
            let score =
                TIER_LIVE_VALUE + primary_bonus + order_bonus + scale_fuzzy_score(raw_score);
            let mut item = cand
                .clone()
                .into_completion_item(score)
                .with_replace_start_byte(replace_start_byte);
            item.insert_text = insert_text;
            out.push(item);
        }

        dyn_res.loading
    }

    fn collect_env_var_completions(
        &self,
        env: &SessionEnvSnapshot,
        style: EnvVarStyle,
        prefix: &str,
        sigil_start_byte: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let candidates = complete_env_vars(env, style);
        let prefix_lower = prefix.to_ascii_lowercase();
        let p_bytes = prefix_lower.as_bytes();

        for (idx, cand) in candidates.into_iter().enumerate() {
            let raw_name = extract_env_var_name(&cand.label, style);
            let Some(raw_score) = self.matcher.score_fast(p_bytes, prefix, raw_name) else {
                continue;
            };
            if !seen.insert(format!("env:{}", cand.insert_text)) {
                continue;
            }
            let order_bonus = if prefix.is_empty() {
                16i32.saturating_sub(usize_to_i32_sat(idx.min(16)))
            } else {
                0
            };
            let score = TIER_LIVE_VALUE + order_bonus + scale_fuzzy_score(raw_score);
            out.push(
                cand.into_completion_item(score)
                    .with_replace_start_byte(Some(sigil_start_byte))
                    .with_append_space(false),
            );
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal path router forwards local/remote path filters, replace range, limit, and output buffers"
    )]
    fn collect_paths_for_env(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        token: &str,
        expect_path: bool,
        dirs_only: bool,
        extensions: &[&str],
        replace_start_byte: Option<usize>,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> bool {
        let is_local_fs = req.env.is_local && !req.env.is_remote_or_wsl;
        if is_local_fs {
            if !req.config.enable_paths
                || !PathProvider::should_suggest_paths_in_context(
                    token,
                    expect_path,
                    parsed.after_double_dash,
                )
            {
                return false;
            }
            return self.collect_local_paths_v2(
                req,
                parsed,
                token,
                dirs_only,
                extensions,
                replace_start_byte,
                limit,
                seen,
                out,
            );
        }

        // Remote SSH / WSL session: NEVER consult local `PathProvider`.
        if !req.config.enable_remote_paths {
            return false;
        }
        let Some(sid) = req.session_id else {
            return false;
        };
        if !should_suggest_remote_paths_in_context(token, expect_path, parsed.after_double_dash) {
            return false;
        }
        self.collect_remote_paths_v2(
            req,
            parsed,
            sid,
            token,
            dirs_only,
            extensions,
            replace_start_byte,
            limit,
            seen,
            out,
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal local path collector passes filter flags, replace range, limit, and mutable output buffers"
    )]
    fn collect_local_paths_v2(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        token: &str,
        dirs_only: bool,
        extensions: &[&str],
        replace_start_byte: Option<usize>,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> bool {
        let opts = PathCompleteOptions {
            dirs_only,
            extensions,
            dialect: req.env.shell,
            quote_state: parsed.quote_state,
            allow_sync_fs: req.allow_sync_fs,
            allow_fast_sync_fallback: req.allow_fast_sync_fallback,
            include_dot_navigation: true,
        };
        let Some(res) =
            self.paths
                .lock()
                .complete_paths_v2(token, req.cwd, &opts, req.bg_ready_notify)
        else {
            return false;
        };

        let query_lower = res.query_segment.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let mut scored: Vec<(i32, usize)> = Vec::with_capacity(res.items.len());

        for (idx, item) in res.items.iter().enumerate() {
            let stem = item.label.trim_end_matches(['/', '\\']);
            let is_dot_nav = stem == "." || stem == "..";
            let raw_score = if is_dot_nav && (token == "." || token == "..") {
                360
            } else if let Some(s) = self.matcher.score_fast(q_bytes, &res.query_segment, stem) {
                s
            } else {
                continue;
            };
            let is_dir = item.kind == CompletionKind::Directory;
            let base = if is_dir {
                TIER_DIRECTORY + if dirs_only { 20 } else { 0 }
            } else {
                TIER_FILE
            };
            let order_bonus = if res.query_segment.is_empty() {
                usize_to_i32_sat(res.items.len().saturating_sub(idx).min(32))
            } else {
                0
            };
            scored.push((base + scale_fuzzy_score(raw_score) + order_bonus, idx));
        }

        partial_top_k(&mut scored, limit.saturating_mul(2));
        for (score, idx) in scored {
            let mut item = res.items[idx].clone();
            if !req.manual_trigger && item.kind == CompletionKind::File && item.insert_text == token
            {
                continue;
            }
            if !seen.insert(format!("path:{}", item.insert_text)) {
                continue;
            }
            item.score = score;
            if let Some(start) = replace_start_byte {
                item.replace_start_byte = Some(start);
            }
            out.push(item);
        }

        res.loading
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal remote path collector passes session, filter flags, replace range, limit, and output buffers"
    )]
    fn collect_remote_paths_v2(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        session_id: SessionId,
        token: &str,
        dirs_only: bool,
        extensions: &[&str],
        replace_start_byte: Option<usize>,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> bool {
        let ttl = req.config.remote_path_ttl();
        let Some(lookup) = self.remote.lookup_dir_entries(
            session_id,
            token,
            req.cwd,
            ttl,
            req.allow_remote_bg_fetch,
            req.bg_ready_notify,
        ) else {
            return false;
        };

        let is_loading = self.remote.in_flight_dir(session_id).is_some();

        if (token == "." || token == "..")
            && (!lookup.entries.is_empty()
                || self.remote.has_connected_session(session_id)
                || self.remote.has_remote_exec(session_id))
            && seen.insert(format!("path:{token}/"))
        {
            let label = format!("{token}/");
            let insert_text = escape_for_shell(&label, req.env.shell, parsed.quote_state, true);
            out.push(
                CompletionItem::new(label, insert_text, CompletionKind::Directory)
                    .with_detail("SSH")
                    .with_description("Remote directory")
                    .with_score(TIER_DIRECTORY + 180)
                    .with_source_tag("SSH")
                    .with_append_space(false)
                    .with_replace_start_byte(replace_start_byte)
                    .with_chains_next(true),
            );
        }

        if lookup.entries.is_empty() {
            return is_loading;
        }

        let show_hidden = lookup.query_segment.starts_with('.');
        let query_lower = lookup.query_segment.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let mut scored: Vec<(i32, usize)> = Vec::with_capacity(lookup.entries.len());

        for (idx, entry) in lookup.entries.iter().enumerate() {
            if dirs_only && !entry.is_dir {
                continue;
            }
            if !show_hidden && entry.is_hidden {
                continue;
            }
            if !entry.is_dir
                && !extensions.is_empty()
                && !matches_extensions(&entry.name, extensions)
            {
                continue;
            }
            if let Some(raw_score) =
                self.matcher
                    .score_fast(q_bytes, &lookup.query_segment, &entry.name)
            {
                let base = if entry.is_dir {
                    TIER_DIRECTORY + if dirs_only { 20 } else { 0 }
                } else {
                    TIER_FILE
                };
                let order_bonus = if lookup.query_segment.is_empty() {
                    usize_to_i32_sat(lookup.entries.len().saturating_sub(idx).min(32))
                } else {
                    0
                };
                scored.push((base + scale_fuzzy_score(raw_score) + order_bonus, idx));
            }
        }
        partial_top_k(&mut scored, limit.saturating_mul(2));

        for (score, idx) in scored {
            let entry = &lookup.entries[idx];
            let display_name = if entry.is_dir {
                format!("{}/", entry.name)
            } else {
                entry.name.clone()
            };
            let raw_joined = format!("{}{}", lookup.display_prefix, display_name);
            let insert_text =
                escape_for_shell(&raw_joined, req.env.shell, parsed.quote_state, entry.is_dir);
            if !req.manual_trigger && !entry.is_dir && insert_text == token {
                continue;
            }
            if !seen.insert(format!("path:{insert_text}")) {
                continue;
            }
            let kind = if entry.is_dir {
                CompletionKind::Directory
            } else {
                CompletionKind::File
            };
            let description = if entry.is_dir {
                if entry.is_symlink {
                    "Remote symlink directory"
                } else {
                    "Remote directory"
                }
            } else if entry.is_symlink {
                "Remote symlink"
            } else {
                "Remote file"
            };
            out.push(
                CompletionItem::new(display_name, insert_text, kind)
                    .with_detail(if entry.is_symlink { "symlink" } else { "SSH" })
                    .with_description(description)
                    .with_score(score)
                    .with_source_tag("SSH")
                    .with_append_space(!entry.is_dir)
                    .with_replace_start_byte(replace_start_byte)
                    .with_chains_next(entry.is_dir),
            );
        }

        is_loading
    }

    /// Collects strictly scoped, environment-filtered secondary history (`200..=360`).
    ///
    /// **Zero SSH/WSL Local History Leak**: when `!env.is_local || env.is_remote_or_wsl`, NEVER
    /// consults the local [`HistoryStore`]! Only queries that session's isolated remote history.
    fn collect_scoped_history(
        &self,
        req: &CompletionRequest<'_>,
        segment_query: &str,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        if segment_query.is_empty() || limit == 0 {
            return;
        }
        let Some(parsed_q) = PreParsedHistoryQuery::parse(segment_query) else {
            return;
        };

        let is_true_local = req.env.is_local && !req.env.is_remote_or_wsl;
        let strict_auto = !req.manual_trigger;
        let mut seen_normalized: HashSet<String> = HashSet::with_capacity(limit * 2);
        let mut prefix_bucket_counts: HashMap<String, usize> = HashMap::with_capacity(limit * 2);

        if is_true_local {
            if !req.config.enable_history {
                return;
            }
            let guard = self.history.read();
            collect_history_from_store(
                &guard,
                &parsed_q,
                limit,
                strict_auto,
                req.env,
                req.config.filter_by_environment,
                0,
                None,
                &mut seen_normalized,
                &mut prefix_bucket_counts,
                seen,
                out,
            );
        } else if req.config.enable_remote_history
            && let Some(sid) = req.session_id
        {
            if req.allow_remote_bg_fetch {
                self.remote
                    .ensure_remote_history_loading(sid, req.bg_ready_notify.cloned());
            }
            self.remote.with_session_history(sid, |remote_store| {
                collect_history_from_store(
                    remote_store,
                    &parsed_q,
                    limit,
                    strict_auto,
                    req.env,
                    req.config.filter_by_environment,
                    10,
                    Some("SSH"),
                    &mut seen_normalized,
                    &mut prefix_bucket_counts,
                    seen,
                    out,
                );
            });
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal finalizer combines ranking, match-index highlighting, and signature visibility options"
    )]
    fn finalize_result(
        &self,
        parsed: &ParsedCommandLine,
        highlight_query: &str,
        limit: usize,
        mut items: Vec<CompletionItem>,
        signature: Option<CommandSignature>,
        loading: bool,
        keep_signature_when_empty: bool,
        show_parameter_hints: bool,
    ) -> CompletionResult {
        let cmp = |a: &CompletionItem, b: &CompletionItem| {
            b.score
                .cmp(&a.score)
                .then_with(|| kind_tiebreak_rank(a.kind).cmp(&kind_tiebreak_rank(b.kind)))
                .then_with(|| a.label.len().cmp(&b.label.len()))
                .then_with(|| a.label.cmp(&b.label))
        };
        if items.len() > limit {
            items.select_nth_unstable_by(limit, cmp);
            items.truncate(limit);
        }
        items.sort_unstable_by(cmp);

        let seg_query = parsed.segment_raw.trim_start();
        for item in &mut items {
            if item.replace_segment {
                collect_history_match_indices(seg_query, &item.label, &mut item.match_indices);
            } else if item.kind == CompletionKind::Flag {
                collect_flag_match_indices(
                    self.matcher,
                    highlight_query,
                    &item.label,
                    &mut item.match_indices,
                );
            } else if item.kind.is_path() {
                let base_q = highlight_query
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(highlight_query);
                self.matcher
                    .collect_match_indices(base_q, &item.label, &mut item.match_indices);
            } else {
                self.matcher.collect_match_indices(
                    highlight_query,
                    &item.label,
                    &mut item.match_indices,
                );
            }
        }

        let final_signature = if !show_parameter_hints {
            None
        } else if !items.is_empty() || keep_signature_when_empty {
            signature
        } else {
            None
        };

        CompletionResult {
            items,
            signature: final_signature,
            loading,
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal history collector threads store, parsed query, env filter, remote tiebreak, and dedup maps"
)]
fn collect_history_from_store(
    store: &HistoryStore,
    parsed: &PreParsedHistoryQuery,
    limit: usize,
    strict_auto: bool,
    env: &SessionEnvSnapshot,
    filter_by_env: bool,
    remote_tiebreak: i32,
    detail_prefix: Option<&str>,
    seen_normalized: &mut HashSet<String>,
    prefix_bucket_counts: &mut HashMap<String, usize>,
    seen: &mut HashSet<String>,
    out: &mut Vec<CompletionItem>,
) {
    if store.is_empty() || limit == 0 {
        return;
    }

    let entries = store.entries();
    let latest_seq = store.latest_seq();
    let target_k = limit.saturating_mul(6).max(16);
    let mut scored: Vec<(i32, usize)> = Vec::with_capacity(target_k.min(256));

    let score_idx =
        |idx: usize, finder: Option<&memmem::Finder<'_>>, out_v: &mut Vec<(i32, usize)>| {
            let cand_lower = store.entry_lower(idx);
            let cmd_end = store.first_cmd_end(idx);
            if let Some(raw_match) =
                score_history_indexed(parsed, cand_lower, cmd_end, strict_auto, finder)
            {
                let entry = &entries[idx];
                if filter_by_env
                    && !is_history_entry_compatible(&entry.command, store.entry_dialect(idx), env)
                {
                    return;
                }
                let meta = history_meta_bonus(entry.frequency, entry.last_used_seq, latest_seq);
                let total =
                    (TIER_HISTORY_BASE + scale_history_match(raw_match) + meta + remote_tiebreak)
                        .min(HISTORY_MAX_TOTAL_SCORE);
                out_v.push((total, idx));
            }
        };

    if strict_auto {
        if parsed.has_ws || parsed.trailing_space {
            if let Some(bucket) = store.bucket_for_command(&parsed.lower_q_cmd) {
                for &idx in bucket {
                    score_idx(idx as usize, None, &mut scored);
                }
            }
        } else if let Some(first_b) = parsed.lower_trimmed.bytes().next() {
            let bucket = if first_b < 128 {
                store.bucket_for_first_byte(first_b)
            } else {
                store.non_ascii_indices()
            };
            for &idx in bucket {
                score_idx(idx as usize, None, &mut scored);
            }
        }
    } else if parsed.has_ws {
        if let Some(first_b) = parsed.lower_trimmed.bytes().next() {
            let bucket = if first_b < 128 {
                store.bucket_for_first_byte(first_b)
            } else {
                store.non_ascii_indices()
            };
            for &idx in bucket {
                score_idx(idx as usize, None, &mut scored);
            }
        }
    } else if parsed.char_count >= 3 {
        let finder = memmem::Finder::new(parsed.lower_trimmed.as_bytes());
        for idx in 0..entries.len() {
            score_idx(idx, Some(&finder), &mut scored);
        }
    } else if let Some(first_b) = parsed.lower_trimmed.bytes().next() {
        let bucket = if first_b < 128 {
            store.bucket_for_first_byte(first_b)
        } else {
            store.non_ascii_indices()
        };
        for &idx in bucket {
            score_idx(idx as usize, None, &mut scored);
        }
    }

    partial_top_k(&mut scored, target_k);
    let query_trimmed = parsed.raw_trimmed.as_str();
    let mut added = 0usize;

    for (score, idx) in scored {
        if added >= limit {
            break;
        }
        let entry = &entries[idx];
        if entry.command.trim() == query_trimmed {
            continue;
        }
        let normalized = entry
            .command
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !seen_normalized.insert(normalized) {
            continue;
        }
        let bucket: String = entry.command.chars().take(44).collect();
        let count = prefix_bucket_counts.entry(bucket).or_insert(0);
        if *count >= 2 {
            continue;
        }
        if !seen.insert(format!("hist:{}", entry.command)) {
            continue;
        }
        *count += 1;
        added += 1;

        let detail = match (detail_prefix, entry.frequency > 1) {
            (Some(pfx), true) => Some(format!("{pfx} ×{}", entry.frequency)),
            (Some(pfx), false) => Some(pfx.to_string()),
            (None, true) => Some(format!("×{}", entry.frequency)),
            (None, false) => None,
        };
        let source_tag = if detail_prefix.is_some() {
            "SSH • History"
        } else {
            "History"
        };
        out.push(
            CompletionItem::new(&entry.command, &entry.command, CompletionKind::History)
                .with_optional_detail(detail)
                .with_score(score)
                .with_source_tag(source_tag)
                .with_append_space(false)
                .with_replace_segment(true)
                .with_chains_next(false),
        );
    }
}

// ---------------------------------------------------------------------------
// Acceptance & Helper Utilities
// ---------------------------------------------------------------------------

/// Computes minimal terminal input bytes required to accept `item` against `line_before_cursor`
/// under `dialect`.
pub fn compute_replacement_bytes(
    line_before_cursor: &str,
    dialect: ShellDialect,
    item: &CompletionItem,
) -> Vec<u8> {
    let parsed = parse_command_line(line_before_cursor, dialect);
    compute_item_replacement_bytes(line_before_cursor, &parsed, item)
}

/// Returns `true` when accepting `item` should keep auto-trigger armed so the next completion
/// level (nested folders, subcommands, flag values, or argument values) opens seamlessly.
#[inline]
pub const fn should_chain_after_accept(item: &CompletionItem) -> bool {
    item.chains_next
}

#[inline]
const fn kind_tiebreak_rank(kind: CompletionKind) -> u8 {
    match kind {
        CompletionKind::Subcommand => 0,
        CompletionKind::ArgValue => 1,
        CompletionKind::GitRef => 2,
        CompletionKind::Host => 3,
        CompletionKind::Target => 4,
        CompletionKind::EnvVar => 5,
        CompletionKind::Directory => 6,
        CompletionKind::File => 7,
        CompletionKind::Flag => 8,
        CompletionKind::Builtin => 9,
        CompletionKind::Command => 10,
        CompletionKind::History => 11,
    }
}

fn matches_extensions(file_name: &str, extensions: &[&str]) -> bool {
    let lower = file_name.to_ascii_lowercase();
    extensions.iter().any(|ext| {
        let trimmed = ext.trim_start_matches('.');
        !trimmed.is_empty()
            && lower
                .strip_suffix(&trimmed.to_ascii_lowercase())
                .is_some_and(|stem| stem.ends_with('.'))
    })
}

fn extract_env_var_name(label: &str, style: EnvVarStyle) -> &str {
    match style {
        EnvVarStyle::Dollar => label.strip_prefix('$').unwrap_or(label),
        EnvVarStyle::DollarBrace => label
            .strip_prefix("${")
            .unwrap_or(label)
            .strip_suffix('}')
            .unwrap_or(label),
        EnvVarStyle::PowerShellEnv => label
            .strip_prefix("$env:")
            .or_else(|| label.strip_prefix("$ENV:"))
            .unwrap_or(label),
        EnvVarStyle::CmdPercent => label
            .strip_prefix('%')
            .unwrap_or(label)
            .strip_suffix('%')
            .unwrap_or(label),
    }
}

fn remote_transport_badge(transport_id: Option<&str>, env: &SessionEnvSnapshot) -> &'static str {
    match transport_id.map(str::trim) {
        Some("ssh") => "SSH",
        Some("docker" | "container" | "podman") => "Docker",
        Some("k8s" | "kubernetes" | "kubectl") => "K8s",
        Some("mosh") => "Mosh",
        Some("serial") => "Serial",
        Some("telnet") => "Telnet",
        Some("local") if env.is_remote_or_wsl => {
            if cfg!(windows) {
                "WSL"
            } else {
                "Remote"
            }
        }
        _ if !env.is_local => "SSH",
        _ => "Remote",
    }
}

fn format_context_label(
    cwd: Option<&str>,
    env: &SessionEnvSnapshot,
    transport_id: Option<&str>,
    expects_path: bool,
) -> Option<String> {
    let is_true_local = env.is_local && !env.is_remote_or_wsl;
    if expects_path && let Some(raw_cwd) = cwd.map(str::trim).filter(|c| !c.is_empty()) {
        let compact = compact_cwd_display(raw_cwd, is_true_local);
        return Some(if is_true_local {
            compact
        } else {
            let badge = remote_transport_badge(transport_id, env);
            format!("{badge} • {compact}")
        });
    }
    if !is_true_local {
        let mut parts = vec![remote_transport_badge(transport_id, env)];
        if env.distro != LinuxDistro::Unknown && env.distro != LinuxDistro::Other {
            parts.push(env.distro.as_str());
        } else if env.os != TargetOs::Unknown {
            parts.push(env.os.as_str());
        }
        return Some(parts.join(" • "));
    }
    if let Some(raw_cwd) = cwd.map(str::trim).filter(|c| !c.is_empty()) {
        return Some(compact_cwd_display(raw_cwd, true));
    }
    None
}

fn compact_cwd_display(cwd: &str, abbreviate_home: bool) -> String {
    let mut display = cwd.to_string();
    if abbreviate_home
        && let Some(home) = dirs::home_dir()
        && let Some(home_str) = home.to_str()
        && !home_str.is_empty()
        && let Some(rest) = display.strip_prefix(home_str)
    {
        display = if rest.is_empty() {
            "~".to_string()
        } else {
            format!("~{rest}")
        };
    }
    if display.chars().count() <= 28 {
        return display;
    }
    let sep = if display.contains('\\') && !display.contains('/') {
        '\\'
    } else {
        '/'
    };
    let parts: Vec<&str> = display.split(sep).filter(|s| !s.is_empty()).collect();
    if parts.len() >= 2 {
        format!(
            "…{sep}{}{sep}{}",
            parts[parts.len() - 2],
            parts[parts.len() - 1]
        )
    } else {
        display
    }
}

fn permissive_env_for_spec(spec: &CommandSpec, base: &SessionEnvSnapshot) -> SessionEnvSnapshot {
    let os = if spec.platform.os.contains(base.os) {
        base.os
    } else if spec.platform.os.contains(TargetOs::Linux) {
        TargetOs::Linux
    } else if spec.platform.os.contains(TargetOs::MacOs) {
        TargetOs::MacOs
    } else if spec.platform.os.contains(TargetOs::Windows) {
        TargetOs::Windows
    } else {
        TargetOs::Bsd
    };
    let distro = if spec.platform.distro.contains(base.distro) {
        base.distro
    } else {
        [
            LinuxDistro::Ubuntu,
            LinuxDistro::Arch,
            LinuxDistro::Fedora,
            LinuxDistro::Alpine,
            LinuxDistro::OpenSuse,
            LinuxDistro::NixOs,
            LinuxDistro::Gentoo,
        ]
        .into_iter()
        .find(|&d| spec.platform.distro.contains(d))
        .unwrap_or(LinuxDistro::Unknown)
    };
    let shell = if spec.platform.shell.contains(base.shell) {
        base.shell
    } else {
        [
            ShellDialect::Posix,
            ShellDialect::Fish,
            ShellDialect::PowerShell,
            ShellDialect::Cmd,
        ]
        .into_iter()
        .find(|&s| spec.platform.shell.contains(s))
        .unwrap_or(base.shell)
    };
    SessionEnvSnapshot {
        os,
        distro,
        shell,
        is_local: base.is_local,
        is_remote_or_wsl: base.is_remote_or_wsl,
        probe_state: ProbeState::Fallback,
        has_probed_path: false,
        available_commands: Arc::clone(&base.available_commands),
        executables: Arc::clone(&base.executables),
        builtins: base.builtins,
        env_vars: Arc::clone(&base.env_vars),
        revision: base.revision,
    }
}

/// Pure helper matching `std::cmp::Ordering` for sorting stability checks in tests.
pub fn score_order(a: i32, b: i32) -> Ordering {
    b.cmp(&a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::{builtins_for_dialect, parse_remote_env_probe_output};
    use crate::types::{EnvVarEntry, PathExecutable};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
    use std::time::Duration;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!("pawsh_engine_v2_{tag}_{ts}_{n}"));
            fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }

        fn str_path(&self) -> &str {
            self.0.to_str().expect("utf8 temp dir")
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_env(
        os: TargetOs,
        distro: LinuxDistro,
        shell: ShellDialect,
        bins: &[&str],
    ) -> SessionEnvSnapshot {
        let ci = os.is_case_insensitive_commands();
        let mut avail = HashSet::new();
        let mut execs = Vec::new();
        for &b in bins {
            let key = if ci {
                b.to_ascii_lowercase()
            } else {
                b.to_string()
            };
            avail.insert(key);
            execs.push(PathExecutable {
                name: Arc::from(b),
                full_path: Some(Arc::from(format!("/usr/bin/{b}").as_str())),
            });
        }
        SessionEnvSnapshot {
            os,
            distro,
            shell,
            is_local: true,
            is_remote_or_wsl: false,
            probe_state: ProbeState::Ready,
            has_probed_path: !bins.is_empty(),
            available_commands: Arc::new(avail),
            executables: Arc::from(execs),
            builtins: builtins_for_dialect(shell),
            env_vars: Arc::from([
                EnvVarEntry {
                    name: Arc::from("HOME"),
                    preview: Some(Arc::from("/home/alice")),
                },
                EnvVarEntry {
                    name: Arc::from("HOSTNAME"),
                    preview: Some(Arc::from("archbox")),
                },
                EnvVarEntry {
                    name: Arc::from("API_TOKEN"),
                    preview: None,
                },
            ]),
            revision: 1,
        }
    }

    #[test]
    fn cd_space_always_ranks_live_cwd_folders_and_symlinks_ahead_of_heavy_history() {
        let temp = TempDirGuard::new("cd_live");
        fs::create_dir_all(temp.0.join("alpha_folder")).expect("mkdir alpha");
        fs::create_dir_all(temp.0.join("src")).expect("mkdir src");
        fs::write(temp.0.join("README.md"), b"readme").expect("write readme");

        // Optional symlink-to-directory when OS permits symlink creation.
        let target_dir = temp.0.join("real_target");
        fs::create_dir_all(&target_dir).expect("mkdir target");
        let link_path = temp.0.join("linked_dir");
        #[cfg(unix)]
        let symlink_created = std::os::unix::fs::symlink(&target_dir, &link_path).is_ok();
        #[cfg(windows)]
        let symlink_created = std::os::windows::fs::symlink_dir(&target_dir, &link_path).is_ok();

        let store = Arc::new(RwLock::new(HistoryStore::default()));
        {
            let mut g = store.write();
            for _ in 0..20 {
                g.record("cd /var/log/old-history-1");
                g.record("cd /opt/stale-project-2");
                g.record("cd /srv/archived-app-3");
                g.record("cd /tmp/old-build-4");
            }
        }
        let engine = IntelliSenseEngine::new(store);
        let env = make_env(
            TargetOs::Linux,
            LinuxDistro::Arch,
            ShellDialect::Posix,
            &["git", "pacman"],
        );
        let cfg = IntelliSenseConfig::default();

        let res = engine.complete_sync_v2("cd ", None, Some(temp.str_path()), &env, &cfg, false);
        assert!(
            !res.items.is_empty(),
            "cd <space> must suggest live directories"
        );
        // Live directories MUST sit at the top, strictly ahead of every history item!
        assert_eq!(res.items[0].kind, CompletionKind::Directory);
        assert_eq!(res.items[1].kind, CompletionKind::Directory);
        assert!(
            res.items
                .iter()
                .any(|i| i.label == "src/" && i.kind == CompletionKind::Directory)
        );
        assert!(
            res.items
                .iter()
                .any(|i| i.label == "alpha_folder/" && i.kind == CompletionKind::Directory)
        );
        assert!(
            !res.items.iter().any(|i| i.label == "README.md"),
            "cd must be dirs_only"
        );
        if symlink_created {
            assert!(
                res.items
                    .iter()
                    .any(|i| i.label == "linked_dir/" && i.kind == CompletionKind::Directory)
            );
        }

        // Every live Directory must strictly outscore every History item.
        let min_dir_score = res
            .items
            .iter()
            .filter(|i| i.kind == CompletionKind::Directory)
            .map(|i| i.score)
            .min()
            .expect("at least one dir");
        for hist in res
            .items
            .iter()
            .filter(|i| i.kind == CompletionKind::History)
        {
            assert!(
                min_dir_score > hist.score,
                "live dir score ({min_dir_score}) must beat history ({})",
                hist.score
            );
        }
        assert!(
            res.items
                .iter()
                .filter(|i| i.kind == CompletionKind::History)
                .count()
                <= MAX_SECONDARY_HISTORY_ITEMS
        );

        // Signature header includes `cd` syntax + CWD context label.
        let sig = res.signature.expect("cd signature header");
        assert_eq!(sig.command_path, "cd");
        assert!(sig.context_label.is_some());
    }

    #[test]
    fn arch_debian_macos_windows_and_remote_ssh_environments_are_strictly_isolated() {
        let store = Arc::new(RwLock::new(HistoryStore::default()));
        {
            let mut g = store.write();
            g.record_with_dialect("apt install neovim", Some(ShellDialect::Posix));
            g.record_with_dialect("pacman -Syu", Some(ShellDialect::Posix));
            g.record_with_dialect("winget install ripgrep", Some(ShellDialect::PowerShell));
            g.record_with_dialect("brew install fd", Some(ShellDialect::Posix));
            g.record_with_dialect("git status", Some(ShellDialect::Posix));
        }
        let engine = IntelliSenseEngine::new(store);
        let cfg = IntelliSenseConfig::default();

        // 1. Arch Linux: `ap` NEVER suggests `apt`/`apt-get`/`dpkg` (specs OR history!); `pac` suggests `pacman`.
        let arch = make_env(
            TargetOs::Linux,
            LinuxDistro::Arch,
            ShellDialect::Posix,
            &["pacman", "git", "rg", "systemctl", "custom-arch-tool"],
        );
        let arch_ap = engine.complete_sync_v2("ap", None, None, &arch, &cfg, false);
        assert!(
            !arch_ap
                .items
                .iter()
                .any(|i| i.label.starts_with("apt") || i.label.starts_with("dpkg")),
            "Arch must never suggest apt/dpkg: {:?}",
            arch_ap.items
        );
        let arch_pac = engine.complete_sync_v2("pac", None, None, &arch, &cfg, false);
        assert!(
            arch_pac
                .items
                .iter()
                .any(|i| i.label == "pacman" && i.kind == CompletionKind::Command)
        );
        let arch_pac_space = engine.complete_sync_v2("pacman ", None, None, &arch, &cfg, false);
        assert!(
            arch_pac_space
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::Flag && i.insert_text.starts_with("-S"))
        );
        // Installed `$PATH` binary without static spec (`custom-arch-tool`) appears too!
        let arch_custom = engine.complete_sync_v2("custom-a", None, None, &arch, &cfg, false);
        assert!(
            arch_custom
                .items
                .iter()
                .any(|i| i.label == "custom-arch-tool" && i.source_tag.as_deref() == Some("PATH"))
        );

        // 2. Debian/Ubuntu: `ap` suggests `apt` + subcommands, `pac` NEVER suggests `pacman`.
        let ubuntu = make_env(
            TargetOs::Linux,
            LinuxDistro::Ubuntu,
            ShellDialect::Posix,
            &["apt", "apt-get", "dpkg", "git"],
        );
        let ub_ap = engine.complete_sync_v2("ap", None, None, &ubuntu, &cfg, false);
        assert!(ub_ap.items.iter().any(|i| i.label == "apt"));
        let ub_apt_space = engine.complete_sync_v2("apt ", None, None, &ubuntu, &cfg, false);
        assert!(
            ub_apt_space
                .items
                .iter()
                .any(|i| i.label == "install" && i.kind == CompletionKind::Subcommand)
        );
        let ub_pac = engine.complete_sync_v2("pac", None, None, &ubuntu, &cfg, false);
        assert!(!ub_pac.items.iter().any(|i| i.label.starts_with("pacman")));

        // 3. Windows PowerShell: no `apt`/`pacman`/`brew`; `Set-Location`/`winget` work; `cd .\src` preserves backslashes!
        let win_temp = TempDirGuard::new("win_ps");
        fs::create_dir_all(win_temp.0.join("src").join("nested")).expect("mkdir src/nested");
        let win = make_env(
            TargetOs::Windows,
            LinuxDistro::Unknown,
            ShellDialect::PowerShell,
            &["winget", "git", "wsl"],
        );
        assert!(
            !engine
                .complete_sync_v2("ap", None, None, &win, &cfg, false)
                .items
                .iter()
                .any(|i| i.label.starts_with("apt"))
        );
        assert!(
            engine
                .complete_sync_v2("wing", None, None, &win, &cfg, false)
                .items
                .iter()
                .any(|i| i.label == "winget")
        );
        assert!(
            engine
                .complete_sync_v2("Set-Lo", None, None, &win, &cfg, false)
                .items
                .iter()
                .any(|i| i.label == "Set-Location" && i.kind == CompletionKind::Builtin)
        );
        let win_cd = engine.complete_sync_v2(
            r"cd .\sr",
            None,
            Some(win_temp.str_path()),
            &win,
            &cfg,
            false,
        );
        assert!(
            win_cd
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::Directory && i.insert_text == r".\src\"),
            "Windows PowerShell backslash path failed: {:?}",
            win_cd.items
        );

        // 4. macOS: `brew` works; `apt`/`pacman`/`winget`/`systemctl` do NOT!
        let macos = make_env(
            TargetOs::MacOs,
            LinuxDistro::Unknown,
            ShellDialect::Posix,
            &["brew", "open", "git"],
        );
        assert!(
            engine
                .complete_sync_v2("br", None, None, &macos, &cfg, false)
                .items
                .iter()
                .any(|i| i.label == "brew")
        );
        for forbidden in ["ap", "pac", "wing", "systemc"] {
            let items = engine.complete_sync_v2(forbidden, None, None, &macos, &cfg, false);
            assert!(
                !items.items.iter().any(|i| {
                    matches!(i.label.as_str(), "apt" | "pacman" | "winget" | "systemctl")
                }),
                "macOS leaked forbidden tool on {forbidden}: {:?}",
                items.items
            );
        }

        // 5. Remote SSH Arch session from Windows host: NEVER leaks local Windows history (`winget`)!
        let sid = SessionId::new();
        let remote_arch = parse_remote_env_probe_output(
            "Linux\nID=arch\n__PAWSH_SHELL__=/bin/zsh\n__PAWSH_HOME__=/home/ops\n__PAWSH_BINS__\npacman\ngit\n",
            0,
        );
        engine.remote().seed_dir_entries(
            sid,
            "/srv/app",
            vec![pawsh_ssh::RemoteCompletionEntry {
                name: "releases".to_string(),
                full_path: "/srv/app/releases".to_string(),
                is_dir: true,
                is_symlink: false,
                is_hidden: false,
                size: 0,
                permissions: 0o755,
            }],
            Duration::from_secs(8),
        );
        engine.remote().seed_remote_git_refs(
            sid,
            "/srv/app",
            vec![crate::remote::RemoteGitRef {
                name: "release/v2".to_string(),
                is_tag: false,
                is_head: true,
            }],
        );
        let rem_wing = engine.complete_sync_v2(
            "wing",
            Some(sid),
            Some("/srv/app"),
            &remote_arch,
            &cfg,
            false,
        );
        assert!(
            rem_wing.items.is_empty(),
            "remote SSH must never leak local Windows history/tools: {:?}",
            rem_wing.items
        );
        let rem_pac = engine.complete_sync_v2(
            "pac",
            Some(sid),
            Some("/srv/app"),
            &remote_arch,
            &cfg,
            false,
        );
        assert!(rem_pac.items.iter().any(|i| i.label == "pacman"));
        let rem_cd = engine.complete_sync_v2(
            "cd ",
            Some(sid),
            Some("/srv/app"),
            &remote_arch,
            &cfg,
            false,
        );
        assert!(
            rem_cd
                .items
                .iter()
                .any(|i| i.label == "releases/" && i.kind == CompletionKind::Directory)
        );
        let rem_git = engine.complete_sync_v2(
            "git checkout ",
            Some(sid),
            Some("/srv/app"),
            &remote_arch,
            &cfg,
            false,
        );
        assert!(
            rem_git
                .items
                .iter()
                .any(|i| i.label == "release/v2" && i.kind == CompletionKind::GitRef)
        );
    }

    #[test]
    fn flags_parameters_arguments_and_dynamic_live_providers_work_end_to_end() {
        let temp = TempDirGuard::new("flags_live");
        // Build synthetic git repo, Cargo.toml, package.json, Makefile, and files!
        fs::create_dir_all(temp.0.join(".git/refs/heads")).expect("mkdir git heads");
        fs::create_dir_all(temp.0.join(".git/refs/tags")).expect("mkdir git tags");
        fs::write(temp.0.join(".git/HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
        fs::write(temp.0.join(".git/refs/heads/main"), "1111\n").expect("write main");
        fs::write(temp.0.join(".git/refs/heads/feature-auth"), "2222\n").expect("write feat");
        fs::write(temp.0.join(".git/refs/tags/v1.0.0"), "3333\n").expect("write tag");
        fs::write(
            temp.0.join("Cargo.toml"),
            "[package]\nname = \"demo\"\n[[bin]]\nname = \"demo-cli\"\n",
        )
        .expect("write Cargo.toml");
        fs::write(
            temp.0.join("package.json"),
            r#"{"scripts":{"dev":"vite","test":"vitest"}}"#,
        )
        .expect("write package.json");
        fs::write(
            temp.0.join("Makefile"),
            "build:\n\tcargo build\ndeploy:\n\techo ok\n",
        )
        .expect("write Makefile");
        fs::write(temp.0.join("archive.tar.gz"), b"tar").expect("write archive");
        fs::write(temp.0.join("notes.txt"), b"txt").expect("write notes");

        let engine = IntelliSenseEngine::default();
        let env = make_env(
            TargetOs::Linux,
            LinuxDistro::Arch,
            ShellDialect::Posix,
            &[
                "git", "rm", "kubectl", "tar", "cargo", "npm", "make", "echo",
            ],
        );
        let cfg = IntelliSenseConfig::default();

        // 1. `git commit ` proactively shows common flags (`-m, --message`, `--amend`, `-a`) + signature.
        let commit_space = engine.complete_sync_v2(
            "git commit ",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        assert!(
            commit_space
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::Flag && i.label.contains("--message"))
        );
        assert!(
            commit_space
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::Flag && i.label.contains("--amend"))
        );
        assert!(commit_space.signature.is_some());

        // 2. `git commit -m ` returns `is_signature_only() == true` with ActiveParamHint!
        let commit_m = engine.complete_sync_v2(
            "git commit -m ",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        assert!(
            commit_m.is_signature_only(),
            "expected signature-only pill: {commit_m:?}"
        );
        let param = commit_m
            .signature
            .as_ref()
            .and_then(|s| s.active_param.as_ref())
            .expect("active_param for -m");
        assert!(
            param
                .flag_label
                .as_deref()
                .is_some_and(|l| l.contains("-m"))
        );

        // 3. `git checkout ` shows live git branches/tags + common `-b` flag.
        let checkout_space = engine.complete_sync_v2(
            "git checkout ",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        assert!(
            checkout_space
                .items
                .iter()
                .any(|i| i.label == "main" && i.kind == CompletionKind::GitRef)
        );
        assert!(
            checkout_space
                .items
                .iter()
                .any(|i| i.label == "feature-auth" && i.kind == CompletionKind::GitRef)
        );
        assert!(
            checkout_space
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::Flag && i.insert_text == "-b")
        );

        // 4. `git checkout -b ` shows freeform param hint pill (NEVER file paths!).
        let checkout_b = engine.complete_sync_v2(
            "git checkout -b ",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        assert!(checkout_b.is_signature_only());
        assert!(!checkout_b.items.iter().any(|i| i.kind.is_path()));

        // 5. `rm -f ` recognizes `-f` is boolean and suggests files/dirs!
        let rm_f =
            engine.complete_sync_v2("rm -f ", None, Some(temp.str_path()), &env, &cfg, false);
        assert!(
            rm_f.items
                .iter()
                .any(|i| i.label == "notes.txt" && i.kind == CompletionKind::File)
        );

        // 6. `kubectl get pods -o ` & `kubectl get pods --output=ya` suggest enum values with exact `--output=` replacement!
        let kube_o = engine.complete_sync_v2(
            "kubectl get pods -o ",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        assert!(
            kube_o
                .items
                .iter()
                .any(|i| i.label == "yaml" && i.kind == CompletionKind::ArgValue)
        );
        assert!(
            kube_o
                .items
                .iter()
                .any(|i| i.label == "wide" && i.kind == CompletionKind::ArgValue)
        );
        assert!(
            kube_o
                .items
                .iter()
                .any(|i| i.label == "json" && i.kind == CompletionKind::ArgValue)
        );

        let kube_eq = engine.complete_sync_v2(
            "kubectl get pods --output=ya",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        let yaml_item = kube_eq
            .items
            .iter()
            .find(|i| i.label == "yaml")
            .expect("yaml enum match");
        assert_eq!(
            compute_replacement_bytes(
                "kubectl get pods --output=ya",
                ShellDialect::Posix,
                yaml_item
            ),
            b"ml ".to_vec()
        );

        // 7. `tar -xzf ` recognizes combined short cluster ending in `-f` and suggests archive path!
        let tar_xzf =
            engine.complete_sync_v2("tar -xzf ", None, Some(temp.str_path()), &env, &cfg, false);
        assert!(
            tar_xzf
                .items
                .iter()
                .any(|i| i.label == "archive.tar.gz" && i.kind == CompletionKind::File)
        );

        // 8. `git checkout -- -file` treats everything after `--` as positional, NOT flags!
        let after_dd = engine.complete_sync_v2(
            "git checkout -- -",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        assert!(
            !after_dd
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::Flag)
        );

        // 9. Dynamic project/env providers (`cargo run --bin `, `npm run `, `make `, `echo $HO`)!
        let cargo_bin = engine.complete_sync_v2(
            "cargo run --bin ",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        assert!(
            cargo_bin
                .items
                .iter()
                .any(|i| i.label == "demo-cli" && i.kind == CompletionKind::Target)
        );

        let npm_run =
            engine.complete_sync_v2("npm run ", None, Some(temp.str_path()), &env, &cfg, false);
        assert!(
            npm_run
                .items
                .iter()
                .any(|i| i.label == "dev" && i.kind == CompletionKind::Target)
        );

        let make_t =
            engine.complete_sync_v2("make ", None, Some(temp.str_path()), &env, &cfg, false);
        assert!(
            make_t
                .items
                .iter()
                .any(|i| i.label == "deploy" && i.kind == CompletionKind::Target)
        );

        let env_ho =
            engine.complete_sync_v2("echo $HO", None, Some(temp.str_path()), &env, &cfg, false);
        let home_item = env_ho
            .items
            .iter()
            .find(|i| i.label == "$HOME" && i.kind == CompletionKind::EnvVar)
            .expect("$HOME env var");
        assert_eq!(
            compute_replacement_bytes("echo $HO", ShellDialect::Posix, home_item),
            b"ME".to_vec()
        );

        // 10. Highlight index fix: typing `git commit -m` highlights `-m` at tail of `--message, -m`!
        let commit_flag = engine.complete_sync_v2(
            "git commit -m",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        let m_item = commit_flag
            .items
            .iter()
            .find(|i| i.label == "--message, -m")
            .expect("--message, -m flag");
        assert_eq!(m_item.match_indices, vec![11, 12]);
        assert!(should_chain_after_accept(m_item));

        // 11. Quoted inline flag value (`--output="ya`) preserves open quote and replaces only value!
        let kube_quoted = engine.complete_sync_v2(
            "kubectl get pods --output=\"ya",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        let q_yaml = kube_quoted
            .items
            .iter()
            .find(|i| i.label == "yaml")
            .expect("quoted yaml enum match");
        assert_eq!(
            compute_replacement_bytes(
                "kubectl get pods --output=\"ya",
                ShellDialect::Posix,
                q_yaml
            ),
            b"ml\" ".to_vec()
        );

        // 12. Post-`--` dash-prefixed filenames work for BOTH `rm -- -weird` and `git checkout -- -weird`!
        fs::write(temp.0.join("-weird.txt"), b"x").expect("write -weird.txt");
        engine.clear_path_cache();
        let rm_dash =
            engine.complete_sync_v2("rm -- -wei", None, Some(temp.str_path()), &env, &cfg, false);
        assert!(
            rm_dash
                .items
                .iter()
                .any(|i| i.label == "-weird.txt" && i.kind == CompletionKind::File),
            "rm -- -wei must suggest -weird.txt: {:?}",
            rm_dash.items
        );
        let co_dash = engine.complete_sync_v2(
            "git checkout -- -wei",
            None,
            Some(temp.str_path()),
            &env,
            &cfg,
            false,
        );
        assert!(
            co_dash
                .items
                .iter()
                .any(|i| i.label == "-weird.txt" && i.kind == CompletionKind::File),
            "git checkout -- -wei must suggest -weird.txt (not branches): {:?}",
            co_dash.items
        );

        // 13. PowerShell `mkdir`, `md`, `pushd`, `Push-Location` resolve dirs_only cleanly!
        let ps_env = make_env(
            TargetOs::Windows,
            LinuxDistro::Unknown,
            ShellDialect::PowerShell,
            &["git"],
        );
        fs::create_dir_all(temp.0.join("ps_dir")).expect("mkdir ps_dir");
        engine.clear_path_cache();
        for ps_cmd in ["mkdir ", "md ", "pushd ", "Push-Location "] {
            let res =
                engine.complete_sync_v2(ps_cmd, None, Some(temp.str_path()), &ps_env, &cfg, false);
            assert!(
                res.items
                    .iter()
                    .any(|i| i.kind == CompletionKind::Directory && i.label.starts_with("ps_dir")),
                "PowerShell `{ps_cmd}` must suggest live directories: {:?}",
                res.items
            );
        }

        // 14. Non-SSH transport badges label Docker / K8s honestly (never hardcoded as "SSH")!
        let docker_env = SessionEnvSnapshot {
            os: TargetOs::Linux,
            distro: LinuxDistro::Alpine,
            shell: ShellDialect::Posix,
            is_local: false,
            is_remote_or_wsl: true,
            probe_state: ProbeState::Ready,
            has_probed_path: false,
            available_commands: Arc::new(HashSet::new()),
            executables: Arc::from([]),
            builtins: crate::env::POSIX_BUILTINS,
            env_vars: Arc::from([]),
            revision: 1,
        };
        let docker_res = engine.complete_result(&CompletionRequest {
            line_before_cursor: "git commit ",
            session_id: None,
            cwd: Some("/app"),
            transport_id: Some("docker"),
            env: &docker_env,
            config: &cfg,
            manual_trigger: false,
            allow_sync_fs: true,
            allow_fast_sync_fallback: true,
            allow_remote_bg_fetch: false,
            bg_ready_notify: None,
        });
        let ctx_label = docker_res
            .signature
            .and_then(|s| s.context_label)
            .expect("docker context label");
        assert!(
            ctx_label.starts_with("Docker"),
            "expected Docker badge, got {ctx_label:?}"
        );
    }

    #[test]
    fn spinner_comments_empty_lines_and_exact_unknown_commands_stay_silent() {
        let store = Arc::new(RwLock::new(HistoryStore::default()));
        {
            let mut g = store.write();
            g.record("whoami");
            g.record("ls /nix/store/v5shc8nbgg7nkb3hmlm9a1w7glr54x8g-home-manager-cli");
        }
        let engine = IntelliSenseEngine::new(store);
        let env = make_env(
            TargetOs::Linux,
            LinuxDistro::Arch,
            ShellDialect::Posix,
            &["ls"],
        );
        let cfg = IntelliSenseConfig::default();

        for silent in [
            "",
            "   ",
            "# git st",
            "  |",
            "  | ",
            "  /",
            "ls | ",
            "echo hi && ",
            "whoami",
        ] {
            let res = engine.complete_sync_v2(silent, None, None, &env, &cfg, false);
            assert!(
                res.is_empty(),
                "expected silent auto-trigger for {silent:?}, got {res:?}"
            );
        }
    }
}
