//! High-performance terminal command tokenizer, zero-alloc fuzzy ranker, replacement
//! math, and unified IntelliSense completion engine.

use crate::history::{HistoryEntry, HistoryStore};
use crate::paths::PathProvider;
use crate::specs::{
    COMMAND_SPECS, FlagSpec, SubcommandSpec, lookup_command, resolve_subcommand_chain,
};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

/// Persisted configuration stored under `[plugins.settings."pawsh.intellisense"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntelliSenseConfig {
    pub enabled: bool,
    pub auto_trigger: bool,
    pub max_visible_items: usize,
    pub enable_specs: bool,
    pub enable_history: bool,
    pub enable_paths: bool,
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
            show_descriptions: true,
            min_prefix_chars: 1,
        }
    }
}

impl IntelliSenseConfig {
    pub const MIN_VISIBLE_ITEMS: usize = 4;
    pub const MAX_VISIBLE_ITEMS: usize = 16;

    pub fn clamped(mut self) -> Self {
        self.max_visible_items = self
            .max_visible_items
            .clamp(Self::MIN_VISIBLE_ITEMS, Self::MAX_VISIBLE_ITEMS);
        self.min_prefix_chars = self.min_prefix_chars.clamp(1, 4);
        self
    }

    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn to_toml_value(&self) -> toml::Value {
        toml::Value::try_from(self.clone().clamped())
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
        match self {
            Self::Command => "intellisense.kind.cmd",
            Self::Subcommand => "intellisense.kind.sub",
            Self::Flag => "intellisense.kind.flag",
            Self::History => "intellisense.kind.hist",
            Self::Path => "intellisense.kind.path",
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
    let trailing_space = line.chars().last().is_some_and(char::is_whitespace);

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
    }
}

#[derive(Clone, Debug)]
struct ScannedToken {
    start_byte: usize,
    end_byte: usize,
    unquoted: String,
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

