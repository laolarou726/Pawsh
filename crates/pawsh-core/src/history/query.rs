//! Fish-style ghost text autosuggestion ranker and Ctrl+R fuzzy search engine.
//!
//! All query operations are pure, CPU-only functions over in-memory [`HistoryRecord`] slices
//! (zero disk I/O, zero blocking on the GPUI thread).

use crate::history::HistoryRecord;
use rustc_hash::FxHashMap;
use std::ops::Range;

const MS_PER_HOUR: f64 = 3_600_000.0;
const MS_PER_DAY: i64 = 86_400_000;

/// Context describing the active terminal prompt when computing a fish-style ghost suggestion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhostTextContext<'a> {
    /// Text already typed on the active prompt before the cursor.
    pub prompt_input: &'a str,
    /// `true` ONLY when the terminal cursor is at the very end of the active prompt line.
    pub cursor_at_end: bool,
    /// `true` when the terminal is inside an alternate-screen TUI app (`vim`, `less`, `htop`).
    pub in_alt_screen: bool,
    /// Active working directory of the pane, if known.
    pub cwd: Option<&'a str>,
    /// Active host / session target identifier of the pane, if known.
    pub host: Option<&'a str>,
    /// Current Unix timestamp in milliseconds (used for recency decay).
    pub now_ms: i64,
}

/// Ranked inline ghost suggestion computed for the active prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhostSuggestion {
    /// Complete suggested command line.
    pub full_command: String,
    /// Remaining suffix after `prompt_input` to render dimmed after the cursor.
    pub suffix: String,
    /// ID of the highest-scoring history record backing this suggestion.
    pub record_id: u64,
    /// `true` when matched in the active pane's `cwd`.
    pub matched_cwd: bool,
}

struct GhostAgg<'a> {
    command: &'a str,
    latest_id: u64,
    latest_ts: i64,
    total_runs: u32,
    cwd_runs: u32,
    host_runs: u32,
    cwd_latest_ts: i64,
    host_latest_ts: i64,
    has_verified_zero: bool,
}

