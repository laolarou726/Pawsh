//! High-performance terminal command tokenizer, zero-alloc fuzzy ranker, replacement
//! math, and unified IntelliSense completion engine.

use crate::history::{HistoryEntry, HistoryStore};
use crate::i18n::IntellisenseKey;
use crate::paths::{PathProvider, escape_path_if_needed};
use crate::remote::{RemoteIntelliSenseProvider, should_suggest_remote_paths};
use crate::specs::{
    COMMAND_SPECS, FlagSpec, SubcommandSpec, lookup_command, resolve_subcommand_chain,
};
use memchr::memmem;
use parking_lot::{Mutex, RwLock};
use pawsh_core::SessionId;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// Precomputed `((f as f32).ln_1p() * 14.0) as i32` for `f = 0..=64` (eliminates `ln_1p` in hot loops).
const FREQ_BONUS_TABLE: [i32; 65] = [
    0, 9, 15, 19, 22, 25, 27, 29, 30, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 41, 42, 43, 43, 44,
    45, 45, 46, 46, 47, 47, 48, 48, 48, 49, 49, 50, 50, 50, 51, 51, 51, 52, 52, 52, 53, 53, 53, 54,
    54, 54, 55, 55, 55, 55, 56, 56, 56, 56, 57, 57, 57, 57, 58, 58, 58,
];

#[inline]
fn history_meta_bonus(frequency: u32, last_used_seq: u64, latest_seq: u64) -> i32 {
    let freq_bonus = FREQ_BONUS_TABLE[frequency.min(64) as usize];
    let age = latest_seq.saturating_sub(last_used_seq);
    let recency_bonus = if age == 0 {
        32
    } else if age < 32 {
        24
    } else if age < 256 {
        14
    } else if age < 1024 {
        6
    } else {
        0
    };
    freq_bonus + recency_bonus
}

/// Persisted configuration stored under `[plugins.settings."pawsh.intellisense"]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntelliSenseConfig {
    pub enabled: bool,
    pub auto_trigger: bool,
    pub max_visible_items: usize,
    pub enable_specs: bool,
    pub enable_history: bool,
    pub enable_paths: bool,
    /// Enable debounced, TTL-cached remote POSIX path completion over SFTP on SSH sessions.
    pub enable_remote_paths: bool,
    /// Opt-in lazy read-only remote shell history ingestion over SFTP per SSH session.
    pub enable_remote_history: bool,
    /// Cache TTL (seconds) for remote SFTP directory listings.
    pub remote_path_cache_ttl_secs: u64,
    pub show_descriptions: bool,
    pub min_prefix_chars: usize,
}

impl Default for IntelliSenseConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_trigger: true,
            max_visible_items: 8,
            enable_specs: true,
            enable_history: true,
            enable_paths: true,
            enable_remote_paths: true,
            enable_remote_history: false,
            remote_path_cache_ttl_secs: Self::DEFAULT_REMOTE_PATH_CACHE_TTL_SECS,
            show_descriptions: true,
            min_prefix_chars: 2,
        }
    }
}

impl IntelliSenseConfig {
    pub const MIN_VISIBLE_ITEMS: usize = 4;
    pub const MAX_VISIBLE_ITEMS: usize = 16;
    pub const MIN_REMOTE_PATH_CACHE_TTL_SECS: u64 = 1;
    pub const MAX_REMOTE_PATH_CACHE_TTL_SECS: u64 = 60;
    pub const DEFAULT_REMOTE_PATH_CACHE_TTL_SECS: u64 = 8;

    pub fn clamped(mut self) -> Self {
        self.max_visible_items = self
            .max_visible_items
            .clamp(Self::MIN_VISIBLE_ITEMS, Self::MAX_VISIBLE_ITEMS);
        self.min_prefix_chars = self.min_prefix_chars.clamp(1, 4);
        self.remote_path_cache_ttl_secs = self.remote_path_cache_ttl_secs.clamp(
            Self::MIN_REMOTE_PATH_CACHE_TTL_SECS,
            Self::MAX_REMOTE_PATH_CACHE_TTL_SECS,
        );
        self
    }

    #[inline]
    pub fn remote_path_ttl(self) -> Duration {
        Duration::from_secs(self.remote_path_cache_ttl_secs.clamp(
            Self::MIN_REMOTE_PATH_CACHE_TTL_SECS,
            Self::MAX_REMOTE_PATH_CACHE_TTL_SECS,
        ))
    }

    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn to_toml_value(self) -> toml::Value {
        toml::Value::try_from(self.clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }
}

/// Semantic category of a completion suggestion (drives badge styling and priority).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    Command,
    Subcommand,
    Flag,
    History,
    Path,
}

impl CompletionKind {
    /// Localized translation key for this kind's compact badge label.
    #[inline]
    pub const fn badge_i18n_key(self) -> &'static str {
        self.badge_msg_key().key()
    }

    /// Compile-time typed translation key for this kind's compact badge label.
    #[inline]
    pub const fn badge_msg_key(self) -> IntellisenseKey {
        match self {
            Self::Command => IntellisenseKey::KindCmd,
            Self::Subcommand => IntellisenseKey::KindSub,
            Self::Flag => IntellisenseKey::KindFlag,
            Self::History => IntellisenseKey::KindHist,
            Self::Path => IntellisenseKey::KindPath,
        }
    }
}

/// A ranked completion item displayed in the cursor-anchored popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    /// Primary text shown in the popup row.
    pub label: String,
    /// Text inserted when accepted.
    pub insert_text: String,
    pub kind: CompletionKind,
    /// Optional argument hint (e.g. `<branch>`, `<path>`).
    pub detail: Option<String>,
    /// Short human-readable explanation shown on the right column.
    pub description: String,
    /// Combined fuzzy + contextual priority score (higher is better).
    pub score: i32,
    /// Character indices inside `label` that matched the active query (for bold/accent styling).
    pub match_indices: Vec<usize>,
    /// Whether to append a trailing space after inserting `insert_text`.
    pub append_space: bool,
    /// When `true`, replaces the entire active command segment (e.g. full history entry);
    /// when `false`, replaces only the active token.
    pub replace_segment: bool,
}

/// Parsed view of the active simple command segment ending at the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandContext {
    /// Byte offset where the active simple command segment begins in the input line.
    pub segment_start_byte: usize,
    /// Exact trimmed-start slice of the active command segment up to the cursor.
    pub segment_raw: String,
    /// Byte offset where the active token starts in the input line.
    pub token_start_byte: usize,
    /// Exact raw slice of the active token (empty when cursor follows trailing whitespace).
    pub token_raw: String,
    /// Unquoted active token used for completion matching.
    pub token_unquoted: String,
    /// `true` when the cursor sits after whitespace starting a new argument token.
    pub trailing_space: bool,
    /// Resolved executable name when the cursor is past the first command token.
    pub command_name: Option<String>,
    /// Non-wrapper arguments appearing strictly before the active token.
    pub prev_args: Vec<String>,
    /// `true` if `token_unquoted` starts with `-`.
    pub in_flag_position: bool,
    /// `true` if the active token has an unclosed single or double quote.
    pub in_open_quote: bool,
    /// `true` if the active command segment starts with `#` (shell comment).
    pub is_comment: bool,
}

const COMMAND_WRAPPERS: &[&str] = &["sudo", "env", "time", "nohup", "nice", "watch", "command"];

/// Tokenizes `line_before_cursor` into the active simple command context.
///
/// Properly handles:
/// - Single/double quotes and backslash escapes
/// - Pipes (`|`), logical chains (`&&`, `||`), statement separators (`;`), subshells (`(`, `$(`, `` ` ``)
/// - Leading `KEY=VALUE` environment variable assignments
/// - Common command wrappers (`sudo`, `env`, `time`, `nohup`, `nice`, `watch`)
pub fn tokenize_command_line(line: &str) -> CommandContext {
    let seg_start = find_active_segment_start(line);
    let seg_slice = &line[seg_start..];
    let leading_ws = seg_slice.len() - seg_slice.trim_start().len();
    let effective_seg_start = seg_start + leading_ws;
    let segment_raw = line[effective_seg_start..].to_string();

    let tokens = scan_shell_tokens(line, effective_seg_start);
    let last_unclosed = tokens.last().is_some_and(|t| t.unclosed_quote);
    let trailing_space = !last_unclosed && line.chars().last().is_some_and(char::is_whitespace);

    // Determine which token is currently being typed vs completed prior tokens.
    let (completed_tokens, active_token): (&[ScannedToken], Option<&ScannedToken>) =
        if trailing_space || tokens.is_empty() {
            (&tokens[..], None)
        } else {
            let split = tokens.len() - 1;
            (&tokens[..split], Some(&tokens[split]))
        };

    // Skip leading ENV=VALUE assignments and command wrappers (sudo, time, env, ...).
    let mut cmd_idx = 0usize;
    while cmd_idx < completed_tokens.len() {
        let tok = &completed_tokens[cmd_idx].unquoted;
        if is_env_assignment(tok) {
            cmd_idx += 1;
            continue;
        }
        if COMMAND_WRAPPERS.contains(&tok.as_str()) {
            cmd_idx += 1;
            // Skip wrapper's own short flags (e.g. `sudo -u root ...` or `sudo -E ...`)
            while cmd_idx < completed_tokens.len()
                && completed_tokens[cmd_idx].unquoted.starts_with('-')
            {
                let flag = &completed_tokens[cmd_idx].unquoted;
                cmd_idx += 1;
                if matches!(flag.as_str(), "-u" | "-g" | "-C" | "-n")
                    && cmd_idx < completed_tokens.len()
                {
                    cmd_idx += 1;
                }
            }
            continue;
        }
        break;
    }

    let (command_name, prev_args) = if cmd_idx < completed_tokens.len() {
        let name = completed_tokens[cmd_idx].unquoted.clone();
        let args = completed_tokens[cmd_idx + 1..]
            .iter()
            .map(|t| t.unquoted.clone())
            .collect();
        (Some(name), args)
    } else {
        (None, Vec::new())
    };

    let (token_start_byte, token_raw, token_unquoted) = match active_token {
        Some(tok) => (
            tok.start_byte,
            line[tok.start_byte..tok.end_byte].to_string(),
            tok.unquoted.clone(),
        ),
        None => (line.len(), String::new(), String::new()),
    };

    let in_flag_position = token_unquoted.starts_with('-');
    let in_open_quote = last_unclosed;
    let is_comment = segment_raw.starts_with('#');

    CommandContext {
        segment_start_byte: effective_seg_start,
        segment_raw,
        token_start_byte,
        token_raw,
        token_unquoted,
        trailing_space,
        command_name,
        prev_args,
        in_flag_position,
        in_open_quote,
        is_comment,
    }
}