    /// Ranks up to `limit` shell history entries combining fuzzy quality with frequency & recency.
    pub fn rank_history_entries(
        &self,
        query: &str,
        entries: &[HistoryEntry],
        latest_seq: u64,
        limit: usize,
    ) -> Vec<(usize, i32)> {
        if limit == 0 || entries.is_empty() {
            return Vec::new();
        }
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let mut scored: Vec<(i32, usize)> = Vec::with_capacity(entries.len().min(512));

        for (idx, entry) in entries.iter().enumerate() {
            if let Some(base) = self.score_fast(q_bytes, query, &entry.command) {
                let freq_bonus = ((entry.frequency.min(64) as f32).ln_1p() * 14.0) as i32;
                let age = latest_seq.saturating_sub(entry.last_used_seq);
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
                scored.push((base + freq_bonus + recency_bonus, idx));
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

    // General zero-alloc single-pass boundary-aware subsequence matcher.
    let mut qi = 0usize;
    let mut score = 0i32;
    let mut consecutive = 0i32;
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

        // Start-of-string / word-boundary / camelCase bonuses
        if ci == 0 {
            char_score += 36;
        } else {
            let prev = cand[ci - 1];
            if is_boundary_byte(prev) {
                char_score += 26;
            } else if prev.is_ascii_lowercase() && cb.is_ascii_uppercase() {
                char_score += 22;
            }
        }

        // Consecutive match streak vs gap penalty
        if let Some(prev_pos) = prev_match_pos {
            if ci == prev_pos + 1 {
                consecutive += 1;
                char_score += 16 + (consecutive.min(6) * 4);
            } else {
                consecutive = 0;
                let gap = (ci - prev_pos - 1).min(24) as i32;
                char_score -= gap * 2;
            }
        } else {
            // Leading distance penalty
            char_score -= (ci.min(24) as i32) * 2;
        }

        score += char_score;
        prev_match_pos = Some(ci);
        qi += 1;
        if qi == qlen {
            // Favor shorter candidates among equal-quality fuzzy matches
            score -= (clen.saturating_sub(qlen).min(80)) as i32;
            return Some(score);
        }
    }

    None
}

fn collect_match_indices_ascii(query_raw: &[u8], cand: &[u8], out: &mut Vec<usize>) {
    let qlen = query_raw.len();
    if qlen == 0 || qlen > cand.len() {
        return;
    }
    // Prefix fast path
    let mut is_prefix = true;
    for i in 0..qlen {
        if !cand[i].eq_ignore_ascii_case(&query_raw[i]) {
            is_prefix = false;
            break;
        }
    }
    if is_prefix {
        out.extend(0..qlen);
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

fn score_unicode(query_raw: &str, candidate: &str) -> Option<i32> {
    let q_lower: Vec<char> = query_raw.chars().flat_map(char::to_lowercase).collect();
    if q_lower.is_empty() {
        return Some(0);
    }
    let mut qi = 0usize;
    let mut score = 0i32;
    let mut prev_pos: Option<usize> = None;
    let mut prev_char: Option<char> = None;
    let mut total_chars = 0usize;

    for (ci, ch) in candidate.chars().enumerate() {
        total_chars = ci + 1;
        if qi < q_lower.len() && ch.to_lowercase().next() == Some(q_lower[qi]) {
            let mut cs = 12;
            if ci == 0 {
                cs += 36;
            } else if prev_char.is_some_and(|p| matches!(p, ' ' | '-' | '_' | '/' | '\\' | '.')) {
                cs += 26;
            }
            if let Some(pp) = prev_pos {
                if ci == pp + 1 {
                    cs += 18;
                } else {
                    cs -= ((ci - pp - 1).min(24) as i32) * 2;
                }
            }
            score += cs;
            prev_pos = Some(ci);
            qi += 1;
        }
        prev_char = Some(ch);
    }

    if qi == q_lower.len() {
        score -= total_chars.saturating_sub(q_lower.len()).min(80) as i32;
        Some(score)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Unified Completion Engine
// ---------------------------------------------------------------------------

/// Coordinates built-in CLI specs, shell history, and local filesystem paths into ranked
/// [`CompletionItem`] lists.
pub struct IntelliSenseEngine {
    history: Arc<RwLock<HistoryStore>>,
    paths: Mutex<PathProvider>,
    matcher: FuzzyMatcher,
}

impl Default for IntelliSenseEngine {
    fn default() -> Self {
        Self::new(Arc::new(RwLock::new(HistoryStore::default())))
    }
}

impl IntelliSenseEngine {
    pub fn new(history: Arc<RwLock<HistoryStore>>) -> Self {
        Self {
            history,
            paths: Mutex::new(PathProvider::new()),
            matcher: FuzzyMatcher,
        }
    }

    #[inline]
    pub fn history(&self) -> &Arc<RwLock<HistoryStore>> {
        &self.history
    }

    #[inline]
    pub fn matcher(&self) -> &FuzzyMatcher {
        &self.matcher
    }

    pub fn clear_path_cache(&self) {
        self.paths.lock().clear_cache();
    }

    /// Generates up to `config.max_visible_items` ranked completions for `line_before_cursor`.
    pub fn complete(
        &self,
        line_before_cursor: &str,
        cwd: Option<&str>,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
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
        let limit = config.max_visible_items.clamp(
            IntelliSenseConfig::MIN_VISIBLE_ITEMS,
            IntelliSenseConfig::MAX_VISIBLE_ITEMS,
        );

        // Enforce min_prefix_chars for auto-trigger on the first command token (never block
        // subcommands/flags after a space or explicit path prefixes!).
        if !manual_trigger
            && ctx.command_name.is_none()
            && !ctx.trailing_space
            && ctx.token_unquoted.chars().count() < config.min_prefix_chars
            && !PathProvider::should_suggest_paths(&ctx.token_unquoted, false)
        {
            return Vec::new();
        }

        let mut items: Vec<CompletionItem> = Vec::with_capacity(limit * 4);
        let mut seen_labels: HashSet<String> = HashSet::with_capacity(limit * 4);

        let token_query = ctx.token_unquoted.as_str();
        let token_lower = token_query.to_ascii_lowercase();
        let token_lower_bytes = token_lower.as_bytes();

        match ctx.command_name.as_deref() {
            None => {
                // Command position (first token of active simple command segment)
                if config.enable_specs && !PathProvider::should_suggest_paths(token_query, false) {
                    self.collect_top_level_commands(
                        token_query,
                        token_lower_bytes,
                        &mut seen_labels,
                        &mut items,
                    );
                }
                if config.enable_paths && PathProvider::should_suggest_paths(token_query, false) {
                    self.collect_path_completions(
                        token_query,
                        cwd,
                        limit,
                        &mut seen_labels,
                        &mut items,
                    );
                }
                if config.enable_history {
                    self.collect_history_completions(
                        ctx.segment_raw.trim_start(),
                        limit,
                        &mut seen_labels,
                        &mut items,
                    );
                }
            }
            Some(cmd_name) => {
                let spec = if config.enable_specs {
                    lookup_command(cmd_name)
                } else {
                    None
                };

                if let Some(cmd_spec) = spec {
                    let (matched_sub, active_subs, active_flags) =
                        resolve_subcommand_chain(cmd_spec, &ctx.prev_args);

                    // 1. Subcommands (when not explicitly typing a `-flag`)
                    if !ctx.in_flag_position && !active_subs.is_empty() {
                        self.collect_subcommands(
                            active_subs,
                            token_query,
                            token_lower_bytes,
                            &mut seen_labels,
                            &mut items,
                        );
                    }

                    // 2. Flags (always when typing `-`, or on trailing space / manual trigger when no subcommands remain)
                    let show_flags = ctx.in_flag_position
                        || active_subs.is_empty()
                        || (manual_trigger && ctx.trailing_space);
                    if show_flags {
                        // Prefer subcommand-specific flags first, then global command flags.
                        self.collect_flags(
                            active_flags,
                            &ctx.prev_args,
                            token_query,
                            token_lower_bytes,
                            40,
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
                                &mut seen_labels,
                                &mut items,
                            );
                        }
                    }

                    // 3. Path completions when token looks like a path OR command expects paths
                    let expect_path =
                        cmd_spec.expects_path || prev_flag_expects_path(&ctx.prev_args);
                    if config.enable_paths
                        && PathProvider::should_suggest_paths(token_query, expect_path)
                    {
                        self.collect_path_completions(
                            token_query,
                            cwd,
                            limit,
                            &mut seen_labels,
                            &mut items,
                        );
                    }
                } else if config.enable_paths
                    && PathProvider::should_suggest_paths(
                        token_query,
                        ctx.trailing_space || prev_flag_expects_path(&ctx.prev_args),
                    )
                {
                    self.collect_path_completions(
                        token_query,
                        cwd,
                        limit,
                        &mut seen_labels,
                        &mut items,
                    );
                }

                // 4. Contextual full-line history matches starting with / matching active segment
                if config.enable_history && !ctx.in_flag_position {
                    self.collect_history_completions(
                        ctx.segment_raw.trim_start(),
                        limit,
                        &mut seen_labels,
                        &mut items,
                    );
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
            let match_q = if item.replace_segment {
                seg_query
            } else if item.kind == CompletionKind::Path {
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

        items
    }

    fn collect_top_level_commands(
        &self,
        query: &str,
        query_lower: &[u8],
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        for spec in COMMAND_SPECS {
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
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        for (order_idx, sub) in subcommands.iter().enumerate() {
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
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        for flag in flags {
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

    fn collect_history_completions(
        &self,
        segment_query: &str,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        if segment_query.is_empty() {
            return;
        }
        let guard = self.history.read();
        if guard.is_empty() {
            return;
        }
        let ranked = self.matcher.rank_history_entries(
            segment_query,
            guard.entries(),
            guard.latest_seq(),
            limit.saturating_mul(2),
        );
        for (idx, score) in ranked {
            let entry = &guard.entries()[idx];
            // Don't suggest the exact command already typed completely.
            if entry.command == segment_query {
                continue;
            }
            if !seen.insert(entry.command.clone()) {
                continue;
            }
            let detail = if entry.frequency > 1 {
                Some(format!("×{}", entry.frequency))
            } else {
                None
            };
            out.push(CompletionItem {
                label: entry.command.clone(),
                insert_text: entry.command.clone(),
                kind: CompletionKind::History,
                detail,
                description: String::new(),
                score: score + 35,
                match_indices: Vec::new(),
                append_space: false,
                replace_segment: true,
            });
        }
    }

    fn collect_path_completions(
        &self,
        token: &str,
        cwd: Option<&str>,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let (query_seg, candidates) = self.paths.lock().candidates(token, cwd);
        if candidates.is_empty() {
            return;
        }
        let query_lower = query_seg.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let mut scored: Vec<(i32, usize)> = Vec::with_capacity(candidates.len());

        for (idx, cand) in candidates.iter().enumerate() {
            if let Some(base) = self
                .matcher
                .score_fast(q_bytes, &query_seg, &cand.match_text)
            {
                let dir_bonus = if cand.is_dir { 12 } else { 0 };
                scored.push((base + 55 + dir_bonus, idx));
            }
        }
        partial_top_k(&mut scored, limit.saturating_mul(2));

        for (score, idx) in scored {
            let cand = &candidates[idx];
            if !seen.insert(cand.insert_text.clone()) {
                continue;
            }
            out.push(CompletionItem {
                label: cand.display_name.clone(),
                insert_text: cand.insert_text.clone(),
                kind: CompletionKind::Path,
                detail: None,
                description: if cand.is_dir {
                    "Directory".to_string()
                } else {
                    "File".to_string()
                },
                score,
                match_indices: Vec::new(),
                // Directories do NOT append a trailing space so the user can keep descending.
                append_space: !cand.is_dir,
                replace_segment: false,
            });
        }
    }
}

fn prev_flag_expects_path(prev_args: &[String]) -> bool {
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
}