/// Computes the best fish-style inline ghost text suggestion for `ctx`.
///
/// Ranking order:
/// 1. **Exact prefix match** (`record.command.starts_with(prompt_input)` with non-empty suffix,
///    single-line, never active in alt-screen or when cursor is not at EOL).
/// 2. **Skipping failed commands** (`exit_code != Some(0)` whenever exit code is known).
/// 3. **CWD boost** (strong boost for commands previously executed in the exact current `cwd`,
///    moderate boost for same `host`).
/// 4. **Frecency** (logarithmic frequency weight + exponential recency decay).
#[must_use]
pub fn compute_ghost_suggestion(
    records: &[HistoryRecord],
    ctx: &GhostTextContext<'_>,
) -> Option<GhostSuggestion> {
    if ctx.in_alt_screen || !ctx.cursor_at_end {
        return None;
    }
    let prefix = ctx.prompt_input;
    if prefix.is_empty()
        || prefix.trim().is_empty()
        || prefix.starts_with(' ')
        || prefix.contains('\n')
        || prefix.contains('\r')
    {
        return None;
    }

    let active_cwd = ctx.cwd.map(normalize_path_cmp).filter(|s| !s.is_empty());
    let active_host = ctx.host.map(str::trim).filter(|s| !s.is_empty());

    let mut by_cmd: FxHashMap<&str, GhostAgg<'_>> = FxHashMap::default();

    for rec in records {
        // Strictly skip failed commands when exit code is known (`exit_code != Some(0)`).
        if rec.is_failed() {
            continue;
        }
        let cmd = rec.command.as_str();
        if cmd.len() <= prefix.len()
            || !cmd.starts_with(prefix)
            || cmd.contains('\n')
            || cmd.contains('\r')
        {
            continue;
        }

        let cwd_match = active_cwd
            .as_deref()
            .is_some_and(|cur| !rec.cwd.is_empty() && normalize_path_cmp(&rec.cwd) == cur);
        let host_match =
            active_host.is_some_and(|h| !rec.host.is_empty() && rec.host.eq_ignore_ascii_case(h));

        let entry = by_cmd.entry(cmd).or_insert_with(|| GhostAgg {
            command: cmd,
            latest_id: rec.id,
            latest_ts: rec.timestamp_ms,
            total_runs: 0,
            cwd_runs: 0,
            host_runs: 0,
            cwd_latest_ts: i64::MIN,
            host_latest_ts: i64::MIN,
            has_verified_zero: false,
        });

        entry.total_runs = entry.total_runs.saturating_add(1);
        if rec.timestamp_ms > entry.latest_ts
            || (rec.timestamp_ms == entry.latest_ts && rec.id > entry.latest_id)
        {
            entry.latest_ts = rec.timestamp_ms;
            entry.latest_id = rec.id;
        }
        if cwd_match {
            entry.cwd_runs = entry.cwd_runs.saturating_add(1);
            entry.cwd_latest_ts = entry.cwd_latest_ts.max(rec.timestamp_ms);
        }
        if host_match {
            entry.host_runs = entry.host_runs.saturating_add(1);
            entry.host_latest_ts = entry.host_latest_ts.max(rec.timestamp_ms);
        }
        if rec.is_success() {
            entry.has_verified_zero = true;
        }
    }

    let mut best: Option<(f64, i64, u64, GhostSuggestion)> = None;

    for agg in by_cmd.into_values() {
        let suffix = &agg.command[prefix.len()..];
        if suffix.is_empty() {
            continue;
        }

        let matched_cwd = agg.cwd_runs > 0;
        let matched_host = agg.host_runs > 0;

        // Exponential recency decay with a 72-hour half-life (bounded cleanly for future/past clocks).
        let age_hours = (ctx.now_ms.saturating_sub(agg.latest_ts).max(0) as f64) / MS_PER_HOUR;
        let recency_score = 100.0 / (1.0 + age_hours / 72.0);
        let freq_score = f64::from(agg.total_runs).ln_1p() * 28.0;
        let mut score = recency_score + freq_score;

        // Strong CWD tier boost so same-directory commands consistently outrank generic commands.
        if matched_cwd {
            let cwd_age_h =
                (ctx.now_ms.saturating_sub(agg.cwd_latest_ts).max(0) as f64) / MS_PER_HOUR;
            let cwd_recency = 80.0 / (1.0 + cwd_age_h / 72.0);
            let cwd_freq = f64::from(agg.cwd_runs).ln_1p() * 24.0;
            score += 400.0 + cwd_recency + cwd_freq;
        } else if matched_host {
            let host_age_h =
                (ctx.now_ms.saturating_sub(agg.host_latest_ts).max(0) as f64) / MS_PER_HOUR;
            let host_recency = 30.0 / (1.0 + host_age_h / 72.0);
            score += 120.0 + host_recency;
        }

        if agg.has_verified_zero {
            score += 10.0;
        }

        let replace = match &best {
            None => true,
            Some((best_score, best_ts, best_id, _)) => {
                score > *best_score
                    || ((score - *best_score).abs() < 1e-6
                        && (agg.latest_ts, agg.latest_id) > (*best_ts, *best_id))
            }
        };

        if replace {
            best = Some((
                score,
                agg.latest_ts,
                agg.latest_id,
                GhostSuggestion {
                    full_command: agg.command.to_string(),
                    suffix: suffix.to_string(),
                    record_id: agg.latest_id,
                    matched_cwd,
                },
            ));
        }
    }

    best.map(|(_, _, _, s)| s)
}

