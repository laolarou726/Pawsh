//! Quick Select / Hints viewport scanner supporting URLs, IPv4/IPv6 addresses,
//! local file paths, git SHAs, UUIDs, and custom regexes, paired with deterministic
//! prefix-free 1–2 letter home-row hint label assignment (`a..z`, `aa..`).

use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::OnceLock;

use pawsh_core::{TerminalRow, TerminalSnapshot};
use regex::Regex;

use super::hyperlinks::{LinkTarget, RowTextMap, scan_row_links};

/// Default home-row-prioritized hint label alphabet (`a..z`).
pub const DEFAULT_HINT_ALPHABET: &str = "asdfghjklqwertyuiopzxcvbnm";

/// Default maximum number of hints returned per viewport scan.
pub const DEFAULT_MAX_HINTS: usize = 256;

/// Category of a quick-select [`HintMatch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HintCategory {
    Url,
    Ipv4,
    Ipv6,
    FilePath,
    GitSha,
    Uuid,
    /// Custom user-defined regex index into [`HintScanConfig::custom_patterns`].
    Custom(usize),
}

impl HintCategory {
    /// Priority rank used when deduplicating overlapping matches (higher wins).
    #[inline]
    const fn priority(self) -> u8 {
        match self {
            Self::Custom(_) => 7,
            Self::Url => 6,
            Self::Uuid => 5,
            Self::FilePath => 4,
            Self::Ipv6 => 3,
            Self::Ipv4 => 2,
            Self::GitSha => 1,
        }
    }
}

/// Bitmask controlling which built-in hint categories are active during a scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HintCategories(u8);

impl HintCategories {
    pub const URL: Self = Self(1 << 0);
    pub const IPV4: Self = Self(1 << 1);
    pub const IPV6: Self = Self(1 << 2);
    pub const FILE_PATH: Self = Self(1 << 3);
    pub const GIT_SHA: Self = Self(1 << 4);
    pub const UUID: Self = Self(1 << 5);
    pub const ALL: Self = Self(0b0011_1111);
    pub const NONE: Self = Self(0);

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

impl Default for HintCategories {
    fn default() -> Self {
        Self::ALL
    }
}

/// Configuration for [`scan_viewport_hints`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HintScanConfig {
    pub categories: HintCategories,
    /// Additional user-configured regex patterns matched across each row.
    pub custom_patterns: Vec<String>,
    /// Ordered alphabet used for deterministic 1–2 letter hint labels.
    pub alphabet: String,
    /// Hard cap on the number of emitted hints (clamped to `alphabet.len().pow(2)`).
    pub max_hints: usize,
}

impl Default for HintScanConfig {
    fn default() -> Self {
        Self {
            categories: HintCategories::ALL,
            custom_patterns: Vec::new(),
            alphabet: DEFAULT_HINT_ALPHABET.to_string(),
            max_hints: DEFAULT_MAX_HINTS,
        }
    }
}

/// Single quick-select hint span on a viewport row with its assigned keyboard label.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HintMatch {
    pub label: String,
    pub category: HintCategory,
    pub row: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub text: String,
}

/// Outcome of feeding a typed key character into [`HintSession`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HintInputOutcome {
    /// Exact hint selected!
    Matched(HintMatch),
    /// Prefix narrowed the active candidate set to `remaining` hints.
    Narrowed(usize),
    /// Typed prefix matches no hint labels.
    NoMatch,
}

/// Interactive prefix-matching state machine for keyboard Quick Select / Hints mode.
#[derive(Clone, Debug)]
pub struct HintSession {
    hints: Vec<HintMatch>,
    typed: String,
}

impl HintSession {
    pub fn new(hints: Vec<HintMatch>) -> Self {
        Self {
            hints,
            typed: String::new(),
        }
    }

    #[inline]
    pub fn hints(&self) -> &[HintMatch] {
        &self.hints
    }

    #[inline]
    pub fn typed(&self) -> &str {
        &self.typed
    }

    /// Returns all hints whose label begins with the currently typed prefix.
    pub fn matching_hints(&self) -> Vec<&HintMatch> {
        self.hints
            .iter()
            .filter(|h| h.label.starts_with(self.typed.as_str()))
            .collect()
    }