#[derive(Clone, Debug)]
struct ScannedToken {
    start_byte: usize,
    end_byte: usize,
    unquoted: String,
    unclosed_quote: bool,
}

fn find_active_segment_start(line: &str) -> usize {
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut seg_start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }

        match b {
            b'\\' => escaped = true,
            b'\'' => in_single = true,
            b'"' => in_double = true,
            b';' | b'|' | b'&' | b'(' | b'`' => {
                // Handle `&&` and `||` as a single separator.
                if (b == b'|' || b == b'&') && i + 1 < bytes.len() && bytes[i + 1] == b {
                    i += 2;
                    seg_start = i;
                    continue;
                }
                seg_start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }

    seg_start
}

fn scan_shell_tokens(line: &str, start_offset: usize) -> Vec<ScannedToken> {
    let mut out = Vec::new();
    let mut chars = line[start_offset..].char_indices().peekable();

    while let Some(&(rel_idx, ch)) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        let tok_start = start_offset + rel_idx;
        let mut tok_end = tok_start;
        let mut unquoted = String::new();
        let mut in_single = false;
        let mut in_double = false;

        while let Some(&(r_idx, c)) = chars.peek() {
            if !in_single && !in_double && c.is_whitespace() {
                break;
            }
            chars.next();
            tok_end = start_offset + r_idx + c.len_utf8();

            if in_single {
                if c == '\'' {
                    in_single = false;
                } else {
                    unquoted.push(c);
                }
            } else if in_double {
                if c == '"' {
                    in_double = false;
                } else if c == '\\' {
                    if let Some(&(next_r, next_c)) = chars.peek() {
                        if matches!(next_c, '"' | '\\' | '$' | '`') {
                            chars.next();
                            tok_end = start_offset + next_r + next_c.len_utf8();
                            unquoted.push(next_c);
                        } else {
                            unquoted.push(c);
                        }
                    } else {
                        unquoted.push(c);
                    }
                } else {
                    unquoted.push(c);
                }
            } else {
                match c {
                    '\'' => in_single = true,
                    '"' => in_double = true,
                    '\\' => {
                        if let Some(&(next_r, next_c)) = chars.peek() {
                            chars.next();
                            tok_end = start_offset + next_r + next_c.len_utf8();
                            unquoted.push(next_c);
                        }
                    }
                    _ => unquoted.push(c),
                }
            }
        }

        out.push(ScannedToken {
            start_byte: tok_start,
            end_byte: tok_end,
            unquoted,
            unclosed_quote: in_single || in_double,
        });
    }

    out
}

fn is_env_assignment(token: &str) -> bool {
    let Some((key, _)) = token.split_once('=') else {
        return false;
    };
    !key.is_empty()
        && key
            .bytes()
            .enumerate()
            .all(|(i, b)| (b.is_ascii_alphabetic() || b == b'_') || (i > 0 && b.is_ascii_digit()))
}

/// Computes the exact minimal terminal input bytes required to accept `item` at the cursor.
///
/// - When `insert_text` shares an exact leading prefix with the existing token (or segment),
///   emits **only the remaining suffix** with zero backspaces.
/// - Otherwise emits the minimal number of ASCII DEL (`0x7f`) bytes to replace only the
///   diverging suffix before writing the replacement text.
pub fn compute_replacement_bytes(line_before_cursor: &str, item: &CompletionItem) -> Vec<u8> {
    let ctx = tokenize_command_line(line_before_cursor);
    let existing = if item.replace_segment {
        ctx.segment_raw.as_str()
    } else {
        ctx.token_raw.as_str()
    };

    let target = if item.append_space && !item.insert_text.ends_with(' ') {
        let mut s = String::with_capacity(item.insert_text.len() + 1);
        s.push_str(&item.insert_text);
        s.push(' ');
        s
    } else {
        item.insert_text.clone()
    };

    // Longest exact character prefix shared by `existing` and `target`.
    let mut common_chars = 0usize;
    let mut target_byte_offset = 0usize;
    for (ec, tc) in existing.chars().zip(target.chars()) {
        if ec == tc {
            common_chars += 1;
            target_byte_offset += tc.len_utf8();
        } else {
            break;
        }
    }

    let erase_chars = existing.chars().count().saturating_sub(common_chars);
    let suffix = &target[target_byte_offset..];

    let mut bytes = Vec::with_capacity(erase_chars + suffix.len());
    bytes.resize(erase_chars, 0x7f);
    bytes.extend_from_slice(suffix.as_bytes());
    bytes
}

// ---------------------------------------------------------------------------
// Zero-Alloc High-Performance Fuzzy Matcher
// ---------------------------------------------------------------------------

/// High-performance fuzzy & prefix scorer with zero heap allocation in the scoring hot path.
#[derive(Clone, Copy, Debug, Default)]
pub struct FuzzyMatcher;

#[allow(clippy::trivially_copy_pass_by_ref, clippy::unused_self)] // Zero-sized matcher kept method-styled for future configuration
impl FuzzyMatcher {
    /// Scores `candidate` against `query_lower` (pre-lowercased query bytes) with zero allocations.
    ///
    /// Returns `None` when `query` is not a subsequence of `candidate`.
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

    // Ultra-fast prefix check (most common case while typing commands/flags!).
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
        let mut score = 220 + (qlen as i32) * 18;
        if clen == qlen {
            score += 120; // exact match
        }
        if exact_case_prefix {
            score += 16;
        }
        // Prefer concise matches on prefix ties
        score -= (clen.saturating_sub(qlen).min(80) as i32) * 2;
        return Some(score);
    }

    // Single-character queries match prefixes only (avoid matching every command containing 'g').
    if qlen == 1 {
        return None;
    }

    // Quality-gated single-pass boundary-aware subsequence matcher.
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

        // Exact case bonus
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

        // Consecutive match streak vs gap penalty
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
                char_score -= (gap.min(24) as i32) * 2;
            }
        } else {
            first_pos = ci;
            first_is_boundary = is_boundary;
            // Leading distance penalty
            char_score -= (ci.min(24) as i32) * 2;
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
            // Favor shorter candidates among equal-quality fuzzy matches
            score -= (clen.saturating_sub(qlen).min(80)) as i32;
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
    // 1. Prefix fast path
    if cand[..qlen].eq_ignore_ascii_case(query_raw) {
        out.extend(0..qlen);
        return;
    }
    // 2. Contiguous case-insensitive substring match (preferring word/camelCase boundary)
    if let Some(pos) = find_ascii_ci_boundary_substring(cand, query_raw)
        .or_else(|| find_ascii_ci_substring(cand, query_raw))
    {
        out.extend(pos..pos + qlen);
        return;
    }
    // 3. Fallback subsequence indices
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

    // Prefix fast path
    let mut is_prefix = true;
    for i in 0..qlen {
        if c_chars[i].to_lowercase().next() != Some(q_lower[i]) {
            is_prefix = false;
            break;
        }
    }
    if is_prefix {
        let mut score = 220 + (qlen as i32) * 18;
        if c_chars.len() == qlen {
            score += 120;
        }
        score -= (c_chars.len().saturating_sub(qlen).min(80) as i32) * 2;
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
                    cs -= (gap.min(24) as i32) * 2;
                }
            } else {
                first_pos = ci;
                first_is_boundary = is_boundary;
                cs -= (ci.min(24) as i32) * 2;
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
        score -= c_chars.len().saturating_sub(qlen).min(80) as i32;
        (score > 0).then_some(score)
    } else {
        None
    }
}

/// Finds the byte offset of the first case-insensitive contiguous occurrence of `needle`
/// inside `haystack` starting at or after `from_byte`.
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

/// Finds the byte span of the first case-insensitive contiguous occurrence of `needle`
/// inside `haystack` starting at or after `from_byte` that begins on a word boundary.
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

/// Query parsed and lowercased once per completion request to avoid repeating parsing &
/// allocations across thousands of history entries.
struct PreParsedHistoryQuery {
    raw_trimmed: String,
    lower_trimmed: String,
    lower_q_cmd: String,
    lower_extra_tokens: Vec<String>,
    trailing_space: bool,
    has_ws: bool,
    is_ascii: bool,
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
            is_ascii,
            char_count,
            first_char_lower,
        })
    }
}