/// Returns the next word chunk to accept from a ghost-text suffix on `Alt+Right`.
///
/// Consumes any leading whitespace plus the following word token (stopping before the next
/// whitespace separator or path/punctuation boundary when a token is pure punctuation), matching
/// standard Fish / zsh-autosuggestions `forward-word` behavior safely on UTF-8 boundaries.
#[must_use]
pub fn next_ghost_word(suffix: &str) -> &str {
    if suffix.is_empty() {
        return "";
    }
    let mut iter = suffix.char_indices().peekable();

    // 1. Consume leading whitespace so `Alt+Right` advances cleanly into the next argument.
    while let Some(&(_, ch)) = iter.peek() {
        if ch.is_whitespace() {
            let _ = iter.next();
        } else {
            break;
        }
    }

    // 2. Consume the next non-whitespace word (stopping on whitespace; for path segments `/`,
    //    consume through the delimiter so typing paths word-by-word feels crisp).
    while let Some(&(idx, ch)) = iter.peek() {
        if ch.is_whitespace() {
            return &suffix[..idx];
        }
        let _ = iter.next();
        if matches!(ch, '/' | '\\') && iter.peek().is_some() {
            let next_idx = iter.peek().map_or(suffix.len(), |&(i, _)| i);
            return &suffix[..next_idx];
        }
    }

    suffix
}

/// Date range filter available in the Ctrl+R fuzzy search overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HistoryDateFilter {
    #[default]
    All,
    Today,
    Last7Days,
    Last30Days,
}

impl HistoryDateFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Today, Self::Last7Days, Self::Last30Days];

    /// Cycles to the next date filter chip (`All -> Today -> Last 7 days -> Last 30 days -> All`).
    #[inline]
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::All => Self::Today,
            Self::Today => Self::Last7Days,
            Self::Last7Days => Self::Last30Days,
            Self::Last30Days => Self::All,
        }
    }

    /// Returns the inclusive minimum Unix epoch millisecond threshold for `self` relative to
    /// `now_ms`, or `None` for [`Self::All`].
    #[must_use]
    pub const fn min_timestamp_ms(self, now_ms: i64) -> Option<i64> {
        match self {
            Self::All => None,
            // UTC start-of-day (midnight) so "Today" matches commands executed today.
            Self::Today => Some(now_ms.saturating_sub(now_ms.rem_euclid(MS_PER_DAY))),
            Self::Last7Days => Some(now_ms.saturating_sub(7 * MS_PER_DAY)),
            Self::Last30Days => Some(now_ms.saturating_sub(30 * MS_PER_DAY)),
        }
    }
}

/// Active filter predicates applied by [`search_history`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    /// Restrict results to commands executed in this exact directory ("This directory").
    pub cwd: Option<String>,
    /// Restrict results to commands executed on this host/target ("This host").
    pub host: Option<String>,
    /// Restrict results to commands with known non-zero exit code (`exit_code != Some(0)`).
    pub failed_only: bool,
    /// Restrict results by execution date window.
    pub date: HistoryDateFilter,
    /// Reference timestamp in Unix epoch milliseconds for date window & recency tie-breaks.
    pub now_ms: i64,
}

/// Single ranked match returned by [`search_history`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryMatch {
    pub record: HistoryRecord,
    pub score: i32,
    /// Non-overlapping sorted UTF-8 byte ranges inside `record.command` to highlight in the UI.
    pub match_ranges: Vec<Range<usize>>,
}