    /// Appends `ch` (lowercased) to the typed hint label prefix and resolves exact matches.
    pub fn push_char(&mut self, ch: char) -> HintInputOutcome {
        let lower = ch.to_ascii_lowercase();
        self.typed.push(lower);
        if let Some(exact) = self.hints.iter().find(|h| h.label == self.typed) {
            return HintInputOutcome::Matched(exact.clone());
        }
        let count = self
            .hints
            .iter()
            .filter(|h| h.label.starts_with(self.typed.as_str()))
            .count();
        if count == 0 {
            self.typed.pop();
            HintInputOutcome::NoMatch
        } else {
            HintInputOutcome::Narrowed(count)
        }
    }

    /// Removes the last typed character from the active prefix.
    pub fn pop_char(&mut self) -> bool {
        self.typed.pop().is_some()
    }

    /// Clears the typed prefix back to empty.
    pub fn reset_input(&mut self) {
        self.typed.clear();
    }
}

/// Generates `count` deterministic, prefix-free 1–2 letter hint labels prioritized from `alphabet`.
///
/// - When `count <= alphabet.len()`, every hint receives a single-character home-row label.
/// - When `count > alphabet.len()`, the minimum number of trailing alphabet characters are reserved
///   as 2-letter prefixes so NO single-letter label is ever a prefix of any two-letter label,
///   allowing immediate zero-Enter selection on every keystroke.
pub fn generate_hint_labels(count: usize, alphabet: &str) -> Vec<String> {
    if count == 0 {
        return Vec::new();
    }

    let mut chars: Vec<char> = Vec::new();
    for ch in alphabet.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() && !chars.contains(&lower) {
            chars.push(lower);
        }
    }
    if chars.len() < 2 {
        chars = DEFAULT_HINT_ALPHABET.chars().collect();
    }

    let n = chars.len();
    let max_two_letter = n * n;
    let target = count.min(max_two_letter);

    if target <= n {
        return chars.into_iter().take(target).map(String::from).collect();
    }

    // Reserve the minimal `p` least-ergonomic characters as 2-letter prefixes so
    // `(n - p) + p * n >= target` and the prefix-free property holds strictly.
    let overflow = target - n;
    let prefix_count = overflow.div_ceil(n - 1).min(n);
    let single_count = n - prefix_count;

    let mut out = Vec::with_capacity(target);
    for &c in &chars[..single_count] {
        out.push(c.to_string());
    }
    'outer: for &p in &chars[single_count..] {
        for &second in &chars {
            let mut label = String::with_capacity(2);
            label.push(p);
            label.push(second);
            out.push(label);
            if out.len() >= target {
                break 'outer;
            }
        }
    }
    out
}

fn uuid_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b")
            .expect("valid uuid regex")
    })
}

fn ipv4_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b(?:\d{1,3}\.){3}\d{1,3}(?::\d{1,5}|/\d{1,2})?\b").expect("valid ipv4 regex")
    })
}

fn ipv6_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:\[[0-9A-Fa-f:]+\](?::\d{1,5})?|(?:[0-9A-Fa-f]{0,4}:){2,7}[0-9A-Fa-f]{0,4}(?:/\d{1,3})?)")
            .expect("valid ipv6 regex")
    })
}

fn git_sha_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b[0-9a-f]{7,40}\b").expect("valid git sha regex"))
}

struct RawCandidate {
    category: HintCategory,
    row: usize,
    start_col: usize,
    end_col: usize,
    text: String,
}

fn is_valid_ipv4_token(token: &str) -> bool {
    let addr_part = token.split_once(':').map_or_else(
        || token.split_once('/').map_or(token, |(a, _)| a),
        |(a, _)| a,
    );
    if addr_part.parse::<Ipv4Addr>().is_err() {
        return false;
    }
    if let Some((_, port_str)) = token.split_once(':') {
        return port_str.parse::<u16>().is_ok_and(|p| p > 0);
    }
    if let Some((_, cidr_str)) = token.split_once('/') {
        return cidr_str.parse::<u8>().is_ok_and(|c| c <= 32);
    }
    true
}