/// Fast zero-allocation scorer operating directly on a pre-lowercased candidate string from
/// `HistoryStore::entries_lower`.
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

    // Trailing space (e.g. `"git "`): require exact command-token match so `"git-lfs ..."` never matches.
    if parsed.trailing_space && !parsed.has_ws {
        if c_cmd_lower != parsed.lower_q_cmd || cand_lower.len() <= parsed.lower_q_cmd.len() {
            return None;
        }
        let qlen = parsed.lower_trimmed.len().min(48) as i32;
        let extra = cand_lower
            .len()
            .saturating_sub(parsed.lower_trimmed.len())
            .min(80) as i32;
        return Some(320 + qlen * 16 - extra);
    }

    // Tier 1: Prefix match.
    if cand_lower.starts_with(&parsed.lower_trimmed) {
        let qlen = parsed.lower_trimmed.len().min(48) as i32;
        let extra = cand_lower
            .len()
            .saturating_sub(parsed.lower_trimmed.len())
            .min(80) as i32;
        return Some(320 + qlen * 16 - extra);
    }

    // Tier 2: Multi-token ordered command match.
    if parsed.has_ws {
        let mut score = if c_cmd_lower.starts_with(&parsed.lower_q_cmd) {
            let exact_bonus = if c_cmd_lower.len() == parsed.lower_q_cmd.len() {
                40
            } else {
                0
            };
            180 + exact_bonus + (parsed.lower_q_cmd.len().min(16) as i32) * 8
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
            score += 58 + (tok.len().min(16) as i32) * 6;
            search_from = end_b;
        }
        let extra = cand_lower
            .len()
            .saturating_sub(parsed.lower_trimmed.len())
            .min(80) as i32;
        return Some(score - extra / 2);
    }

    // Tier 3: Single-token query without whitespace -> manual trigger only, contiguous word-boundary.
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
            let qlen = parsed.lower_trimmed.len().min(32) as i32;
            let lead_penalty = (start_b.min(48) as i32) * 2;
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
    if parsed.is_ascii && candidate.is_ascii() {
        let query_trimmed = parsed.raw_trimmed.as_str();
        let c_cmd_end = candidate
            .find(char::is_whitespace)
            .unwrap_or(candidate.len());
        let c_cmd = &candidate[..c_cmd_end];

        if parsed.trailing_space && !parsed.has_ws {
            if !c_cmd.eq_ignore_ascii_case(&parsed.lower_q_cmd)
                || candidate.len() <= parsed.lower_q_cmd.len()
            {
                return None;
            }
            let qlen = query_trimmed.len().min(48) as i32;
            let extra = candidate.len().saturating_sub(query_trimmed.len()).min(80) as i32;
            return Some(320 + qlen * 16 - extra);
        }

        if candidate.len() >= query_trimmed.len()
            && candidate.as_bytes()[..query_trimmed.len()]
                .eq_ignore_ascii_case(query_trimmed.as_bytes())
        {
            let qlen = query_trimmed.len().min(48) as i32;
            let extra = candidate.len().saturating_sub(query_trimmed.len()).min(80) as i32;
            return Some(320 + qlen * 16 - extra);
        }

        if parsed.has_ws {
            let mut score = if c_cmd.len() >= parsed.lower_q_cmd.len()
                && c_cmd.as_bytes()[..parsed.lower_q_cmd.len()]
                    .eq_ignore_ascii_case(parsed.lower_q_cmd.as_bytes())
            {
                let exact_bonus = if c_cmd.len() == parsed.lower_q_cmd.len() {
                    40
                } else {
                    0
                };
                180 + exact_bonus + (parsed.lower_q_cmd.len().min(16) as i32) * 8
            } else if !strict_auto
                && parsed.lower_q_cmd.len() >= 2
                && candidate.as_bytes()[0].eq_ignore_ascii_case(&parsed.lower_q_cmd.as_bytes()[0])
            {
                let slice_end = candidate.len().min(32);
                let fuzzy_score = FuzzyMatcher.score_fast(
                    parsed.lower_q_cmd.as_bytes(),
                    &parsed.lower_q_cmd,
                    &candidate[..slice_end],
                )?;
                90 + fuzzy_score.min(100)
            } else {
                return None;
            };

            let mut search_from = if c_cmd.len() >= parsed.lower_q_cmd.len()
                && c_cmd.as_bytes()[..parsed.lower_q_cmd.len()]
                    .eq_ignore_ascii_case(parsed.lower_q_cmd.as_bytes())
            {
                c_cmd_end
            } else {
                0
            };

            if parsed.lower_extra_tokens.is_empty() {
                return None;
            }
            for tok in &parsed.lower_extra_tokens {
                let (_, end_b) = find_ci_boundary_substring_from(candidate, tok, search_from)?;
                score += 58 + (tok.len().min(16) as i32) * 6;
                search_from = end_b;
            }
            let extra = candidate.len().saturating_sub(query_trimmed.len()).min(80) as i32;
            return Some(score - extra / 2);
        }

        if strict_auto || parsed.char_count < 3 {
            return None;
        }
        let mut search_from = 0usize;
        while let Some((start_b, end_b)) =
            find_ci_substring_from(candidate, query_trimmed, search_from)
        {
            let at_boundary = start_b == 0 || is_boundary_byte(candidate.as_bytes()[start_b - 1]);
            if at_boundary {
                let qlen = query_trimmed.len().min(32) as i32;
                let lead_penalty = (start_b.min(48) as i32) * 2;
                return Some((140 + qlen * 8 - lead_penalty).max(20));
            }
            search_from = end_b;
        }
        return None;
    }

    let cand_lower = candidate.to_lowercase();
    let c_cmd_end = cand_lower
        .find(char::is_whitespace)
        .unwrap_or(cand_lower.len());
    score_history_indexed(parsed, &cand_lower, c_cmd_end, strict_auto, None)
}

/// Dedicated history command scorer preventing scattered subsequence noise (like `whoami`
/// matching `ls /nix/store/...w...ho...m...i`).
///
/// - Tier 1: Case-insensitive prefix match (always enabled).
/// - Tier 2: Multi-token ordered command match (command token prefix, or compact command-start
///   fuzzy match on manual trigger, followed by every subsequent query token occurring in order
///   as a contiguous case-insensitive substring).
/// - Tier 3 (manual trigger only, single token >= 3 chars): contiguous word-boundary substring.
pub fn score_history_entry(query_trimmed: &str, candidate: &str, strict_auto: bool) -> Option<i32> {
    let parsed = PreParsedHistoryQuery::parse(query_trimmed)?;
    score_history_entry_parsed(&parsed, candidate, strict_auto)
}

/// Collects highlight character indices inside a history command string, highlighting either
/// the exact prefix or each matched contiguous token span cleanly.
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
// Unified Completion Engine
// ---------------------------------------------------------------------------

/// Coordinates built-in CLI specs, local/remote shell history, and local/remote filesystem paths
/// into ranked [`CompletionItem`] lists.
pub struct IntelliSenseEngine {
    history: Arc<RwLock<HistoryStore>>,
    paths: Mutex<PathProvider>,
    remote: Arc<RemoteIntelliSenseProvider>,
    matcher: FuzzyMatcher,
}

impl Default for IntelliSenseEngine {
    fn default() -> Self {
        Self::new(Arc::new(RwLock::new(HistoryStore::default())))
    }
}

impl IntelliSenseEngine {
    pub fn new(history: Arc<RwLock<HistoryStore>>) -> Self {
        Self::with_remote(history, Arc::new(RemoteIntelliSenseProvider::new()))
    }

    /// Creates an engine backed by an explicit [`RemoteIntelliSenseProvider`] (ideal for tests).
    pub fn with_remote(
        history: Arc<RwLock<HistoryStore>>,
        remote: Arc<RemoteIntelliSenseProvider>,
    ) -> Self {
        Self {
            history,
            paths: Mutex::new(PathProvider::new()),
            remote,
            matcher: FuzzyMatcher,
        }
    }

    #[inline]
    pub fn history(&self) -> &Arc<RwLock<HistoryStore>> {
        &self.history
    }

    #[inline]
    pub fn remote(&self) -> &Arc<RemoteIntelliSenseProvider> {
        &self.remote
    }

    #[inline]
    pub fn matcher(&self) -> &FuzzyMatcher {
        &self.matcher
    }

    pub fn clear_path_cache(&self) {
        self.paths.lock().clear_cache();
        self.remote.clear_path_cache();
    }

    pub fn mark_paths_stale(&self) {
        self.paths.lock().mark_all_stale();
    }

    pub fn path_cache_revision(&self) -> u64 {
        self.paths.lock().revision()
    }

    pub fn remote_path_cache_revision(&self) -> u64 {
        self.remote.path_cache_revision()
    }

    pub fn remote_history_revision(&self) -> u64 {
        self.remote.history_revision()
    }

    /// Generates up to `config.max_visible_items` ranked completions for `line_before_cursor`.
    pub fn complete(
        &self,
        line_before_cursor: &str,
        cwd: Option<&str>,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
    ) -> Vec<CompletionItem> {
        self.complete_with_options(line_before_cursor, cwd, true, config, manual_trigger)
    }

    /// Generates up to `config.max_visible_items` ranked completions with explicit session
    /// locality (when `is_local == false`, local filesystem paths are never read; use
    /// [`Self::complete_for_session`] to supply the remote [`SessionId`]).
    pub fn complete_with_options(
        &self,
        line_before_cursor: &str,
        cwd: Option<&str>,
        is_local: bool,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
    ) -> Vec<CompletionItem> {
        self.complete_for_session(
            line_before_cursor,
            None,
            cwd,
            is_local,
            config,
            manual_trigger,
        )
    }

    /// Session-aware completion supporting both local sessions and SFTP-cached remote SSH sessions.
    pub fn complete_for_session(
        &self,
        line_before_cursor: &str,
        session_id: Option<SessionId>,
        cwd: Option<&str>,
        is_local: bool,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
    ) -> Vec<CompletionItem> {
        self.complete_impl(
            line_before_cursor,
            session_id,
            cwd,
            is_local,
            config,
            manual_trigger,
            true,
            false,
            None,
        )
    }