/// Performs multi-token case-insensitive fuzzy search over `records` with all 4 filter modes
/// (directory, host, failed-only, date) and returns up to `limit` matches sorted by score + recency.
#[must_use]
pub fn search_history(
    records: &[HistoryRecord],
    query: &str,
    filter: &HistoryFilter,
    limit: usize,
) -> Vec<HistoryMatch> {
    if limit == 0 || records.is_empty() {
        return Vec::new();
    }

    let cwd_norm = filter
        .cwd
        .as_deref()
        .map(normalize_path_cmp)
        .filter(|s| !s.is_empty());
    let host_filter = filter
        .host
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let min_ts = filter.date.min_timestamp_ms(filter.now_ms);
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|t| !t.is_empty())
        .collect();

    let mut matched: Vec<HistoryMatch> = Vec::new();

    for rec in records {
        if filter.failed_only && !rec.is_failed() {
            continue;
        }
        if let Some(min_t) = min_ts
            && rec.timestamp_ms < min_t
        {
            continue;
        }
        if let Some(ref target_cwd) = cwd_norm
            && (rec.cwd.is_empty() || normalize_path_cmp(&rec.cwd) != *target_cwd)
        {
            continue;
        }
        if let Some(target_host) = host_filter
            && (rec.host.is_empty() || !rec.host.eq_ignore_ascii_case(target_host))
        {
            continue;
        }

        if tokens.is_empty() {
            matched.push(HistoryMatch {
                record: rec.clone(),
                score: 0,
                match_ranges: Vec::new(),
            });
            continue;
        }

        let Some((score, ranges)) = fuzzy_match_tokens(&rec.command, &tokens) else {
            continue;
        };
        matched.push(HistoryMatch {
            record: rec.clone(),
            score,
            match_ranges: ranges,
        });
    }

    matched.sort_unstable_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.record.timestamp_ms.cmp(&a.record.timestamp_ms))
            .then_with(|| b.record.id.cmp(&a.record.id))
    });
    matched.truncate(limit);
    matched
}

/// UTF-8-safe case-insensitive multi-token fuzzy matcher returning `(score, merged_byte_ranges)`.
///
/// Every token in `tokens_lower` must match either as a contiguous substring (highest score) or
/// ordered subsequence inside `haystack`. Byte ranges always align cleanly to valid UTF-8 char
/// boundaries in `haystack` (even when `char::to_lowercase()` expands length).
fn fuzzy_match_tokens(haystack: &str, tokens_lower: &[String]) -> Option<(i32, Vec<Range<usize>>)> {
    if haystack.is_empty() || tokens_lower.is_empty() {
        return None;
    }

    // Build parallel `(folded_char, original_byte_start, original_byte_end)` table so multi-byte
    // and CJK characters map back to exact UTF-8 byte ranges in `haystack`.
    let mut chars_map: Vec<(char, usize, usize)> = Vec::with_capacity(haystack.len());
    for (byte_idx, ch) in haystack.char_indices() {
        let byte_end = byte_idx + ch.len_utf8();
        for lower_ch in ch.to_lowercase() {
            chars_map.push((lower_ch, byte_idx, byte_end));
        }
    }

    let mut total_score = 0i32;
    let mut ranges: Vec<Range<usize>> = Vec::new();

    for token in tokens_lower {
        let needle: Vec<char> = token.chars().collect();
        if needle.is_empty() {
            continue;
        }
        let (tok_score, tok_ranges) = match_single_token(&chars_map, &needle)?;
        total_score = total_score.saturating_add(tok_score);
        ranges.extend(tok_ranges);
    }

    // Slight preference for concise commands when match quality is otherwise tied.
    let len_penalty = i32::try_from(haystack.chars().count().min(200)).unwrap_or(200) / 8;
    total_score = total_score.saturating_sub(len_penalty);

    let merged = merge_ranges(ranges);
    Some((total_score, merged))
}