fn is_valid_ipv6_token(token: &str) -> bool {
    // Strip optional `[addr]:port` brackets or `/prefix`.
    let inner = if let Some(rest) = token.strip_prefix('[') {
        let Some((addr, after)) = rest.split_once(']') else {
            return false;
        };
        if !after.is_empty() {
            let Some(port) = after.strip_prefix(':') else {
                return false;
            };
            if !port.parse::<u16>().is_ok_and(|p| p > 0) {
                return false;
            }
        }
        addr
    } else if let Some((addr, cidr)) = token.split_once('/') {
        if !cidr.parse::<u8>().is_ok_and(|c| c <= 128) {
            return false;
        }
        addr
    } else {
        token
    };

    // Reject plain `HH:MM:SS` timestamps (no `::` and only 2 colons).
    if !inner.contains("::") && inner.bytes().filter(|&b| b == b':').count() < 7 {
        return false;
    }
    inner.parse::<Ipv6Addr>().is_ok()
}

fn is_valid_git_sha(token: &str) -> bool {
    let len = token.len();
    if !(7..=40).contains(&len) {
        return false;
    }
    let has_hex_letter = token.bytes().any(|b| matches!(b, b'a'..=b'f'));
    let has_digit = token.bytes().any(|b| b.is_ascii_digit());
    // Full 40-char SHA-1 or mixed hex-digit short/medium SHA avoids matching plain English words
    // like `deadbeef`? Wait: `deadbeef` is a valid hex token, while pure digits `12345678` are timestamps/IDs.
    // Require at least one `[a-f]` AND (length == 40 || at least one digit) to keep false positives near zero.
    len == 40 || (has_hex_letter && has_digit)
}

fn scan_row_candidates(
    row: &TerminalRow,
    row_idx: usize,
    config: &HintScanConfig,
    compiled_custom: &[Regex],
    out: &mut Vec<RawCandidate>,
) {
    let mut row_cands: Vec<RawCandidate> = Vec::new();

    // 1. Reuse the fast hyperlink scanner for OSC 8, URLs, and file paths.
    if config.categories.contains(HintCategories::URL)
        || config.categories.contains(HintCategories::FILE_PATH)
    {
        for link in scan_row_links(row, row_idx) {
            match link.target {
                LinkTarget::Osc8 { uri, .. } if config.categories.contains(HintCategories::URL) => {
                    row_cands.push(RawCandidate {
                        category: HintCategory::Url,
                        row: row_idx,
                        start_col: link.start_col,
                        end_col: link.end_col,
                        text: uri.to_string(),
                    });
                }
                LinkTarget::Url(url) if config.categories.contains(HintCategories::URL) => {
                    row_cands.push(RawCandidate {
                        category: HintCategory::Url,
                        row: row_idx,
                        start_col: link.start_col,
                        end_col: link.end_col,
                        text: url,
                    });
                }
                LinkTarget::FilePath { .. }
                    if config.categories.contains(HintCategories::FILE_PATH) =>
                {
                    row_cands.push(RawCandidate {
                        category: HintCategory::FilePath,
                        row: row_idx,
                        start_col: link.start_col,
                        end_col: link.end_col,
                        text: link.matched_text,
                    });
                }
                _ => {}
            }
        }
    }

    if row.last_visible_col.is_none() {
        out.extend(row_cands);
        return;
    }

    let text_map = RowTextMap::from_row(row);
    if text_map.text.is_empty() {
        out.extend(row_cands);
        return;
    }

    // 2. Custom user regexes (highest priority).
    for (idx, re) in compiled_custom.iter().enumerate() {
        for m in re.find_iter(&text_map.text) {
            if m.as_str().is_empty() {
                continue;
            }
            let (start_col, end_col) = text_map.byte_span_to_cols(m.start(), m.end());
            if start_col < end_col {
                row_cands.push(RawCandidate {
                    category: HintCategory::Custom(idx),
                    row: row_idx,
                    start_col,
                    end_col,
                    text: m.as_str().to_string(),
                });
            }
        }
    }

    // 3. UUIDs.
    if config.categories.contains(HintCategories::UUID)
        && memchr::memchr(b'-', text_map.text.as_bytes()).is_some()
    {
        for m in uuid_regex().find_iter(&text_map.text) {
            let (start_col, end_col) = text_map.byte_span_to_cols(m.start(), m.end());
            if start_col < end_col {
                row_cands.push(RawCandidate {
                    category: HintCategory::Uuid,
                    row: row_idx,
                    start_col,
                    end_col,
                    text: m.as_str().to_string(),
                });
            }
        }
    }

    // 4. IPv6 addresses.
    if config.categories.contains(HintCategories::IPV6)
        && memchr::memchr(b':', text_map.text.as_bytes()).is_some()
    {
        for m in ipv6_regex().find_iter(&text_map.text) {
            let s = m.as_str();
            if !is_valid_ipv6_token(s) {
                continue;
            }
            // Require word-like boundary around unbracketed IPv6 tokens.
            if !s.starts_with('[') && m.start() > 0 {
                let prev = text_map.text[..m.start()].chars().last().unwrap_or(' ');
                if prev.is_ascii_alphanumeric() || prev == '_' {
                    continue;
                }
            }
            let (start_col, end_col) = text_map.byte_span_to_cols(m.start(), m.end());
            if start_col < end_col {
                row_cands.push(RawCandidate {
                    category: HintCategory::Ipv6,
                    row: row_idx,
                    start_col,
                    end_col,
                    text: s.to_string(),
                });
            }
        }
    }

    // 5. IPv4 addresses.
    if config.categories.contains(HintCategories::IPV4)
        && memchr::memchr(b'.', text_map.text.as_bytes()).is_some()
    {
        for m in ipv4_regex().find_iter(&text_map.text) {
            let s = m.as_str();
            if !is_valid_ipv4_token(s) {
                continue;
            }
            let (start_col, end_col) = text_map.byte_span_to_cols(m.start(), m.end());
            if start_col < end_col {
                row_cands.push(RawCandidate {
                    category: HintCategory::Ipv4,
                    row: row_idx,
                    start_col,
                    end_col,
                    text: s.to_string(),
                });
            }
        }
    }

    // 6. Git SHAs.
    if config.categories.contains(HintCategories::GIT_SHA) {
        for m in git_sha_regex().find_iter(&text_map.text) {
            let s = m.as_str();
            if !is_valid_git_sha(s) {
                continue;
            }
            let (start_col, end_col) = text_map.byte_span_to_cols(m.start(), m.end());
            if start_col < end_col {
                row_cands.push(RawCandidate {
                    category: HintCategory::GitSha,
                    row: row_idx,
                    start_col,
                    end_col,
                    text: s.to_string(),
                });
            }
        }
    }

    // Resolve overlaps on this row: prefer higher category priority, then longer span, then earlier col.
    row_cands.sort_by(|a, b| {
        b.category
            .priority()
            .cmp(&a.category.priority())
            .then_with(|| (b.end_col - b.start_col).cmp(&(a.end_col - a.start_col)))
            .then_with(|| a.start_col.cmp(&b.start_col))
    });

    let mut accepted: Vec<RawCandidate> = Vec::with_capacity(row_cands.len());
    for cand in row_cands {
        let overlaps = accepted
            .iter()
            .any(|a| cand.start_col < a.end_col && cand.end_col > a.start_col);
        if !overlaps {
            accepted.push(cand);
        }
    }
    accepted.sort_by_key(|c| c.start_col);
    out.extend(accepted);
}