    /// Non-blocking interactive completion variant used by live GPUI overlays.
    /// Dispatches directory reads on a lazy background thread and signals `path_ready_notify`.
    pub fn complete_interactive(
        &self,
        line_before_cursor: &str,
        cwd: Option<&str>,
        is_local: bool,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
        path_ready_notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> Vec<CompletionItem> {
        self.complete_interactive_for_session(
            line_before_cursor,
            None,
            cwd,
            is_local,
            config,
            manual_trigger,
            path_ready_notify,
        )
    }

    /// Session-aware non-blocking interactive completion used by live GPUI overlays.
    /// Dispatches local FS reads and debounced remote SFTP fetches asynchronously and notifies
    /// `bg_ready_notify` upon completion.
    #[allow(clippy::too_many_arguments)]
    pub fn complete_interactive_for_session(
        &self,
        line_before_cursor: &str,
        session_id: Option<SessionId>,
        cwd: Option<&str>,
        is_local: bool,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
        bg_ready_notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> Vec<CompletionItem> {
        self.complete_impl(
            line_before_cursor,
            session_id,
            cwd,
            is_local,
            config,
            manual_trigger,
            false,
            true,
            bg_ready_notify,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn complete_impl(
        &self,
        line_before_cursor: &str,
        session_id: Option<SessionId>,
        cwd: Option<&str>,
        is_local: bool,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
        allow_sync_fs: bool,
        allow_remote_bg_fetch: bool,
        bg_ready_notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> Vec<CompletionItem> {
        if !config.enabled {
            return Vec::new();
        }
        if line_before_cursor.trim().is_empty() {
            return Vec::new();
        }
        if !manual_trigger && !config.auto_trigger {
            return Vec::new();
        }

        let ctx = tokenize_command_line(line_before_cursor);
        if ctx.is_comment {
            return Vec::new();
        }
        if !manual_trigger && ctx.command_name.is_none() && ctx.token_unquoted.is_empty() {
            return Vec::new();
        }
        // A bare single `"/"` in command position is frequently a terminal spinner frame
        // (`|`, `/`, `-`, `\`) rather than an intentional root-directory executable path;
        // require at least one more character (e.g. `"/u"`, `"./"`) or explicit manual trigger,
        // while keeping argument-position `"cd /"` / `"ls /"` auto-triggered.
        if !manual_trigger && ctx.command_name.is_none() && ctx.token_unquoted == "/" {
            return Vec::new();
        }

        let limit = config.max_visible_items.clamp(
            IntelliSenseConfig::MIN_VISIBLE_ITEMS,
            IntelliSenseConfig::MAX_VISIBLE_ITEMS,
        );

        let token_query = ctx.token_unquoted.as_str();
        let token_lower = token_query.to_ascii_lowercase();
        let token_lower_bytes = token_lower.as_bytes();
        let explicit_path = if is_local {
            PathProvider::should_suggest_paths(token_query, false)
        } else {
            should_suggest_remote_paths(token_query, false)
        };
        let want_remote_hist = !is_local && config.enable_remote_history && session_id.is_some();
        let want_any_hist = config.enable_history || want_remote_hist;

        // Enforce min_prefix_chars for auto-trigger on the first command token (never block
        // subcommands/flags after a space or explicit path prefixes!).
        if !manual_trigger
            && ctx.command_name.is_none()
            && !ctx.trailing_space
            && token_query.chars().count() < config.min_prefix_chars
            && !explicit_path
        {
            return Vec::new();
        }

        let mut items: Vec<CompletionItem> = Vec::with_capacity(limit * 4);
        let mut seen_labels: HashSet<String> = HashSet::with_capacity(limit * 4);

        let freeform_value_pos =
            prev_flag_expects_freeform_value(&ctx.prev_args) && !ctx.in_flag_position;

        match ctx.command_name.as_deref() {
            None => {
                if !manual_trigger && ctx.in_open_quote {
                    if explicit_path {
                        self.collect_paths_for_locality(
                            is_local,
                            session_id,
                            token_query,
                            cwd,
                            false,
                            false,
                            limit,
                            config,
                            manual_trigger,
                            allow_sync_fs,
                            allow_remote_bg_fetch,
                            bg_ready_notify,
                            &mut seen_labels,
                            &mut items,
                        );
                    }
                } else {
                    // Command position (first token of active simple command segment)
                    if config.enable_specs && !explicit_path {
                        self.collect_top_level_commands(
                            token_query,
                            token_lower_bytes,
                            manual_trigger,
                            &mut seen_labels,
                            &mut items,
                        );
                    }
                    if explicit_path {
                        self.collect_paths_for_locality(
                            is_local,
                            session_id,
                            token_query,
                            cwd,
                            false,
                            false,
                            limit,
                            config,
                            manual_trigger,
                            allow_sync_fs,
                            allow_remote_bg_fetch,
                            bg_ready_notify,
                            &mut seen_labels,
                            &mut items,
                        );
                    }
                    let seg_query = ctx.segment_raw.trim_start();
                    if want_any_hist && (manual_trigger || seg_query.chars().count() >= 2) {
                        let non_hist_count = items.len();
                        let hist_limit = if non_hist_count > 0 {
                            (limit / 2).max(2)
                        } else {
                            limit
                        };
                        self.collect_all_history_completions(
                            is_local,
                            session_id,
                            seg_query,
                            hist_limit,
                            config,
                            !manual_trigger,
                            allow_remote_bg_fetch,
                            bg_ready_notify,
                            &mut seen_labels,
                            &mut items,
                        );
                    }
                }
            }
            Some(cmd_name) => {
                let spec = if config.enable_specs {
                    lookup_command(cmd_name)
                } else {
                    None
                };
                let dirs_only = cmd_name.eq_ignore_ascii_case("cd")
                    || cmd_name.eq_ignore_ascii_case("pushd")
                    || cmd_name.eq_ignore_ascii_case("rmdir")
                    || cmd_name.eq_ignore_ascii_case("chdir")
                    || cmd_name.eq_ignore_ascii_case("sl")
                    || cmd_name.eq_ignore_ascii_case("set-location");
                let prev_expects_path = prev_token_expects_path(&ctx.prev_args);

                if !manual_trigger && ctx.in_open_quote {
                    let expect_path = prev_expects_path
                        || spec.is_some_and(|s| s.expects_path)
                        || spec.is_some_and(|s| {
                            resolve_subcommand_chain(s, &ctx.prev_args)
                                .0
                                .is_some_and(|sub| sub.expects_path)
                        });
                    self.collect_paths_for_locality(
                        is_local,
                        session_id,
                        token_query,
                        cwd,
                        expect_path,
                        dirs_only,
                        limit,
                        config,
                        manual_trigger,
                        allow_sync_fs,
                        allow_remote_bg_fetch,
                        bg_ready_notify,
                        &mut seen_labels,
                        &mut items,
                    );
                } else {
                    if let Some(cmd_spec) = spec {
                        let (matched_sub, active_subs, active_flags) =
                            resolve_subcommand_chain(cmd_spec, &ctx.prev_args);

                        if !freeform_value_pos || manual_trigger {
                            // 1. Subcommands (when not explicitly typing a `-flag`)
                            if !ctx.in_flag_position && !active_subs.is_empty() {
                                self.collect_subcommands(
                                    active_subs,
                                    token_query,
                                    token_lower_bytes,
                                    manual_trigger,
                                    &mut seen_labels,
                                    &mut items,
                                );
                            }

                            // 2. Flags (only when user typed `-` or triggered manually)
                            if ctx.in_flag_position || manual_trigger {
                                self.collect_flags(
                                    active_flags,
                                    &ctx.prev_args,
                                    token_query,
                                    token_lower_bytes,
                                    40,
                                    manual_trigger,
                                    &mut seen_labels,
                                    &mut items,
                                );
                                if matched_sub.is_some() && !cmd_spec.flags.is_empty() {
                                    self.collect_flags(
                                        cmd_spec.flags,
                                        &ctx.prev_args,
                                        token_query,
                                        token_lower_bytes,
                                        10,
                                        manual_trigger,
                                        &mut seen_labels,
                                        &mut items,
                                    );
                                }
                            }

                            // 3. Path completions when token looks like a path OR command/subcommand expects paths
                            let expect_path = cmd_spec.expects_path
                                || matched_sub.is_some_and(|s| s.expects_path)
                                || prev_expects_path;
                            self.collect_paths_for_locality(
                                is_local,
                                session_id,
                                token_query,
                                cwd,
                                expect_path,
                                dirs_only,
                                limit,
                                config,
                                manual_trigger,
                                allow_sync_fs,
                                allow_remote_bg_fetch,
                                bg_ready_notify,
                                &mut seen_labels,
                                &mut items,
                            );
                        }
                    } else if !freeform_value_pos || manual_trigger {
                        self.collect_paths_for_locality(
                            is_local,
                            session_id,
                            token_query,
                            cwd,
                            prev_expects_path || manual_trigger,
                            dirs_only,
                            limit,
                            config,
                            manual_trigger,
                            allow_sync_fs,
                            allow_remote_bg_fetch,
                            bg_ready_notify,
                            &mut seen_labels,
                            &mut items,
                        );
                    }

                    // 4. Contextual full-line history matches (also allows fallback in flag
                    //    position when no spec matched or zero spec flags matched).
                    let allow_hist_for_flags =
                        !ctx.in_flag_position || spec.is_none() || items.is_empty();
                    if want_any_hist
                        && allow_hist_for_flags
                        && (!freeform_value_pos || manual_trigger)
                    {
                        let non_hist_count = items.len();
                        let hist_limit = if non_hist_count > 0 {
                            (limit / 2).max(2)
                        } else {
                            limit
                        };
                        self.collect_all_history_completions(
                            is_local,
                            session_id,
                            ctx.segment_raw.trim_start(),
                            hist_limit,
                            config,
                            !manual_trigger,
                            allow_remote_bg_fetch,
                            bg_ready_notify,
                            &mut seen_labels,
                            &mut items,
                        );
                    }
                }
            }
        }

        // Partial top-K selection & deterministic ordering.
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

        // Compute match highlight indices ONLY for the top-K final winners!
        let seg_query = ctx.segment_raw.trim_start();
        for item in &mut items {
            if item.replace_segment {
                collect_history_match_indices(seg_query, &item.label, &mut item.match_indices);
            } else {
                let match_q = if item.kind == CompletionKind::Path {
                    token_query
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or(token_query)
                } else {
                    token_query
                };
                self.matcher
                    .collect_match_indices(match_q, &item.label, &mut item.match_indices);
            }
        }

        items
    }

    fn collect_top_level_commands(
        &self,
        query: &str,
        query_lower: &[u8],
        manual_trigger: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let prefix_only = !manual_trigger
            && (query.chars().count() <= 2
                || COMMAND_SPECS.iter().any(|s| {
                    s.name.eq_ignore_ascii_case(query)
                        || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(query))
                }));
        for spec in COMMAND_SPECS {
            if !manual_trigger && spec.name.eq_ignore_ascii_case(query) {
                continue;
            }
            if prefix_only && !starts_with_ci(spec.name, query) {
                continue;
            }
            let Some(score) = self.matcher.score_fast(query_lower, query, spec.name) else {
                continue;
            };
            if !seen.insert(spec.name.to_string()) {
                continue;
            }
            out.push(CompletionItem {
                label: spec.name.to_string(),
                insert_text: spec.name.to_string(),
                kind: CompletionKind::Command,
                detail: None,
                description: spec.description.to_string(),
                score: score + 65,
                match_indices: Vec::new(),
                append_space: true,
                replace_segment: false,
            });
        }
    }

    fn collect_subcommands(
        &self,
        subcommands: &[SubcommandSpec],
        query: &str,
        query_lower: &[u8],
        manual_trigger: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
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
            let Some(base_score) = self.matcher.score_fast(query_lower, query, sub.name) else {
                continue;
            };
            if !seen.insert(sub.name.to_string()) {
                continue;
            }
            // Slight ordering bonus for most-used subcommands listed first when query is empty
            let order_bonus = if query.is_empty() {
                (subcommands.len().saturating_sub(order_idx)).min(32) as i32
            } else {
                0
            };
            out.push(CompletionItem {
                label: sub.name.to_string(),
                insert_text: sub.name.to_string(),
                kind: CompletionKind::Subcommand,
                detail: None,
                description: sub.description.to_string(),
                score: base_score + 85 + order_bonus,
                match_indices: Vec::new(),
                append_space: true,
                replace_segment: false,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_flags(
        &self,
        flags: &[FlagSpec],
        prev_args: &[String],
        query: &str,
        query_lower: &[u8],
        tier_bonus: i32,
        manual_trigger: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let exact_exists = !manual_trigger
            && flags
                .iter()
                .any(|f| f.short == Some(query) || f.long == Some(query));
        for flag in flags {
            if !manual_trigger && (flag.short == Some(query) || flag.long == Some(query)) {
                continue;
            }
            if exact_exists
                && !flag.long.is_some_and(|l| starts_with_ci(l, query))
                && !flag.short.is_some_and(|s| starts_with_ci(s, query))
            {
                continue;
            }
            // Skip flags already passed earlier on the command line (unless repeatable like -e/-v/-H/-p/-L)
            let repeatable = matches!(
                flag.short,
                Some("-e" | "-v" | "-H" | "-p" | "-L" | "-R" | "-o" | "-g" | "-t")
            );
            if !repeatable
                && prev_args.iter().any(|a| {
                    flag.short.is_some_and(|s| a == s) || flag.long.is_some_and(|l| a == l)
                })
            {
                continue;
            }

            // Pick best matching form (`--long` vs `-s`).
            let candidate_token = match (flag.long, flag.short) {
                (Some(long), Some(short)) => {
                    if query.starts_with("--") {
                        long
                    } else if query.starts_with('-') && query.len() <= 2 {
                        // Match short if exact short prefix, else prefer long
                        if short.starts_with(query) {
                            short
                        } else {
                            long
                        }
                    } else {
                        long
                    }
                }
                (Some(long), None) => long,
                (None, Some(short)) => short,
                (None, None) => continue,
            };

            let score = self
                .matcher
                .score_fast(query_lower, query, candidate_token)
                .or_else(|| {
                    flag.short
                        .and_then(|s| self.matcher.score_fast(query_lower, query, s))
                })
                .or_else(|| {
                    flag.long
                        .and_then(|l| self.matcher.score_fast(query_lower, query, l))
                });
            let Some(base_score) = score else {
                continue;
            };

            let label = match (flag.short, flag.long) {
                (Some(s), Some(l)) => format!("{l}, {s}"),
                (None, Some(l)) => l.to_string(),
                (Some(s), None) => s.to_string(),
                (None, None) => continue,
            };
            if !seen.insert(label.clone()) {
                continue;
            }

            let insert_text = if query.starts_with('-')
                && !query.starts_with("--")
                && let Some(s) = flag.short
                && s.starts_with(query)
            {
                s.to_string()
            } else {
                flag.primary_token().to_string()
            };

            out.push(CompletionItem {
                label,
                insert_text,
                kind: CompletionKind::Flag,
                detail: flag.arg_hint.map(ToString::to_string),
                description: flag.description.to_string(),
                score: base_score + 60 + tier_bonus,
                match_indices: Vec::new(),
                append_space: true,
                replace_segment: false,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_all_history_completions(
        &self,
        is_local: bool,
        session_id: Option<SessionId>,
        segment_query: &str,
        limit: usize,
        config: &IntelliSenseConfig,
        strict_auto: bool,
        allow_remote_bg_fetch: bool,
        bg_ready_notify: Option<&Arc<tokio::sync::Notify>>,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        if segment_query.is_empty() || limit == 0 {
            return;
        }
        let Some(parsed) = PreParsedHistoryQuery::parse(segment_query) else {
            return;
        };
        let mut seen_normalized: HashSet<String> = HashSet::with_capacity(limit * 2);
        let mut prefix_bucket_counts: HashMap<String, usize> = HashMap::with_capacity(limit * 2);

        // 1. Per-session isolated remote SSH history (opt-in only, never consulted on local sessions).
        if !is_local
            && config.enable_remote_history
            && let Some(sid) = session_id
        {
            if allow_remote_bg_fetch {
                self.remote
                    .ensure_remote_history_loading(sid, bg_ready_notify.cloned());
            }
            self.remote.with_session_history(sid, |remote_store| {
                collect_history_from_store(
                    remote_store,
                    &parsed,
                    limit,
                    strict_auto,
                    45,
                    Some("SSH"),
                    &mut seen_normalized,
                    &mut prefix_bucket_counts,
                    seen,
                    out,
                );
            });
        }

        // 2. Local shell history (deduplicated against any matching remote session commands).
        if config.enable_history {
            let guard = self.history.read();
            collect_history_from_store(
                &guard,
                &parsed,
                limit,
                strict_auto,
                35,
                None,
                &mut seen_normalized,
                &mut prefix_bucket_counts,
                seen,
                out,
            );
        }
    }

    /// Routes path completion strictly by session locality so remote SSH sessions NEVER leak
    /// local filesystem entries while serving debounced, TTL-cached remote SFTP listings.
    #[allow(clippy::too_many_arguments)]
    fn collect_paths_for_locality(
        &self,
        is_local: bool,
        session_id: Option<SessionId>,
        token: &str,
        cwd: Option<&str>,
        expect_path: bool,
        dirs_only: bool,
        limit: usize,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
        allow_sync_fs: bool,
        allow_remote_bg_fetch: bool,
        bg_ready_notify: Option<&Arc<tokio::sync::Notify>>,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        if is_local {
            if config.enable_paths && PathProvider::should_suggest_paths(token, expect_path) {
                self.collect_path_completions(
                    token,
                    cwd,
                    dirs_only,
                    limit,
                    manual_trigger,
                    allow_sync_fs,
                    bg_ready_notify,
                    seen,
                    out,
                );
            }
            return;
        }

        // Remote SSH session: NEVER consult local `PathProvider`.
        if !config.enable_remote_paths {
            return;
        }
        let Some(sid) = session_id else {
            return;
        };
        if !should_suggest_remote_paths(token, expect_path) {
            return;
        }
        self.collect_remote_path_completions(
            sid,
            token,
            cwd,
            dirs_only,
            limit,
            config.remote_path_ttl(),
            manual_trigger,
            allow_remote_bg_fetch,
            bg_ready_notify,
            seen,
            out,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_remote_path_completions(
        &self,
        session_id: SessionId,
        token: &str,
        cwd: Option<&str>,
        dirs_only: bool,
        limit: usize,
        ttl: Duration,
        manual_trigger: bool,
        allow_bg_fetch: bool,
        bg_ready_notify: Option<&Arc<tokio::sync::Notify>>,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let Some(lookup) = self.remote.lookup_dir_entries(
            session_id,
            token,
            cwd,
            ttl,
            allow_bg_fetch,
            bg_ready_notify,
        ) else {
            return;
        };

        // Guide bare `.` / `..` into `./` or `../` only when remote listing data or an active
        // SSH session is available (safe empty fallback when SFTP is unavailable/disconnected).
        if (token == "." || token == "..")
            && (!lookup.entries.is_empty() || self.remote.has_connected_session(session_id))
            && seen.insert(format!("{token}/"))
        {
            let label = format!("{token}/");
            out.push(CompletionItem {
                label: label.clone(),
                insert_text: label,
                kind: CompletionKind::Path,
                detail: Some("SSH".to_string()),
                description: "Remote directory".to_string(),
                score: 360,
                match_indices: Vec::new(),
                append_space: false,
                replace_segment: false,
            });
        }

        if lookup.entries.is_empty() {
            return;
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
            if let Some(base) = self
                .matcher
                .score_fast(q_bytes, &lookup.query_segment, &entry.name)
            {
                let dir_bonus = if entry.is_dir { 12 } else { 0 };
                scored.push((base + 55 + dir_bonus, idx));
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
            let insert_text = escape_path_if_needed(&raw_joined);
            if !manual_trigger && !entry.is_dir && insert_text == token {
                continue;
            }
            if !seen.insert(insert_text.clone()) {
                continue;
            }
            let description = if entry.is_dir {
                "Remote directory"
            } else if entry.is_symlink {
                "Remote symlink"
            } else {
                "Remote file"
            };
            out.push(CompletionItem {
                label: display_name,
                insert_text,
                kind: CompletionKind::Path,
                detail: Some("SSH".to_string()),
                description: description.to_string(),
                score,
                match_indices: Vec::new(),
                // Directories omit trailing space so directory acceptance chains seamlessly.
                append_space: !entry.is_dir,
                replace_segment: false,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_path_completions(
        &self,
        token: &str,
        cwd: Option<&str>,
        dirs_only: bool,
        limit: usize,
        manual_trigger: bool,
        allow_sync_fs: bool,
        path_ready_notify: Option<&Arc<tokio::sync::Notify>>,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        // Guide bare `.` / `..` directly into `./` or `../` so descending feels effortless.
        if (token == "." || token == "..") && seen.insert(format!("{token}/")) {
            let label = format!("{token}/");
            out.push(CompletionItem {
                label: label.clone(),
                insert_text: label,
                kind: CompletionKind::Path,
                detail: None,
                description: "Directory".to_string(),
                score: 360,
                match_indices: Vec::new(),
                append_space: false,
                replace_segment: false,
            });
        }

        let Some(lookup) =
            self.paths
                .lock()
                .lookup_dir_entries(token, cwd, allow_sync_fs, path_ready_notify)
        else {
            return;
        };
        if lookup.entries.is_empty() {
            return;
        }
        let show_hidden = lookup.query_segment.starts_with('.');
        let query_lower = lookup.query_segment.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let mut scored: Vec<(i32, usize)> = Vec::with_capacity(lookup.entries.len());

        for (idx, entry) in lookup.entries.iter().enumerate() {
            if dirs_only && !entry.is_dir {
                continue;
            }
            if !show_hidden && entry.name.starts_with('.') {
                continue;
            }
            if let Some(base) = self
                .matcher
                .score_fast(q_bytes, &lookup.query_segment, &entry.name)
            {
                let dir_bonus = if entry.is_dir { 12 } else { 0 };
                scored.push((base + 55 + dir_bonus, idx));
            }
        }
        partial_top_k(&mut scored, limit.saturating_mul(2));

        // Format display_name / insert_text ONLY for top-K winning entries (zero wasted allocations).
        for (score, idx) in scored {
            let entry = &lookup.entries[idx];
            let display_name = if entry.is_dir {
                format!("{}{}", entry.name, lookup.sep)
            } else {
                entry.name.clone()
            };
            let raw_joined = format!("{}{}", lookup.display_prefix, display_name);
            let insert_text = escape_path_if_needed(&raw_joined);
            if !manual_trigger && !entry.is_dir && insert_text == token {
                continue;
            }
            if !seen.insert(insert_text.clone()) {
                continue;
            }
            out.push(CompletionItem {
                label: display_name,
                insert_text,
                kind: CompletionKind::Path,
                detail: None,
                description: if entry.is_dir {
                    "Directory".to_string()
                } else {
                    "File".to_string()
                },
                score,
                match_indices: Vec::new(),
                // Directories do NOT append a trailing space so the user can keep descending.
                append_space: !entry.is_dir,
                replace_segment: false,
            });
        }
    }
}

/// Shared indexed history scorer & deduplicator used by both local and per-session remote stores.
#[allow(clippy::too_many_arguments)]
fn collect_history_from_store(
    store: &HistoryStore,
    parsed: &PreParsedHistoryQuery,
    limit: usize,
    strict_auto: bool,
    score_bonus: i32,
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
    let target_k = limit.saturating_mul(4);
    let mut scored: Vec<(i32, usize)> = Vec::with_capacity(target_k.min(256));

    let score_idx = |idx: usize,
                     finder: Option<&memmem::Finder<'_>>,
                     out_v: &mut Vec<(i32, usize)>| {
        let cand_lower = store.entry_lower(idx);
        let cmd_end = store.first_cmd_end(idx);
        if let Some(base) = score_history_indexed(parsed, cand_lower, cmd_end, strict_auto, finder)
        {
            let entry = &entries[idx];
            out_v.push((
                base + history_meta_bonus(entry.frequency, entry.last_used_seq, latest_seq),
                idx,
            ));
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
        // Don't suggest the exact command already typed completely.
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
        // Cap near-identical long history commands sharing the same 44-char prefix to 2.
        let bucket: String = entry.command.chars().take(44).collect();
        let count = prefix_bucket_counts.entry(bucket).or_insert(0);
        if *count >= 2 {
            continue;
        }
        if !seen.insert(entry.command.clone()) {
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
        out.push(CompletionItem {
            label: entry.command.clone(),
            insert_text: entry.command.clone(),
            kind: CompletionKind::History,
            detail,
            description: String::new(),
            score: score + score_bonus,
            match_indices: Vec::new(),
            append_space: false,
            replace_segment: true,
        });
    }
}

/// Returns `true` when accepting `item` on `line_before_cursor` should keep auto-trigger armed
/// so the next completion level (directory contents, subcommands, path arguments) opens smoothly.
pub fn should_chain_after_accept(line_before_cursor: &str, item: &CompletionItem) -> bool {
    match item.kind {
        CompletionKind::Path => !item.append_space,
        CompletionKind::Command => lookup_command(&item.insert_text)
            .is_some_and(|spec| !spec.subcommands.is_empty() || spec.expects_path),
        CompletionKind::Subcommand => {
            let ctx = tokenize_command_line(line_before_cursor);
            let Some(cmd_name) = ctx.command_name.as_deref() else {
                return false;
            };
            let Some(spec) = lookup_command(cmd_name) else {
                return false;
            };
            let mut next_args = ctx.prev_args;
            next_args.push(item.insert_text.clone());
            let (_, next_subs, _) = resolve_subcommand_chain(spec, &next_args);
            !next_subs.is_empty()
        }
        CompletionKind::Flag | CompletionKind::History => false,
    }
}

fn prev_token_expects_path(prev_args: &[String]) -> bool {
    let Some(last) = prev_args.last() else {
        return false;
    };
    matches!(
        last.as_str(),
        "-f" | "--file"
            | "--filename"
            | "-i"
            | "-F"
            | "-C"
            | "--directory"
            | "-o"
            | "--output"
            | "-b"
            | "-in"
            | "--values"
            | "--kubeconfig"
            | ">"
            | ">>"
            | "<"
            | "2>"
            | "2>>"
            | "&>"
    )
}

fn prev_flag_expects_freeform_value(prev_args: &[String]) -> bool {
    let Some(last) = prev_args.last() else {
        return false;
    };
    matches!(
        last.as_str(),
        "-m" | "--message" | "-e" | "--eval" | "--author" | "--format" | "--grep" | "--filter"
    )
}

#[inline]
const fn kind_tiebreak_rank(kind: CompletionKind) -> u8 {
    match kind {
        CompletionKind::Subcommand => 0,
        CompletionKind::Flag => 1,
        CompletionKind::Command => 2,
        CompletionKind::Path => 3,
        CompletionKind::History => 4,
    }
}

/// Pure helper matching `std::cmp::Ordering` for sorting stability checks in tests.
pub fn score_order(a: i32, b: i32) -> Ordering {
    b.cmp(&a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_handles_pipes_chains_quotes_env_and_wrappers() {
        let ctx = tokenize_command_line("RUST_LOG=debug sudo git stash p");
        assert_eq!(ctx.command_name.as_deref(), Some("git"));
        assert_eq!(ctx.prev_args, vec!["stash"]);
        assert_eq!(ctx.token_raw, "p");
        assert_eq!(ctx.token_unquoted, "p");
        assert!(!ctx.trailing_space);

        let chained = tokenize_command_line("echo \"a && b\" && cargo clippy --all");
        assert_eq!(chained.command_name.as_deref(), Some("cargo"));
        assert_eq!(chained.prev_args, vec!["clippy"]);
        assert_eq!(chained.token_raw, "--all");
        assert!(chained.in_flag_position);
        assert_eq!(chained.segment_raw, "cargo clippy --all");

        let piped = tokenize_command_line("ps aux | rg -i ");
        assert_eq!(piped.command_name.as_deref(), Some("rg"));
        assert_eq!(piped.prev_args, vec!["-i"]);
        assert!(piped.trailing_space);
        assert_eq!(piped.token_raw, "");
    }

    #[test]
    fn subcommand_and_flag_resolution_ranks_exact_prefix_first() {
        let engine = IntelliSenseEngine::default();
        let cfg = IntelliSenseConfig::default();

        let git_subs = engine.complete("git ch", None, &cfg, false);
        assert_ne!(git_subs, []);
        assert_eq!(git_subs[0].label, "checkout");
        assert_eq!(git_subs[0].kind, CompletionKind::Subcommand);
        assert_eq!(git_subs[0].match_indices, vec![0, 1]);

        let git_flags = engine.complete("git commit --am", None, &cfg, false);
        assert_ne!(git_flags, []);
        assert_eq!(git_flags[0].insert_text, "--amend");
        assert_eq!(git_flags[0].kind, CompletionKind::Flag);

        let nested = engine.complete("docker compose u", None, &cfg, false);
        assert!(
            nested
                .iter()
                .any(|i| i.label == "up" && i.kind == CompletionKind::Subcommand)
        );
    }

    #[test]
    fn fuzzy_ranker_prefers_prefix_and_word_boundaries_over_loose_subsequence() {
        let matcher = FuzzyMatcher;
        let candidates = ["foobaz", "fobz", "fast_build", "fb", "fileBrowser"];
        let ranked = matcher.rank_str_slice("fb", &candidates, 5);
        assert_eq!(candidates[ranked[0].0], "fb");
        // Word-boundary `fast_build` (`_b`) and camelCase `fileBrowser` (`B`) beat non-boundary `foobaz`
        let fb_pos = ranked
            .iter()
            .position(|&(i, _)| candidates[i] == "fast_build")
            .unwrap();
        let camel_pos = ranked
            .iter()
            .position(|&(i, _)| candidates[i] == "fileBrowser")
            .unwrap();
        let loose_pos = ranked
            .iter()
            .position(|&(i, _)| candidates[i] == "foobaz")
            .unwrap();
        assert!(fb_pos < loose_pos);
        assert!(camel_pos < loose_pos);
    }

    #[test]
    fn replacement_bytes_emits_only_suffix_on_prefix_and_minimal_del_on_fuzzy() {
        // Exact prefix match -> zero DEL bytes!
        let item_prefix = CompletionItem {
            label: "checkout".into(),
            insert_text: "checkout".into(),
            kind: CompletionKind::Subcommand,
            detail: None,
            description: String::new(),
            score: 100,
            match_indices: vec![0, 1],
            append_space: true,
            replace_segment: false,
        };
        assert_eq!(
            compute_replacement_bytes("git ch", &item_prefix),
            b"eckout ".to_vec()
        );

        // Fuzzy match (`cko` -> `checkout `) -> shares `'c'`, erases `ko` (2 DEL), writes `heckout `
        assert_eq!(
            compute_replacement_bytes("git cko", &item_prefix),
            b"\x7f\x7fheckout ".to_vec()
        );

        // History full-segment completion after `&&`
        let hist = CompletionItem {
            label: "cargo test -p pawsh-core".into(),
            insert_text: "cargo test -p pawsh-core".into(),
            kind: CompletionKind::History,
            detail: None,
            description: String::new(),
            score: 90,
            match_indices: vec![],
            append_space: false,
            replace_segment: true,
        };
        assert_eq!(
            compute_replacement_bytes("git status && cargo te", &hist),
            b"st -p pawsh-core".to_vec()
        );
    }

    #[test]
    fn empty_line_and_disabled_config_return_no_suggestions() {
        let engine = IntelliSenseEngine::default();
        let mut cfg = IntelliSenseConfig::default();
        assert_eq!(engine.complete("", None, &cfg, false), []);
        assert_eq!(engine.complete("   ", None, &cfg, true), []);

        cfg.enabled = false;
        assert_eq!(engine.complete("git st", None, &cfg, true), []);
    }

    #[test]
    fn history_frequency_and_recency_boost_ranking() {
        let store = Arc::new(RwLock::new(HistoryStore::default()));
        {
            let mut g = store.write();
            g.record("kubectl get pods -n staging");
            g.record("kubectl get pods -n prod");
            g.record("kubectl get pods -n prod");
            g.record("kubectl get pods -n prod");
        }
        let engine = IntelliSenseEngine::new(store);
        let cfg = IntelliSenseConfig::default();
        let items = engine.complete("kubectl get p", None, &cfg, false);
        let hist_items: Vec<&CompletionItem> = items
            .iter()
            .filter(|i| i.kind == CompletionKind::History)
            .collect();
        assert!(hist_items.len() >= 2);
        assert_eq!(hist_items[0].label, "kubectl get pods -n prod");
    }

    #[test]
    fn contextual_noise_guards_suppress_comments_flags_freeform_values_and_dupes() {
        let store = Arc::new(RwLock::new(HistoryStore::default()));
        {
            let mut g = store.write();
            g.record("ls /nix/store/v5shc8nbgg7nkb3hmlm9a1w7glr54x8g-home-manager-cli-a");
            g.record("ls /nix/store/v5shc8nbgg7nkb3hmlm9a1w7glr54x8g-home-manager-cli-b");
            g.record("ls /nix/store/v5shc8nbgg7nkb3hmlm9a1w7glr54x8g-home-manager-cli-c");
            g.record("ls /nix/store/v5shc8nbgg7nkb3hmlm9a1w7glr54x8g-home-manager-cli-d");
            g.record("echo   hello   world");
            g.record("echo hello world");
        }
        let engine = IntelliSenseEngine::new(store);
        let cfg = IntelliSenseConfig::default();

        // Comment line -> silent.
        assert_eq!(engine.complete("# git st", None, &cfg, false), []);

        // Right after pipe/chain operator with empty token -> silent on auto-trigger.
        assert_eq!(engine.complete("ls | ", None, &cfg, false), []);

        // Free-form value flag `-m` -> silent on auto-trigger.
        assert_eq!(engine.complete("git commit -m fi", None, &cfg, false), []);

        // Uninvited flags after `git status ` -> no Flag items unless `-` typed.
        let status_space = engine.complete("git status ", None, &cfg, false);
        assert!(!status_space.iter().any(|i| i.kind == CompletionKind::Flag));
        let status_dash = engine.complete("git status -", None, &cfg, false);
        assert!(status_dash.iter().any(|i| i.kind == CompletionKind::Flag));

        // Open quote on non-path command -> silent on auto-trigger.
        assert_eq!(engine.complete("echo \"git st", None, &cfg, false), []);

        // Exact command match suppressed on auto-trigger.
        assert!(
            !engine
                .complete("git", None, &cfg, false)
                .iter()
                .any(|i| i.kind == CompletionKind::Command && i.label == "git")
        );

        // History diversity: 44-char bucket caps near-identical long commands at 2.
        let nix_hist = engine.complete("ls /nix/store", None, &cfg, false);
        assert_eq!(nix_hist.len(), 2);

        // Normalized whitespace deduplication collapses duplicate `echo hello world`.
        let echo_hist = engine.complete("echo hel", None, &cfg, false);
        assert_eq!(echo_hist.len(), 1);
    }

    #[test]
    fn min_prefix_chars_defaults_to_two_and_unknown_cmd_does_not_dump_paths() {
        let cfg = IntelliSenseConfig::default();
        assert_eq!(cfg.min_prefix_chars, 2);
        let engine = IntelliSenseEngine::default();
        assert_eq!(engine.complete("g", None, &cfg, false), []);
        assert_ne!(engine.complete("gi", None, &cfg, false), []);

        let uniq = format!(
            "pawsh_unknown_cmd_path_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("secret.txt"), b"x").unwrap();
        assert_eq!(
            engine.complete_with_options("myunknowncmd ", root.to_str(), true, &cfg, false),
            []
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn exact_full_commands_and_subcommands_never_suggest_irrelevant_matches() {
        let store = Arc::new(RwLock::new(HistoryStore::default()));
        {
            let mut g = store.write();
            for _ in 0..5 {
                g.record("whoami");
            }
            g.record(
                "ls /nix/store/v5shc8nbgg7nkb3hmlm9a1w7glr54x8g-home-manager-mihomo-manager-cli",
            );
            g.record("free -h; swapon --show; cat /proc/meminfo | grep -iE \"Comm\"");
            g.record("mihomo-manager with to-overseas curl www.baidu.com");
            g.record("cargo test -p pawsh-core");
        }
        let engine = IntelliSenseEngine::new(store);
        let cfg = IntelliSenseConfig::default();

        // Partial `whoam` returns ONLY `whoami` (no scattered noise!).
        let partial = engine.complete("whoam", None, &cfg, false);
        assert_eq!(
            partial.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
            vec!["whoami"]
        );

        // Exact full `whoami` returns nothing so popup closes cleanly!
        assert_eq!(engine.complete("whoami", None, &cfg, false), []);

        // `ls a` must NOT match mid-hash `'a'` inside `/nix/store/...9a1w7...`.
        assert!(
            !engine
                .complete("ls a", None, &cfg, false)
                .iter()
                .any(|i| i.kind == CompletionKind::History)
        );

        // Full built-in commands & subcommands never suggest unrelated mid-word matches.
        assert!(
            !engine
                .complete("go", None, &cfg, false)
                .iter()
                .any(|i| i.label == "cargo")
        );
        assert!(
            !engine
                .complete("cp", None, &cfg, false)
                .iter()
                .any(|i| i.label == "scp")
        );
        assert!(
            !engine
                .complete("top", None, &cfg, false)
                .iter()
                .any(|i| i.label == "htop")
        );
        assert!(
            !engine
                .complete("sh", None, &cfg, false)
                .iter()
                .any(|i| i.label == "ssh")
        );
        assert!(
            !engine
                .complete("git log", None, &cfg, false)
                .iter()
                .any(|i| i.label == "reflog")
        );
        assert!(
            !engine
                .complete("docker run", None, &cfg, false)
                .iter()
                .any(|i| i.label == "prune")
        );

        // Multi-token word-boundary history still works.
        assert!(
            engine
                .complete("cargo test core", None, &cfg, false)
                .iter()
                .any(|i| i.label == "cargo test -p pawsh-core")
        );
    }

    #[test]
    fn spinner_and_pipe_fragments_never_dump_top_level_commands() {
        let store = Arc::new(RwLock::new(HistoryStore::new(100)));
        let engine = IntelliSenseEngine::new(store);
        let cfg = IntelliSenseConfig::default();

        for line in ["  |", "  | ", "  \\", "  -", "  /", "ls | ", "echo hi && "] {
            assert_eq!(
                engine.complete(line, None, &cfg, false),
                [],
                "expected no auto-triggered completions for {line:?}"
            );
        }
    }

    #[test]
    fn trailing_space_history_value_flags_subcommand_paths_and_flag_history_fallback() {
        let store = Arc::new(RwLock::new(HistoryStore::default()));
        {
            let mut g = store.write();
            g.record("git status");
            g.record("git-lfs pull");
            g.record("mytool --verbose --output out.json");
            g.record("echo 你好世界");
        }
        let engine = IntelliSenseEngine::new(store);
        let cfg = IntelliSenseConfig::default();

        // Trailing space `"git "` matches `"git status"`, NOT `"git-lfs pull"`.
        let git_space = engine.complete("git ", None, &cfg, false);
        assert!(git_space.iter().any(|i| i.label == "git status"));
        assert!(!git_space.iter().any(|i| i.label == "git-lfs pull"));

        // Value-taking flag `-f compose.yml` must NOT break nested subcommand completion.
        let compose = engine.complete("docker compose -f compose.yml u", None, &cfg, false);
        assert!(
            compose
                .iter()
                .any(|i| i.label == "up" && i.kind == CompletionKind::Subcommand)
        );

        // Case-insensitive command lookup works for Windows (`Git st`, `CD `).
        let cap_git = engine.complete("Git st", None, &cfg, false);
        assert!(cap_git.iter().any(|i| i.label == "status"));

        // Unknown command in flag position falls back to history (`mytool --ve`).
        let flag_hist = engine.complete("mytool --ve", None, &cfg, false);
        assert!(
            flag_hist
                .iter()
                .any(|i| i.kind == CompletionKind::History && i.label.contains("--verbose"))
        );

        // Unicode (Chinese) history matching works via indexed lowercased store.
        let unicode_hist = engine.complete("echo 你好", None, &cfg, false);
        assert!(
            unicode_hist
                .iter()
                .any(|i| i.kind == CompletionKind::History && i.label == "echo 你好世界")
        );

        // `git add ` suggests local files via `SubcommandSpec::expects_path`.
        let uniq = format!(
            "pawsh_sub_path_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(root.join("subdir")).unwrap();
        std::fs::write(root.join("main.rs"), b"fn main() {}").unwrap();
        let git_add = engine.complete_with_options("git add ", root.to_str(), true, &cfg, false);
        assert!(git_add.iter().any(|i| i.label == "main.rs"));
        assert!(git_add.iter().any(|i| i.label == "subdir/"));

        // Bare `..` guides directly to `../`.
        let cd_dots = engine.complete_with_options("cd ..", root.to_str(), true, &cfg, false);
        assert!(cd_dots.iter().any(|i| i.label == "../" && !i.append_space));
        let _ = std::fs::remove_dir_all(&root);

        // Chain-trigger helper returns true for dirs, parent commands, and parent subcommands only.
        let cmd_git = CompletionItem {
            label: "git".into(),
            insert_text: "git".into(),
            kind: CompletionKind::Command,
            detail: None,
            description: String::new(),
            score: 100,
            match_indices: vec![],
            append_space: true,
            replace_segment: false,
        };
        assert!(should_chain_after_accept("gi", &cmd_git));
        let sub_compose = CompletionItem {
            label: "compose".into(),
            insert_text: "compose".into(),
            kind: CompletionKind::Subcommand,
            detail: None,
            description: String::new(),
            score: 100,
            match_indices: vec![],
            append_space: true,
            replace_segment: false,
        };
        assert!(should_chain_after_accept("docker co", &sub_compose));
        let sub_checkout = CompletionItem {
            label: "checkout".into(),
            insert_text: "checkout".into(),
            kind: CompletionKind::Subcommand,
            detail: None,
            description: String::new(),
            score: 100,
            match_indices: vec![],
            append_space: true,
            replace_segment: false,
        };
        assert!(!should_chain_after_accept("git ch", &sub_checkout));
    }

    #[test]
    fn remote_paths_resolve_relative_absolute_tilde_dirs_only_hidden_and_chaining() {
        use pawsh_ssh::RemoteCompletionEntry;

        let make_entry = |name: &str, full_path: &str, is_dir: bool| RemoteCompletionEntry {
            name: name.to_string(),
            full_path: full_path.to_string(),
            is_dir,
            is_symlink: false,
            is_hidden: name.starts_with('.'),
            size: 0,
            permissions: if is_dir { 0o755 } else { 0o644 },
        };

        let engine = IntelliSenseEngine::default();
        let sid = SessionId::new();
        let cfg = IntelliSenseConfig::default();
        let ttl = cfg.remote_path_ttl();

        // Seed cached listings for `/srv/app`, `/etc`, and `~`
        engine.remote().seed_dir_entries(
            sid,
            "/srv/app",
            vec![
                make_entry("releases", "/srv/app/releases", true),
                make_entry("config.toml", "/srv/app/config.toml", false),
                make_entry(".env.prod", "/srv/app/.env.prod", false),
            ],
            ttl,
        );
        engine.remote().seed_dir_entries(
            sid,
            "/etc",
            vec![
                make_entry("nginx", "/etc/nginx", true),
                make_entry("hosts", "/etc/hosts", false),
            ],
            ttl,
        );
        engine.remote().seed_dir_entries(
            sid,
            "~",
            vec![
                make_entry("scripts", "/home/ops/scripts", true),
                make_entry("notes.md", "/home/ops/notes.md", false),
            ],
            ttl,
        );
        engine.remote().update_session_cwd(sid, "/srv/app");

        // 1. Relative path against tracked remote CWD (`cat ./`) hides dotfiles by default
        let rel = engine.complete_for_session("cat ./", Some(sid), None, false, &cfg, false);
        assert!(rel.iter().any(|i| {
            i.kind == CompletionKind::Path
                && i.label == "releases/"
                && i.insert_text == "./releases/"
                && !i.append_space
                && should_chain_after_accept("cat ./", i)
        }));
        assert!(rel.iter().any(|i| {
            i.kind == CompletionKind::Path
                && i.label == "config.toml"
                && i.insert_text == "./config.toml"
                && i.append_space
        }));
        assert!(!rel.iter().any(|i| i.label == ".env.prod"));

        // 2. Hidden dot-prefix matching (`cat ./.`) surfaces dotfiles
        let hidden = engine.complete_for_session("cat ./.", Some(sid), None, false, &cfg, false);
        assert!(hidden.iter().any(|i| {
            i.kind == CompletionKind::Path
                && i.label == ".env.prod"
                && i.insert_text == "./.env.prod"
        }));

        // 3. `cd ` enforces dirs_only (excludes files, includes directories with trailing `/`)
        let cd_items = engine.complete_for_session("cd ", Some(sid), None, false, &cfg, false);
        assert!(cd_items.iter().any(|i| {
            i.kind == CompletionKind::Path
                && i.label == "releases/"
                && !i.append_space
                && should_chain_after_accept("cd ", i)
        }));
        assert!(!cd_items.iter().any(|i| i.label == "config.toml"));

        // 4. Absolute POSIX path (`/etc/ng`) works even without CWD
        let abs = engine.complete_for_session("ls /etc/ng", Some(sid), None, false, &cfg, false);
        assert!(abs.iter().any(|i| {
            i.kind == CompletionKind::Path
                && i.label == "nginx/"
                && i.insert_text == "/etc/nginx/"
                && !i.append_space
        }));

        // 5. Home-relative path (`cd ~/sc` and `cd ~`)
        let tilde = engine.complete_for_session("cd ~/sc", Some(sid), None, false, &cfg, false);
        assert!(tilde.iter().any(|i| {
            i.kind == CompletionKind::Path
                && i.label == "scripts/"
                && i.insert_text == "~/scripts/"
                && !i.append_space
        }));
        let bare_tilde = engine.complete_for_session("ls ~", Some(sid), None, false, &cfg, false);
        assert!(bare_tilde.iter().any(|i| i.insert_text == "~/scripts/"));

        // 6. Disabling `enable_remote_paths` suppresses all remote path completions
        let disabled_cfg = IntelliSenseConfig {
            enable_remote_paths: false,
            ..cfg
        };
        let off =
            engine.complete_for_session("cat ./", Some(sid), None, false, &disabled_cfg, true);
        assert!(!off.iter().any(|i| i.kind == CompletionKind::Path));
    }

    #[test]
    fn remote_session_never_leaks_local_fs_even_with_session_id_and_matching_local_temp_cwd() {
        let uniq = format!(
            "pawsh_remote_engine_isolation_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(root.join("local_only_dir")).unwrap();
        std::fs::write(root.join("local_secret.txt"), b"secret").unwrap();

        let engine = IntelliSenseEngine::default();
        let sid = SessionId::new();
        let cfg = IntelliSenseConfig::default();

        // Local session sees the temp dir entries
        let local_items =
            engine.complete_for_session("cat ", Some(sid), root.to_str(), true, &cfg, false);
        assert!(local_items.iter().any(|i| i.label == "local_secret.txt"));

        // Remote session with the EXACT SAME `cwd` and `SessionId` must NEVER return local files
        let remote_items =
            engine.complete_for_session("cat ", Some(sid), root.to_str(), false, &cfg, true);
        assert!(!remote_items.iter().any(|i| i.kind == CompletionKind::Path));
        let remote_dot =
            engine.complete_for_session("cat ./", Some(sid), root.to_str(), false, &cfg, true);
        assert!(!remote_dot.iter().any(|i| i.kind == CompletionKind::Path));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remote_history_is_opt_in_isolated_per_session_and_deduplicated_with_local_history() {
        use pawsh_ssh::{RemoteHistoryEntry, RemoteShellKind};

        let local_store = Arc::new(RwLock::new(HistoryStore::default()));
        {
            let mut g = local_store.write();
            g.record("systemctl status nginx");
            g.record("local-only-tool --check");
        }
        let engine = IntelliSenseEngine::new(local_store);
        let host_a = SessionId::new();
        let host_b = SessionId::new();

        engine.remote().ingest_remote_history_entries(
            host_a,
            &[
                RemoteHistoryEntry {
                    command: "systemctl status nginx".to_string(),
                    timestamp: Some(1_700_000_500),
                    shell: RemoteShellKind::Zsh,
                },
                RemoteHistoryEntry {
                    command: "systemctl reload haproxy-edge".to_string(),
                    timestamp: Some(1_700_000_400),
                    shell: RemoteShellKind::Zsh,
                },
            ],
        );
        engine.remote().ingest_remote_history_entries(
            host_b,
            &[RemoteHistoryEntry {
                command: "systemctl restart postgres-db".to_string(),
                timestamp: Some(1_700_000_600),
                shell: RemoteShellKind::Bash,
            }],
        );

        // 1. Default config (`enable_remote_history = false`) NEVER surfaces remote history
        let default_cfg = IntelliSenseConfig::default();
        assert!(!default_cfg.enable_remote_history);
        let default_a = engine.complete_for_session(
            "systemctl ",
            Some(host_a),
            None,
            false,
            &default_cfg,
            false,
        );
        assert!(
            !default_a
                .iter()
                .any(|i| i.label == "systemctl reload haproxy-edge")
        );

        // 2. Opt-in `enable_remote_history = true` surfaces host A's history on host A ONLY,
        //    deduplicates `systemctl status nginx` (favoring SSH badge), and isolates from host B & local
        let opt_in_cfg = IntelliSenseConfig {
            enable_remote_history: true,
            ..default_cfg
        };
        let items_a = engine.complete_for_session(
            "systemctl ",
            Some(host_a),
            None,
            false,
            &opt_in_cfg,
            false,
        );
        assert!(items_a.iter().any(|i| {
            i.kind == CompletionKind::History
                && i.label == "systemctl reload haproxy-edge"
                && i.detail.as_deref() == Some("SSH")
        }));
        assert!(
            !items_a
                .iter()
                .any(|i| i.label == "systemctl restart postgres-db")
        );
        // Deduplication: `systemctl status nginx` appears ONCE (from SSH remote history)
        let nginx_matches: Vec<&CompletionItem> = items_a
            .iter()
            .filter(|i| i.label == "systemctl status nginx")
            .collect();
        assert_eq!(nginx_matches.len(), 1);
        assert_eq!(nginx_matches[0].detail.as_deref(), Some("SSH"));

        // Host B sees host B's history and NOT host A's
        let items_b = engine.complete_for_session(
            "systemctl ",
            Some(host_b),
            None,
            false,
            &opt_in_cfg,
            false,
        );
        assert!(
            items_b
                .iter()
                .any(|i| i.label == "systemctl restart postgres-db")
        );
        assert!(
            !items_b
                .iter()
                .any(|i| i.label == "systemctl reload haproxy-edge")
        );

        // Local session NEVER sees remote history from either host even when opt-in is enabled
        let items_local =
            engine.complete_for_session("systemctl ", Some(host_a), None, true, &opt_in_cfg, false);
        assert!(
            !items_local
                .iter()
                .any(|i| i.label == "systemctl reload haproxy-edge")
        );
        assert!(
            !items_local
                .iter()
                .any(|i| i.label == "systemctl restart postgres-db")
        );
    }
}