fn match_single_token(
    hay: &[(char, usize, usize)],
    needle: &[char],
) -> Option<(i32, Vec<Range<usize>>)> {
    let h_len = hay.len();
    let n_len = needle.len();
    if n_len == 0 || n_len > h_len {
        return None;
    }

    // 1. Fast path: best contiguous substring match (preferring start-of-string / word boundaries).
    let mut best_sub: Option<(i32, usize)> = None;
    for start in 0..=(h_len - n_len) {
        if hay[start..start + n_len]
            .iter()
            .zip(needle.iter())
            .all(|(&(hc, _, _), &nc)| hc == nc)
        {
            let mut score = 200;
            if start == 0 {
                score += 80;
            } else if is_word_boundary(hay[start - 1].0) {
                score += 45;
            }
            if start + n_len == h_len || is_word_boundary(hay[start + n_len].0) {
                score += 20;
            }
            if best_sub.is_none_or(|(best_s, _)| score > best_s) {
                best_sub = Some((score, start));
            }
        }
    }
    if let Some((score, start)) = best_sub {
        let byte_start = hay[start].1;
        let byte_end = hay[start + n_len - 1].2;
        return Some((score, std::iter::once(byte_start..byte_end).collect()));
    }

    // 2. Fallback: ordered fuzzy subsequence match with boundary & adjacency bonuses.
    let mut matched_indices: Vec<usize> = Vec::with_capacity(n_len);
    let mut h_idx = 0usize;
    for &nc in needle {
        let mut found = None;
        while h_idx < h_len {
            if hay[h_idx].0 == nc {
                found = Some(h_idx);
                h_idx += 1;
                break;
            }
            h_idx += 1;
        }
        matched_indices.push(found?);
    }

    let mut score = 60i32;
    for (pos, &idx) in matched_indices.iter().enumerate() {
        if idx == 0 {
            score += 25;
        } else if is_word_boundary(hay[idx - 1].0) {
            score += 18;
        }
        if pos > 0 {
            let prev = matched_indices[pos - 1];
            if idx == prev + 1 {
                score += 14;
            } else {
                let gap = i32::try_from((idx - prev - 1).min(30)).unwrap_or(30);
                score -= gap;
            }
        }
    }

    let ranges = matched_indices
        .into_iter()
        .map(|i| hay[i].1..hay[i].2)
        .collect();
    Some((score, ranges))
}

#[inline]
const fn is_word_boundary(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t' | '/' | '\\' | '-' | '_' | '.' | ':' | '=' | '|' | '&' | ';'
    )
}

fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    if ranges.len() <= 1 {
        return ranges;
    }
    ranges.sort_unstable_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if r.start >= r.end {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && r.start <= last.end
        {
            if r.end > last.end {
                last.end = r.end;
            }
            continue;
        }
        merged.push(r);
    }
    merged
}

/// Normalizes directory paths for cross-platform equality checks (trims trailing `/` or `\`
/// except for filesystem roots).
fn normalize_path_cmp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= 1 {
        return trimmed.to_string();
    }
    let stripped = trimmed.trim_end_matches(['/', '\\']);
    if stripped.is_empty() {
        trimmed[..1].to_string()
    } else if stripped.len() == 2 && stripped.as_bytes()[1] == b':' {
        // Keep `C:/` consistent with `C:` root comparison.
        stripped.to_ascii_lowercase()
    } else {
        stripped.to_string()
    }
}

/// Formats a compact English relative age label (e.g. `"just now"`, `"5m ago"`, `"2h ago"`, `"3d ago"`).
#[must_use]
pub fn format_relative_time_en(timestamp_ms: i64, now_ms: i64) -> String {
    let diff_secs = now_ms.saturating_sub(timestamp_ms).max(0) / 1_000;
    if diff_secs < 45 {
        "just now".to_string()
    } else if diff_secs < 3_600 {
        format!("{}m ago", (diff_secs / 60).max(1))
    } else if diff_secs < 86_400 {
        format!("{}h ago", diff_secs / 3_600)
    } else if diff_secs < 86_400 * 30 {
        format!("{}d ago", diff_secs / 86_400)
    } else {
        format!("{}mo ago", (diff_secs / (86_400 * 30)).max(1))
    }
}

/// Formats a compact Simplified Chinese relative age label (e.g. `"刚刚"`, `"5 分钟前"`, `"2 小时前"`).
#[must_use]
pub fn format_relative_time_zh_cn(timestamp_ms: i64, now_ms: i64) -> String {
    let diff_secs = now_ms.saturating_sub(timestamp_ms).max(0) / 1_000;
    if diff_secs < 45 {
        "刚刚".to_string()
    } else if diff_secs < 3_600 {
        format!("{} 分钟前", (diff_secs / 60).max(1))
    } else if diff_secs < 86_400 {
        format!("{} 小时前", diff_secs / 3_600)
    } else if diff_secs < 86_400 * 30 {
        format!("{} 天前", diff_secs / 86_400)
    } else {
        format!("{} 个月前", (diff_secs / (86_400 * 30)).max(1))
    }
}