/// Scans `snapshot` for Quick Select hints and assigns deterministic 1–2 letter home-row labels.
///
/// Returns `Err(String)` if any pattern in `config.custom_patterns` is invalid regex syntax.
pub fn scan_viewport_hints(
    snapshot: &TerminalSnapshot,
    config: &HintScanConfig,
) -> Result<Vec<HintMatch>, String> {
    let mut compiled_custom = Vec::with_capacity(config.custom_patterns.len());
    for pattern in &config.custom_patterns {
        let re = Regex::new(pattern).map_err(|e| e.to_string())?;
        compiled_custom.push(re);
    }

    let mut raw_matches = Vec::new();
    for (row_idx, row) in snapshot.rows.iter().enumerate() {
        scan_row_candidates(row, row_idx, config, &compiled_custom, &mut raw_matches);
    }

    let cap = config.max_hints.min(raw_matches.len());
    raw_matches.truncate(cap);

    let labels = generate_hint_labels(raw_matches.len(), &config.alphabet);
    let hints = raw_matches
        .into_iter()
        .zip(labels)
        .map(|(cand, label)| HintMatch {
            label,
            category: cand.category,
            row: cand.row,
            start_col: cand.start_col,
            end_col: cand.end_col,
            text: cand.text,
        })
        .collect();
    Ok(hints)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::TerminalEngine;
    use pawsh_core::TerminalSize;
    use std::collections::HashSet;

    #[test]
    fn generates_deterministic_prefix_free_home_row_labels() {
        // Small set: single home-row letters
        let small = generate_hint_labels(5, DEFAULT_HINT_ALPHABET);
        assert_eq!(small, vec!["a", "s", "d", "f", "g"]);

        // Exact 26 letters: all single-char
        let exact = generate_hint_labels(26, DEFAULT_HINT_ALPHABET);
        assert_eq!(exact.len(), 26);
        assert!(exact.iter().all(|l| l.len() == 1));

        // 40 labels (>26): mix of 1-letter home-row + 2-letter, strictly prefix-free!
        let large = generate_hint_labels(40, DEFAULT_HINT_ALPHABET);
        assert_eq!(large.len(), 40);
        let unique: HashSet<&str> = large.iter().map(String::as_str).collect();
        assert_eq!(unique.len(), 40);
        for (i, a) in large.iter().enumerate() {
            assert!((1..=2).contains(&a.len()), "label length out of range: {a}");
            for (j, b) in large.iter().enumerate() {
                if i != j {
                    assert!(
                        !b.starts_with(a.as_str()),
                        "prefix conflict between {a:?} and {b:?}"
                    );
                }
            }
        }
        // Determinism check
        assert_eq!(large, generate_hint_labels(40, DEFAULT_HINT_ALPHABET));
    }

    #[test]
    fn scans_all_builtin_hint_categories_and_custom_regex() {
        let mut engine = TerminalEngine::new(TerminalSize::new(120, 10), 100);
        engine.process_bytes(
            concat!(
                "URL https://pawsh.dev/docs and IP 192.168.1.42:8080 (bad 999.0.0.1)\r\n",
                "IPv6 2001:db8::1 and [::1]:3000 not time 12:34:56\r\n",
                "File crates/pawsh-core/src/layout.rs:120:4\r\n",
                "Commit 9f8a1b2 and full 0123456789abcdef0123456789abcdef01234567 not 12345678\r\n",
                "UUID 550e8400-e29b-41d4-a716-446655440000 and ticket PAW-1234\r\n",
            )
            .as_bytes(),
        );

        let snap = engine.snapshot();
        let cfg = HintScanConfig {
            custom_patterns: vec![r"\bPAW-\d{4}\b".to_string()],
            ..HintScanConfig::default()
        };
        let hints = scan_viewport_hints(&snap, &cfg).expect("valid hint scan");

        let by_text = |needle: &str| hints.iter().find(|h| h.text == needle).cloned();

        assert_eq!(
            by_text("https://pawsh.dev/docs").map(|h| h.category),
            Some(HintCategory::Url)
        );
        assert_eq!(
            by_text("192.168.1.42:8080").map(|h| h.category),
            Some(HintCategory::Ipv4)
        );
        assert!(by_text("999.0.0.1").is_none());
        assert_eq!(
            by_text("2001:db8::1").map(|h| h.category),
            Some(HintCategory::Ipv6)
        );
        assert_eq!(
            by_text("[::1]:3000").map(|h| h.category),
            Some(HintCategory::Ipv6)
        );
        assert!(by_text("12:34:56").is_none());
        assert_eq!(
            by_text("crates/pawsh-core/src/layout.rs:120:4").map(|h| h.category),
            Some(HintCategory::FilePath)
        );
        assert_eq!(
            by_text("9f8a1b2").map(|h| h.category),
            Some(HintCategory::GitSha)
        );
        assert_eq!(
            by_text("0123456789abcdef0123456789abcdef01234567").map(|h| h.category),
            Some(HintCategory::GitSha)
        );
        assert!(by_text("12345678").is_none());
        assert_eq!(
            by_text("550e8400-e29b-41d4-a716-446655440000").map(|h| h.category),
            Some(HintCategory::Uuid)
        );
        assert_eq!(
            by_text("PAW-1234").map(|h| h.category),
            Some(HintCategory::Custom(0))
        );

        // Interactive HintSession selection test
        let mut session = HintSession::new(hints.clone());
        let first_label = hints[0].label.chars().next().unwrap();
        assert_eq!(
            session.push_char(first_label),
            HintInputOutcome::Matched(hints[0].clone())
        );
    }

    #[test]
    fn invalid_custom_regex_returns_error() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 10);
        let snap = engine.snapshot();
        let cfg = HintScanConfig {
            custom_patterns: vec!["[unclosed".to_string()],
            ..HintScanConfig::default()
        };
        assert!(scan_viewport_hints(&snap, &cfg).is_err());
    }
}
