//! Ultra-high-performance dual-tier `RowHighlighter` engine combining:
//! 1. Dual SIMD-accelerated `aho_corasick::AhoCorasick` automata (case-sensitive & ASCII
//!    case-insensitive) with longest-first pattern ordering for `MatchKind::LeftmostFirst` Teddy
//!    dispatch and O(1) ASCII word-boundary filtering.
//! 2. Single-pass `regex::RegexSet` prefilter gating individual `regex::Regex` scans so
//!    non-matching rows execute zero individual regex calls and zero heap allocations.
//! 3. Lock-free `ArcSwap<CompiledRuleSet>` + `AtomicU64` revision counter for instant hot-swap
//!    without blocking terminal rendering threads.
//! 4. Stack-backed zero-allocation priority overlap resolution and exact UTF-8/wide-char `col_map`
//!    column projection.

use crate::i18n::HighlighterKey;
use aho_corasick::{AhoCorasick, MatchKind};
use arc_swap::ArcSwap;
use pawsh_core::{HighlightSpan, HighlightStyle, RgbColor, RowHighlighter};
use regex::{Regex, RegexBuilder, RegexSet, RegexSetBuilder};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

static DEFAULT_PRESET_RULES: OnceLock<Vec<HighlightRule>> = OnceLock::new();
static DEFAULT_COMPILED_ENABLED: OnceLock<Arc<CompiledRuleSet>> = OnceLock::new();
static DISABLED_COMPILED_SET: OnceLock<Arc<CompiledRuleSet>> = OnceLock::new();

fn disabled_compiled_ruleset() -> Arc<CompiledRuleSet> {
    Arc::clone(DISABLED_COMPILED_SET.get_or_init(|| Arc::new(CompiledRuleSet::disabled())))
}

fn cached_compiled_ruleset(master_enabled: bool, rules: &[HighlightRule]) -> Arc<CompiledRuleSet> {
    if !master_enabled || rules.is_empty() {
        return disabled_compiled_ruleset();
    }
    let defaults = DEFAULT_PRESET_RULES.get_or_init(default_preset_rules);
    if rules == defaults.as_slice() {
        return Arc::clone(
            DEFAULT_COMPILED_ENABLED
                .get_or_init(|| Arc::new(CompiledRuleSet::compile(true, defaults))),
        );
    }
    Arc::new(CompiledRuleSet::compile(master_enabled, rules))
}

/// Match mode for a [`HighlightRule`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    /// Fast literal substring / whole-word keyword matched via SIMD Aho-Corasick.
    #[default]
    Keyword,
    /// Full Rust regular expression prefiltered via `RegexSet`.
    Regex,
}

/// User-configurable terminal output highlight rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HighlightRule {
    pub id: String,
    pub name: String,
    pub pattern: String,
    pub kind: RuleKind,
    pub case_insensitive: bool,
    pub whole_word: bool,
    pub fg: Option<RgbColor>,
    pub bg: Option<RgbColor>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// Lower numeric value = higher precedence when spans overlap (`0` is highest).
    pub priority: u16,
    pub enabled: bool,
}

impl Default for HighlightRule {
    fn default() -> Self {
        Self {
            id: "custom-rule".to_string(),
            name: "Custom Rule".to_string(),
            pattern: String::new(),
            kind: RuleKind::Keyword,
            case_insensitive: true,
            whole_word: true,
            fg: Some(RgbColor::new(56, 189, 248)),
            bg: None,
            bold: true,
            italic: false,
            underline: false,
            priority: 50,
            enabled: true,
        }
    }
}

impl HighlightRule {
    /// Extracts the compact [`HighlightStyle`] applied to matched cells.
    #[inline]
    pub const fn style(&self) -> HighlightStyle {
        HighlightStyle {
            fg: self.fg,
            bg: self.bg,
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
        }
    }
}

/// Curated built-in rule preset packs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PresetGroup {
    LogLevels,
    HttpStatus,
    NetworkAndIds,
    GitDiff,
}

impl PresetGroup {
    pub const ALL: [Self; 4] = [
        Self::LogLevels,
        Self::HttpStatus,
        Self::NetworkAndIds,
        Self::GitDiff,
    ];

    pub const fn i18n_key(self) -> &'static str {
        self.msg_key().key()
    }

    #[inline]
    pub const fn msg_key(self) -> HighlighterKey {
        match self {
            Self::LogLevels => HighlighterKey::PresetLogLevels,
            Self::HttpStatus => HighlighterKey::PresetHttpStatus,
            Self::NetworkAndIds => HighlighterKey::PresetNetworkIds,
            Self::GitDiff => HighlighterKey::PresetGitDiff,
        }
    }
}

/// Returns the curated rules belonging to `group`.
pub fn preset_rules(group: PresetGroup) -> Vec<HighlightRule> {
    match group {
        PresetGroup::LogLevels => vec![
            kw_rule(
                "preset.log.error",
                "ERROR",
                "ERROR",
                true,
                true,
                Some(RgbColor::new(248, 113, 113)),
                Some(RgbColor::new(69, 10, 10)),
                true,
                false,
                false,
                10,
            ),
            kw_rule(
                "preset.log.fatal",
                "FATAL",
                "FATAL",
                true,
                true,
                Some(RgbColor::new(254, 202, 202)),
                Some(RgbColor::new(127, 29, 29)),
                true,
                false,
                false,
                10,
            ),
            kw_rule(
                "preset.log.panic",
                "PANIC",
                "PANIC",
                true,
                true,
                Some(RgbColor::new(254, 202, 202)),
                Some(RgbColor::new(127, 29, 29)),
                true,
                false,
                false,
                10,
            ),
            kw_rule(
                "preset.log.warn",
                "WARN",
                "WARN",
                true,
                true,
                Some(RgbColor::new(251, 191, 36)),
                None,
                true,
                false,
                false,
                20,
            ),
            kw_rule(
                "preset.log.warning",
                "WARNING",
                "WARNING",
                true,
                true,
                Some(RgbColor::new(251, 191, 36)),
                None,
                true,
                false,
                false,
                20,
            ),
            kw_rule(
                "preset.log.info",
                "INFO",
                "INFO",
                true,
                true,
                Some(RgbColor::new(56, 189, 248)),
                None,
                true,
                false,
                false,
                30,
            ),
            kw_rule(
                "preset.log.debug",
                "DEBUG",
                "DEBUG",
                true,
                true,
                Some(RgbColor::new(167, 139, 250)),
                None,
                false,
                false,
                false,
                40,
            ),
            kw_rule(
                "preset.log.trace",
                "TRACE",
                "TRACE",
                true,
                true,
                Some(RgbColor::new(148, 163, 184)),
                None,
                false,
                true,
                false,
                45,
            ),
            kw_rule(
                "preset.log.success",
                "SUCCESS",
                "SUCCESS",
                true,
                true,
                Some(RgbColor::new(52, 211, 153)),
                None,
                true,
                false,
                false,
                35,
            ),
        ],
        PresetGroup::HttpStatus => vec![
            re_rule(
                "preset.http.5xx",
                "HTTP 5xx",
                r"\b5[0-9]{2}\b",
                false,
                false,
                Some(RgbColor::new(248, 113, 113)),
                None,
                true,
                false,
                false,
                60,
            ),
            re_rule(
                "preset.http.4xx",
                "HTTP 4xx",
                r"\b4[0-9]{2}\b",
                false,
                false,
                Some(RgbColor::new(251, 191, 36)),
                None,
                true,
                false,
                false,
                65,
            ),
            re_rule(
                "preset.http.2xx",
                "HTTP 2xx",
                r"\b2[0-9]{2}\b",
                false,
                false,
                Some(RgbColor::new(52, 211, 153)),
                None,
                false,
                false,
                false,
                70,
            ),
        ],
        PresetGroup::NetworkAndIds => vec![
            re_rule(
                "preset.net.url",
                "URL",
                r#"https?://[^\s"'<>)\]]+"#,
                false,
                false,
                Some(RgbColor::new(34, 211, 238)),
                None,
                false,
                false,
                true,
                80,
            ),
            re_rule(
                "preset.net.ipv4",
                "IPv4",
                r"\b(?:(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)\.){3}(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)\b",
                false,
                false,
                Some(RgbColor::new(45, 212, 191)),
                None,
                false,
                false,
                false,
                85,
            ),
            re_rule(
                "preset.net.uuid",
                "UUID",
                r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b",
                false,
                false,
                Some(RgbColor::new(129, 140, 248)),
                None,
                false,
                false,
                false,
                90,
            ),
            re_rule(
                "preset.net.timestamp",
                "ISO Timestamp",
                r"\b\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2})?\b",
                false,
                false,
                Some(RgbColor::new(148, 163, 184)),
                None,
                false,
                false,
                false,
                95,
            ),
        ],
        PresetGroup::GitDiff => vec![
            re_rule(
                "preset.git.hunk",
                "Git Diff Hunk",
                r"^@@\s+-\d+(?:,\d+)?\s+\+\d+(?:,\d+)?\s+@@.*$",
                false,
                false,
                Some(RgbColor::new(56, 189, 248)),
                None,
                true,
                false,
                false,
                15,
            ),
            re_rule(
                "preset.git.added",
                "Git Diff Added",
                r"^\+(?:[^+].*)?$",
                false,
                false,
                Some(RgbColor::new(74, 222, 128)),
                None,
                false,
                false,
                false,
                110,
            ),
            re_rule(
                "preset.git.removed",
                "Git Diff Removed",
                r"^-(?:[^-].*)?$",
                false,
                false,
                Some(RgbColor::new(251, 113, 133)),
                None,
                false,
                false,
                false,
                115,
            ),
        ],
    }
}

/// Returns Pawsh's complete default preset rule pack across all 4 curated preset groups.
pub fn default_preset_rules() -> Vec<HighlightRule> {
    let mut rules = Vec::with_capacity(20);
    for group in PresetGroup::ALL {
        rules.extend(preset_rules(group));
    }
    rules
}

/// Returns `true` if every rule in `group` is currently present and enabled in `rules`.
pub fn is_preset_group_active(rules: &[HighlightRule], group: PresetGroup) -> bool {
    let expected = preset_rules(group);
    expected
        .iter()
        .all(|preset| rules.iter().any(|r| r.id == preset.id && r.enabled))
}

/// Toggles all rules belonging to `group`: disables them if all are active, otherwise inserts any
/// missing rules and enables the whole group.
pub fn toggle_preset_group(rules: &mut Vec<HighlightRule>, group: PresetGroup) {
    let expected = preset_rules(group);
    if is_preset_group_active(rules, group) {
        let ids: HashSet<&str> = expected.iter().map(|r| r.id.as_str()).collect();
        for rule in rules.iter_mut() {
            if ids.contains(rule.id.as_str()) {
                rule.enabled = false;
            }
        }
    } else {
        for preset in expected {
            if let Some(existing) = rules.iter_mut().find(|r| r.id == preset.id) {
                existing.enabled = true;
            } else {
                rules.push(preset);
            }
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "compact preset helper constructs a Keyword HighlightRule with all style fields inline"
)]
fn kw_rule(
    id: &str,
    name: &str,
    pattern: &str,
    case_insensitive: bool,
    whole_word: bool,
    fg: Option<RgbColor>,
    bg: Option<RgbColor>,
    bold: bool,
    italic: bool,
    underline: bool,
    priority: u16,
) -> HighlightRule {
    HighlightRule {
        id: id.to_string(),
        name: name.to_string(),
        pattern: pattern.to_string(),
        kind: RuleKind::Keyword,
        case_insensitive,
        whole_word,
        fg,
        bg,
        bold,
        italic,
        underline,
        priority,
        enabled: true,
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "compact preset helper constructs a Regex HighlightRule with all style fields inline"
)]
fn re_rule(
    id: &str,
    name: &str,
    pattern: &str,
    case_insensitive: bool,
    whole_word: bool,
    fg: Option<RgbColor>,
    bg: Option<RgbColor>,
    bold: bool,
    italic: bool,
    underline: bool,
    priority: u16,
) -> HighlightRule {
    HighlightRule {
        id: id.to_string(),
        name: name.to_string(),
        pattern: pattern.to_string(),
        kind: RuleKind::Regex,
        case_insensitive,
        whole_word,
        fg,
        bg,
        bold,
        italic,
        underline,
        priority,
        enabled: true,
    }
}

/// Persisted configuration for `pawsh.highlighter`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HighlighterConfig {
    pub enabled: bool,
    pub rules: Vec<HighlightRule>,
}

impl Default for HighlighterConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            rules: default_preset_rules(),
        }
    }
}

impl HighlighterConfig {
    /// Parses configuration from a plugin TOML value (also supports embedded JSON string
    /// `"config_json"` for compact serialization), falling back cleanly to defaults.
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        let Some(val) = raw else {
            return Self::default();
        };
        if let Some(json_str) = val.get("config_json").and_then(toml::Value::as_str)
            && let Ok(parsed) = serde_json::from_str::<Self>(json_str)
        {
            return parsed;
        }
        val.clone().try_into::<Self>().unwrap_or_default()
    }

    /// Serializes configuration to a TOML value suitable for [`pawsh_plugin_api::HostAction::SavePluginConfig`].
    pub fn to_toml(&self) -> toml::Value {
        if let Ok(json) = serde_json::to_string(self) {
            let mut table = toml::map::Map::new();
            table.insert("enabled".to_string(), toml::Value::Boolean(self.enabled));
            table.insert("config_json".to_string(), toml::Value::String(json));
            return toml::Value::Table(table);
        }
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }

    /// Serializes configuration to pretty JSON.
    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Parses configuration from a JSON string.
    pub fn from_json_str(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }
}

/// Non-fatal compilation diagnostic recorded when a user's regex pattern is invalid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompileError {
    pub rule_id: String,
    pub rule_name: String,
    pub message: String,
}

#[derive(Clone, Copy, Debug)]
struct KeywordMeta {
    style: HighlightStyle,
    priority: u16,
    whole_word: bool,
}

struct CompiledRegexRule {
    regex: Regex,
    style: HighlightStyle,
    priority: u16,
}

/// Immutable compiled matcher snapshot swapped atomically via [`ArcSwap`].
pub struct CompiledRuleSet {
    enabled: bool,
    matches_whitespace_only: bool,
    kw_cs: Option<AhoCorasick>,
    kw_cs_meta: Vec<KeywordMeta>,
    kw_ci: Option<AhoCorasick>,
    kw_ci_meta: Vec<KeywordMeta>,
    regex_set: Option<RegexSet>,
    regex_rules: Vec<CompiledRegexRule>,
    errors: Vec<CompileError>,
    active_rule_count: usize,
}

impl CompiledRuleSet {
    /// Creates an empty disabled rule set.
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            matches_whitespace_only: false,
            kw_cs: None,
            kw_cs_meta: Vec::new(),
            kw_ci: None,
            kw_ci_meta: Vec::new(),
            regex_set: None,
            regex_rules: Vec::new(),
            errors: Vec::new(),
            active_rule_count: 0,
        }
    }

    /// Compiles `rules` into dual Aho-Corasick automata + a single `RegexSet` prefilter.
    ///
    /// Invalid regex rules never fail compilation of valid rules; their diagnostics are
    /// recorded in [`Self::errors`].
    pub fn compile(master_enabled: bool, rules: &[HighlightRule]) -> Self {
        let mut errors = Vec::new();
        let mut active_rule_count = 0usize;

        // Collect keyword rules separately for case-sensitive and ASCII case-insensitive automata.
        let mut cs_entries: Vec<(String, KeywordMeta, usize)> = Vec::new();
        let mut ci_entries: Vec<(String, KeywordMeta, usize)> = Vec::new();
        let mut regex_candidates: Vec<(String, HighlightStyle, u16, &HighlightRule)> = Vec::new();

        for (idx, rule) in rules.iter().enumerate() {
            if !rule.enabled {
                continue;
            }
            if rule.pattern.is_empty() {
                errors.push(CompileError {
                    rule_id: rule.id.clone(),
                    rule_name: rule.name.clone(),
                    message: "pattern is empty".to_string(),
                });
                continue;
            }
            let style = rule.style();
            if style.is_empty() {
                continue;
            }
            active_rule_count += 1;

            match rule.kind {
                RuleKind::Keyword => {
                    if rule.case_insensitive && !rule.pattern.is_ascii() {
                        // Non-ASCII Unicode case folding is handled accurately via regex engine.
                        let escaped = regex::escape(&rule.pattern);
                        let effective = build_effective_regex(&escaped, true, rule.whole_word);
                        regex_candidates.push((effective, style, rule.priority, rule));
                    } else if rule.case_insensitive {
                        ci_entries.push((
                            rule.pattern.clone(),
                            KeywordMeta {
                                style,
                                priority: rule.priority,
                                whole_word: rule.whole_word,
                            },
                            idx,
                        ));
                    } else {
                        cs_entries.push((
                            rule.pattern.clone(),
                            KeywordMeta {
                                style,
                                priority: rule.priority,
                                whole_word: rule.whole_word,
                            },
                            idx,
                        ));
                    }
                }
                RuleKind::Regex => {
                    let effective = build_effective_regex(
                        &rule.pattern,
                        rule.case_insensitive,
                        rule.whole_word,
                    );
                    regex_candidates.push((effective, style, rule.priority, rule));
                }
            }
        }

        // Build case-sensitive Aho-Corasick automaton (sorted longest-first so LeftmostFirst
        // matches longest prefix AND enables SIMD Teddy acceleration!).
        let (kw_cs, kw_cs_meta, cs_overflow) = build_keyword_automaton(cs_entries, false);
        let (kw_ci, kw_ci_meta, ci_overflow) = build_keyword_automaton(ci_entries, true);

        // Any duplicate literal with a conflicting `whole_word` flag falls through cleanly to regex.
        for (pat, meta, case_insensitive) in cs_overflow.into_iter().chain(ci_overflow) {
            let escaped = regex::escape(&pat);
            let effective = build_effective_regex(&escaped, case_insensitive, meta.whole_word);
            if let Ok(re) = RegexBuilder::new(&effective)
                .size_limit(4 * 1024 * 1024)
                .build()
            {
                regex_candidates.push((
                    effective,
                    meta.style,
                    meta.priority,
                    // Safe sentinel fallback only for synthetic overflow; never errors since re compiled.
                    &rules[0],
                ));
                drop(re);
            }
        }

        // Validate and compile individual regexes + single prefilter RegexSet.
        let mut valid_patterns: Vec<String> = Vec::with_capacity(regex_candidates.len());
        let mut regex_rules: Vec<CompiledRegexRule> = Vec::with_capacity(regex_candidates.len());
        for (effective, style, priority, rule) in regex_candidates {
            match RegexBuilder::new(&effective)
                .size_limit(4 * 1024 * 1024)
                .build()
            {
                Ok(regex) => {
                    valid_patterns.push(effective);
                    regex_rules.push(CompiledRegexRule {
                        regex,
                        style,
                        priority,
                    });
                }
                Err(err) => {
                    errors.push(CompileError {
                        rule_id: rule.id.clone(),
                        rule_name: rule.name.clone(),
                        message: err.to_string(),
                    });
                }
            }
        }

        // Only compile a RegexSet when >= 2 regex rules exist; a single regex runs directly.
        let regex_set = if valid_patterns.len() >= 2 {
            match RegexSetBuilder::new(&valid_patterns)
                .size_limit(16 * 1024 * 1024)
                .build()
            {
                Ok(set) => Some(set),
                Err(err) => {
                    tracing::warn!(%err, "RegexSet size limit exceeded; falling back to direct scan");
                    None
                }
            }
        } else {
            None
        };

        let has_any_matcher = kw_cs.is_some() || kw_ci.is_some() || !regex_rules.is_empty();
        let matches_whitespace_only = has_any_matcher
            && (kw_cs.as_ref().is_some_and(|ac| ac.is_match("   "))
                || kw_ci.as_ref().is_some_and(|ac| ac.is_match("   "))
                || regex_rules.iter().any(|r| r.regex.is_match("   ")));

        Self {
            enabled: master_enabled && has_any_matcher,
            matches_whitespace_only,
            kw_cs,
            kw_cs_meta,
            kw_ci,
            kw_ci_meta,
            regex_set,
            regex_rules,
            errors,
            active_rule_count,
        }
    }

    /// Returns `true` when highlighting is enabled and at least one valid matcher is compiled.
    #[inline]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Number of enabled rules with non-empty pattern and style.
    #[inline]
    pub const fn active_rule_count(&self) -> usize {
        self.active_rule_count
    }

    /// Non-fatal regex/pattern compilation diagnostics.
    #[inline]
    pub fn errors(&self) -> &[CompileError] {
        &self.errors
    }

    /// Scans `row_text` and appends resolved, non-overlapping, `start_col`-sorted
    /// [`HighlightSpan`]s into `out`.
    #[inline]
    pub fn scan_row(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>) {
        if !self.enabled || row_text.is_empty() {
            return;
        }
        if !self.matches_whitespace_only && row_text.bytes().all(|b| b.is_ascii_whitespace()) {
            return;
        }

        let base = out.len();
        let bytes = row_text.as_bytes();

        // 1. Case-sensitive SIMD Aho-Corasick scan (zero heap allocations).
        if let Some(ac) = self.kw_cs.as_ref() {
            for mat in ac.find_iter(row_text) {
                let meta = self.kw_cs_meta[mat.pattern().as_usize()];
                if meta.whole_word && !is_ascii_word_bounded(bytes, mat.start(), mat.end()) {
                    continue;
                }
                push_byte_span(
                    row_text,
                    col_map,
                    mat.start(),
                    mat.end(),
                    meta.style,
                    meta.priority,
                    out,
                );
            }
        }

        // 2. ASCII case-insensitive SIMD Aho-Corasick scan (zero heap allocations).
        if let Some(ac) = self.kw_ci.as_ref() {
            for mat in ac.find_iter(row_text) {
                let meta = self.kw_ci_meta[mat.pattern().as_usize()];
                if meta.whole_word && !is_ascii_word_bounded(bytes, mat.start(), mat.end()) {
                    continue;
                }
                push_byte_span(
                    row_text,
                    col_map,
                    mat.start(),
                    mat.end(),
                    meta.style,
                    meta.priority,
                    out,
                );
            }
        }

        // 3. Single-pass RegexSet prefilter -> targeted Regex::find_iter only for matched rules.
        if !self.regex_rules.is_empty() {
            if let Some(set) = self.regex_set.as_ref() {
                // `is_match` performs zero heap allocations on non-matching rows.
                if set.is_match(row_text) {
                    for rule_idx in &set.matches(row_text) {
                        let compiled = &self.regex_rules[rule_idx];
                        for mat in compiled.regex.find_iter(row_text) {
                            if mat.start() < mat.end() {
                                push_byte_span(
                                    row_text,
                                    col_map,
                                    mat.start(),
                                    mat.end(),
                                    compiled.style,
                                    compiled.priority,
                                    out,
                                );
                            }
                        }
                    }
                }
            } else {
                for compiled in &self.regex_rules {
                    for mat in compiled.regex.find_iter(row_text) {
                        if mat.start() < mat.end() {
                            push_byte_span(
                                row_text,
                                col_map,
                                mat.start(),
                                mat.end(),
                                compiled.style,
                                compiled.priority,
                                out,
                            );
                        }
                    }
                }
            }
        }

        // 4. In-place priority overlap resolution (zero allocations on fast path & <= 32 spans).
        resolve_overlaps_in_place(out, base);
    }
}

type OverflowKeyword = (String, KeywordMeta, bool);

fn build_keyword_automaton(
    mut entries: Vec<(String, KeywordMeta, usize)>,
    case_insensitive: bool,
) -> (Option<AhoCorasick>, Vec<KeywordMeta>, Vec<OverflowKeyword>) {
    if entries.is_empty() {
        return (None, Vec::new(), Vec::new());
    }
    // Sort by (longest pattern first, highest priority first, original index) so
    // `MatchKind::LeftmostFirst` naturally matches longer keywords (`WARNING` over `WARN`)
    // while enabling SIMD Teddy acceleration for <= 64 patterns!
    entries.sort_by(|a, b| {
        b.0.len()
            .cmp(&a.0.len())
            .then_with(|| a.1.priority.cmp(&b.1.priority))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut seen: HashSet<String> = HashSet::with_capacity(entries.len());
    let mut patterns: Vec<String> = Vec::with_capacity(entries.len());
    let mut metas: Vec<KeywordMeta> = Vec::with_capacity(entries.len());
    let mut overflow: Vec<OverflowKeyword> = Vec::new();

    for (pat, meta, _) in entries {
        let key = if case_insensitive {
            pat.to_ascii_lowercase()
        } else {
            pat.clone()
        };
        if seen.insert(key) {
            patterns.push(pat);
            metas.push(meta);
        } else {
            // Preserve duplicate literal if it has a different whole_word mode (e.g., whole_word
            // false fallback underneath a higher-priority whole_word true rule).
            if let Some(existing_pos) = patterns.iter().position(|p| {
                if case_insensitive {
                    p.eq_ignore_ascii_case(&pat)
                } else {
                    p == &pat
                }
            }) && metas[existing_pos].whole_word != meta.whole_word
            {
                overflow.push((pat, meta, case_insensitive));
            }
        }
    }

    let ac = AhoCorasick::builder()
        .match_kind(MatchKind::LeftmostFirst)
        .ascii_case_insensitive(case_insensitive)
        .build(&patterns)
        .ok();

    (ac, metas, overflow)
}

fn build_effective_regex(raw_pattern: &str, case_insensitive: bool, whole_word: bool) -> String {
    match (case_insensitive, whole_word) {
        (false, false) => raw_pattern.to_string(),
        (true, false) => format!("(?i:{raw_pattern})"),
        (false, true) => format!(r"(?:\b(?:{raw_pattern})\b)"),
        (true, true) => format!(r"(?i:\b(?:{raw_pattern})\b)"),
    }
}

#[inline]
fn is_ascii_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[inline]
fn is_ascii_word_bounded(bytes: &[u8], start: usize, end: usize) -> bool {
    let left_ok = start == 0 || !is_ascii_word_byte(bytes[start - 1]);
    let right_ok = end >= bytes.len() || !is_ascii_word_byte(bytes[end]);
    left_ok && right_ok
}

#[inline]
fn push_byte_span(
    row_text: &str,
    col_map: Option<&[u16]>,
    byte_start: usize,
    byte_end: usize,
    style: HighlightStyle,
    priority: u16,
    out: &mut Vec<HighlightSpan>,
) {
    let (start_col, end_col) = match col_map {
        None => (
            u16::try_from(byte_start).unwrap_or(u16::MAX),
            u16::try_from(byte_end).unwrap_or(u16::MAX),
        ),
        Some(map) => map_bytes_to_cols(row_text, map, byte_start, byte_end),
    };
    if start_col < end_col {
        out.push(HighlightSpan::new(start_col, end_col, style, priority));
    }
}

/// Maps a UTF-8 byte range `[byte_start, byte_end)` in `row_text` onto half-open terminal columns
/// `[start_col, end_col)` using `col_map`.
///
/// Supports both `col_map.len() == row_text.len()` (one entry per UTF-8 byte) and
/// `col_map.len() == row_text.len() + 1` (with an explicit end-column sentinel).
#[inline]
fn map_bytes_to_cols(
    row_text: &str,
    col_map: &[u16],
    byte_start: usize,
    byte_end: usize,
) -> (u16, u16) {
    if col_map.is_empty() || byte_start >= byte_end || byte_start >= col_map.len() {
        return (0, 0);
    }
    let start_col = col_map[byte_start];
    let end_col = if byte_end < col_map.len() {
        col_map[byte_end]
    } else {
        let last_idx = (byte_end.min(col_map.len())).saturating_sub(1);
        let last_col = col_map[last_idx];
        let last_width = row_text
            .get(byte_start..byte_end)
            .and_then(|s| s.chars().next_back())
            .map_or(1, approx_char_width);
        last_col.saturating_add(last_width)
    };
    (start_col, end_col)
}

#[inline]
fn approx_char_width(ch: char) -> u16 {
    if ch.is_ascii() {
        return 1;
    }
    let cp = ch as u32;
    // Fast East Asian Wide / Fullwidth & common Emoji ranges (avoids external unicode-width dep).
    let is_wide = matches!(
        cp,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    );
    if is_wide { 2 } else { 1 }
}

const STACK_SPAN_CAP: usize = 32;

/// Stack-first tiny span buffer avoiding heap allocation on overlapping rows with <= 32 spans.
struct StackSpans {
    inline: [HighlightSpan; STACK_SPAN_CAP],
    inline_len: usize,
    spill: Vec<HighlightSpan>,
}

impl StackSpans {
    #[inline]
    fn new() -> Self {
        Self {
            inline: [HighlightSpan::new(0, 0, HighlightStyle::default(), 0); STACK_SPAN_CAP],
            inline_len: 0,
            spill: Vec::new(),
        }
    }

    #[inline]
    fn as_slice(&self) -> &[HighlightSpan] {
        if self.spill.is_empty() {
            &self.inline[..self.inline_len]
        } else {
            &self.spill
        }
    }

    #[inline]
    fn push(&mut self, span: HighlightSpan) {
        if self.spill.is_empty() {
            if self.inline_len < STACK_SPAN_CAP {
                self.inline[self.inline_len] = span;
                self.inline_len += 1;
                return;
            }
            self.spill.reserve(STACK_SPAN_CAP * 2);
            self.spill
                .extend_from_slice(&self.inline[..self.inline_len]);
        }
        self.spill.push(span);
    }

    fn insert_sorted(&mut self, span: HighlightSpan) {
        let pos = self
            .as_slice()
            .partition_point(|existing| existing.start_col < span.start_col);
        if self.spill.is_empty() {
            if self.inline_len < STACK_SPAN_CAP {
                self.inline.copy_within(pos..self.inline_len, pos + 1);
                self.inline[pos] = span;
                self.inline_len += 1;
                return;
            }
            self.spill.reserve(STACK_SPAN_CAP * 2);
            self.spill
                .extend_from_slice(&self.inline[..self.inline_len]);
        }
        self.spill.insert(pos, span);
    }
}

/// Resolves overlapping spans in `out[base..]` in-place so the result is sorted by `start_col`
/// and strictly non-overlapping, with lower numeric `priority` winning overlaps while preserving
/// non-overlapping edges of lower-priority spans.
fn resolve_overlaps_in_place(out: &mut Vec<HighlightSpan>, base: usize) {
    let slice = &mut out[base..];
    if slice.len() <= 1 {
        return;
    }

    // Fast path 1: already sorted and strictly non-overlapping (common Aho-Corasick case).
    if is_sorted_non_overlapping(slice) {
        return;
    }

    // Sort by `(start_col, priority, longest first)`.
    slice.sort_unstable_by(|a, b| {
        a.start_col
            .cmp(&b.start_col)
            .then_with(|| a.priority.cmp(&b.priority))
            .then_with(|| b.end_col.cmp(&a.end_col))
    });

    // Fast path 2: sorted spans do not overlap at all (zero allocations!).
    if is_sorted_non_overlapping(slice) {
        return;
    }

    // Full priority resolution: process spans in priority order (lowest numeric priority wins).
    slice.sort_unstable_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.start_col.cmp(&b.start_col))
            .then_with(|| b.end_col.cmp(&a.end_col))
    });

    let mut accepted = StackSpans::new();
    let mut fragments = StackSpans::new();

    for &cand in slice.iter() {
        fragments.inline_len = 0;
        fragments.spill.clear();

        let mut cur_start = cand.start_col;
        let cur_end = cand.end_col;

        for &occ in accepted.as_slice() {
            if occ.end_col <= cur_start {
                continue;
            }
            if occ.start_col >= cur_end {
                break;
            }
            if cur_start < occ.start_col {
                fragments.push(HighlightSpan::new(
                    cur_start,
                    occ.start_col,
                    cand.style,
                    cand.priority,
                ));
            }
            cur_start = cur_start.max(occ.end_col);
            if cur_start >= cur_end {
                break;
            }
        }
        if cur_start < cur_end {
            fragments.push(HighlightSpan::new(
                cur_start,
                cur_end,
                cand.style,
                cand.priority,
            ));
        }

        for &frag in fragments.as_slice() {
            accepted.insert_sorted(frag);
        }
    }

    out.truncate(base);
    out.extend_from_slice(accepted.as_slice());
}

#[inline]
fn is_sorted_non_overlapping(spans: &[HighlightSpan]) -> bool {
    let mut i = 1;
    while i < spans.len() {
        if spans[i - 1].end_col > spans[i].start_col {
            return false;
        }
        i += 1;
    }
    true
}

/// Lock-free, hot-swappable [`RowHighlighter`] backed by `ArcSwap<CompiledRuleSet>`.
pub struct HighlighterEngine {
    compiled: ArcSwap<CompiledRuleSet>,
    enabled: AtomicBool,
    revision: AtomicU64,
}

impl Default for HighlighterEngine {
    fn default() -> Self {
        Self::new(false, &[])
    }
}

impl HighlighterEngine {
    /// Creates a new engine compiled with `master_enabled` and `rules`, reusing the cached
    /// process-wide compiled snapshot for unmodified default preset packs and disabled states.
    pub fn new(master_enabled: bool, rules: &[HighlightRule]) -> Self {
        let compiled = cached_compiled_ruleset(master_enabled, rules);
        let enabled = compiled.is_enabled();
        Self {
            compiled: ArcSwap::new(compiled),
            enabled: AtomicBool::new(enabled),
            revision: AtomicU64::new(1),
        }
    }

    /// Recompiles `rules` off the hot path (reusing cached default preset snapshots when
    /// unmodified), atomically swaps the compiled rule set, and bumps the monotonic revision
    /// counter. Returns the new revision.
    pub fn update(&self, master_enabled: bool, rules: &[HighlightRule]) -> u64 {
        let next = cached_compiled_ruleset(master_enabled, rules);
        let is_enabled = next.is_enabled();
        self.compiled.store(next);
        self.enabled.store(is_enabled, Ordering::Release);
        self.revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
    }

    /// Disables highlighting immediately (used on plugin deactivation) and bumps revision.
    pub fn disable(&self) -> u64 {
        self.compiled.store(disabled_compiled_ruleset());
        self.enabled.store(false, Ordering::Release);
        self.revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
    }

    /// Returns a lock-free snapshot of the current compiled rule set (for UI diagnostics/counts).
    #[inline]
    pub fn snapshot(&self) -> Arc<CompiledRuleSet> {
        self.compiled.load_full()
    }
}

impl RowHighlighter for HighlighterEngine {
    #[inline]
    fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    #[inline]
    fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    #[inline]
    fn highlight_row(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>) {
        if !self.enabled.load(Ordering::Acquire) || row_text.is_empty() {
            return;
        }
        let guard = self.compiled.load();
        guard.scan_row(row_text, col_map, out);
    }
}

/// Validates a single pattern string against `kind`, returning `Err(message)` on invalid regex
/// or empty pattern.
pub fn validate_rule_pattern(
    pattern: &str,
    kind: RuleKind,
    case_insensitive: bool,
    whole_word: bool,
) -> Result<(), String> {
    if pattern.is_empty() {
        return Err("Pattern cannot be empty".to_string());
    }
    if kind == RuleKind::Regex {
        let effective = build_effective_regex(pattern, case_insensitive, whole_word);
        RegexBuilder::new(&effective)
            .size_limit(4 * 1024 * 1024)
            .build()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Builds a byte-to-column mapping (`len == text.len()`) for arbitrary UTF-8 strings (used in
/// tests, preview rendering, and benchmarks).
pub fn build_col_map(text: &str) -> Vec<u16> {
    let mut map = Vec::with_capacity(text.len());
    let mut col = 0u16;
    for ch in text.chars() {
        let width = approx_char_width(ch);
        for _ in 0..ch.len_utf8() {
            map.push(col);
        }
        col = col.saturating_add(width);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_kw(
        id: &str,
        pattern: &str,
        case_insensitive: bool,
        whole_word: bool,
        fg: RgbColor,
        priority: u16,
    ) -> HighlightRule {
        HighlightRule {
            id: id.to_string(),
            name: id.to_string(),
            pattern: pattern.to_string(),
            kind: RuleKind::Keyword,
            case_insensitive,
            whole_word,
            fg: Some(fg),
            bg: None,
            bold: true,
            italic: false,
            underline: false,
            priority,
            enabled: true,
        }
    }

    fn test_re(
        id: &str,
        pattern: &str,
        case_insensitive: bool,
        whole_word: bool,
        fg: RgbColor,
        priority: u16,
    ) -> HighlightRule {
        HighlightRule {
            id: id.to_string(),
            name: id.to_string(),
            pattern: pattern.to_string(),
            kind: RuleKind::Regex,
            case_insensitive,
            whole_word,
            fg: Some(fg),
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            priority,
            enabled: true,
        }
    }

    #[test]
    fn keyword_case_sensitivity_and_whole_word_boundaries() {
        let red = RgbColor::new(255, 0, 0);
        let amber = RgbColor::new(255, 190, 0);
        let rules = vec![
            test_kw("err", "ERROR", false, true, red, 10),
            test_kw("warn", "warn", true, true, amber, 20),
        ];
        let engine = HighlighterEngine::new(true, &rules);
        assert!(engine.is_enabled());

        let mut out = Vec::new();
        // Whole-word rejects embedded matches, case-sensitive rejects lowercase "error".
        engine.highlight_row(
            "MYERROR error ERROR_CODE [ERROR] WaRn warn1",
            None,
            &mut out,
        );
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].start_col, out[0].end_col), (26, 31)); // [ERROR]
        assert_eq!(out[0].style.fg, Some(red));
        assert_eq!((out[1].start_col, out[1].end_col), (33, 37)); // WaRn
        assert_eq!(out[1].style.fg, Some(amber));
    }

    #[test]
    fn longest_keyword_prefix_wins_with_leftmost_first_teddy() {
        let amber = RgbColor::new(251, 191, 36);
        let yellow = RgbColor::new(250, 204, 21);
        let rules = vec![
            test_kw("warn", "WARN", true, false, yellow, 20),
            test_kw("warning", "WARNING", true, false, amber, 20),
        ];
        let engine = HighlighterEngine::new(true, &rules);
        let mut out = Vec::new();
        engine.highlight_row("WARNING: low memory", None, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].start_col, out[0].end_col), (0, 7));
        assert_eq!(out[0].style.fg, Some(amber));
    }

    #[test]
    fn regex_rules_and_invalid_regex_graceful_handling() {
        let cyan = RgbColor::new(34, 211, 238);
        let green = RgbColor::new(52, 211, 153);
        let rules = vec![
            test_re("bad", "[unclosed(", false, false, cyan, 10),
            test_re("ip", r"\b\d+\.\d+\.\d+\.\d+\b", false, false, cyan, 20),
            test_re("code", r"\b2[0-9]{2}\b", false, false, green, 30),
        ];
        let engine = HighlighterEngine::new(true, &rules);
        let snap = engine.snapshot();
        assert_eq!(snap.errors().len(), 1);
        assert_eq!(snap.errors()[0].rule_id, "bad");
        assert!(engine.is_enabled());

        let mut out = Vec::new();
        engine.highlight_row("GET 10.0.1.42 returned 200 ok", None, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].start_col, out[0].end_col), (4, 13)); // 10.0.1.42
        assert_eq!((out[1].start_col, out[1].end_col), (23, 26)); // 200
    }

    #[test]
    fn cjk_and_wide_grapheme_col_map_maps_columns_accurately() {
        let red = RgbColor::new(248, 113, 113);
        let blue = RgbColor::new(56, 189, 248);
        let rules = vec![
            test_kw("err", "ERROR", false, true, red, 10),
            test_kw("zh", "故障", false, false, blue, 20),
        ];
        let engine = HighlighterEngine::new(true, &rules);
        // "日志ERROR故障" -> 日(0..2), 志(2..4), ERROR(4..9), 故(9..11), 障(11..13)
        let line = "日志ERROR故障";
        let col_map = build_col_map(line);
        assert_eq!(col_map.len(), line.len());

        let mut out = Vec::new();
        engine.highlight_row(line, Some(&col_map), &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].start_col, out[0].end_col), (4, 9));
        assert_eq!(out[0].style.fg, Some(red));
        assert_eq!((out[1].start_col, out[1].end_col), (9, 13));
        assert_eq!(out[1].style.fg, Some(blue));

        // Also test sentinel col_map (len == line.len() + 1)
        let mut sentinel_map = col_map;
        sentinel_map.push(13);
        out.clear();
        engine.highlight_row(line, Some(&sentinel_map), &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!((out[1].start_col, out[1].end_col), (9, 13));
    }

    #[test]
    fn priority_overlap_resolution_splits_lower_priority_spans_cleanly() {
        let red = RgbColor::new(248, 113, 113);
        let teal = RgbColor::new(45, 212, 191);
        let cyan = RgbColor::new(34, 211, 238);
        let rules = vec![
            test_re("url", r"https://\S+", false, false, cyan, 80),
            test_re("ip", r"\b10\.0\.0\.1\b", false, false, teal, 50),
            test_kw("err", "error", true, true, red, 10),
        ];
        let engine = HighlighterEngine::new(true, &rules);
        let line = "https://10.0.0.1/error/ok";
        let mut out = Vec::new();
        engine.highlight_row(line, None, &mut out);

        // Expected split:
        // [0..8)   "https://" (url, 80)
        // [8..16)  "10.0.0.1" (ip, 50)
        // [16..17) "/"        (url, 80)
        // [17..22) "error"    (err, 10)
        // [22..25) "/ok"      (url, 80)
        assert_eq!(out.len(), 5);
        assert_eq!(
            (out[0].start_col, out[0].end_col, out[0].priority),
            (0, 8, 80)
        );
        assert_eq!(
            (out[1].start_col, out[1].end_col, out[1].priority),
            (8, 16, 50)
        );
        assert_eq!(
            (out[2].start_col, out[2].end_col, out[2].priority),
            (16, 17, 80)
        );
        assert_eq!(
            (out[3].start_col, out[3].end_col, out[3].priority),
            (17, 22, 10)
        );
        assert_eq!(
            (out[4].start_col, out[4].end_col, out[4].priority),
            (22, 25, 80)
        );
    }

    #[test]
    fn zero_alloc_buffer_reuse_and_atomic_revision_hot_swap() {
        let engine = HighlighterEngine::new(true, &default_preset_rules());
        let r1 = engine.revision();
        let mut out = Vec::with_capacity(64);
        let initial_ptr = out.as_ptr();
        let initial_cap = out.capacity();

        for _ in 0..200 {
            out.clear();
            engine.highlight_row(
                "2026-06-15T12:00:00Z ERROR HTTP 502 from 10.0.0.5 https://api.local/v1",
                None,
                &mut out,
            );
            assert_ne!(out, [] as [HighlightSpan; 0]);
        }
        // Buffer never reallocated across 200 scans!
        assert_eq!(out.as_ptr(), initial_ptr);
        assert_eq!(out.capacity(), initial_cap);

        // Hot-swap bumps revision and updates behavior immediately
        let r2 = engine.disable();
        assert!(r2 > r1);
        assert!(!engine.is_enabled());
        out.clear();
        engine.highlight_row("ERROR FATAL 500", None, &mut out);
        assert_eq!(out, [] as [HighlightSpan; 0]);
    }

    #[test]
    fn config_persistence_roundtrips_toml_and_json() {
        let mut cfg = HighlighterConfig {
            enabled: false,
            ..HighlighterConfig::default()
        };
        cfg.rules.push(test_kw(
            "custom.1",
            "DEPLOY",
            true,
            true,
            RgbColor::new(96, 165, 250),
            12,
        ));

        let toml_val = cfg.to_toml();
        let restored = HighlighterConfig::from_toml(Some(&toml_val));
        assert_eq!(restored, cfg);

        let json = cfg.to_json_string().unwrap();
        let restored_json = HighlighterConfig::from_json_str(&json).unwrap();
        assert_eq!(restored_json, cfg);
    }

    #[test]
    fn preset_group_toggle_inserts_disables_and_reenables() {
        let mut rules = Vec::new();
        assert!(!is_preset_group_active(&rules, PresetGroup::LogLevels));

        toggle_preset_group(&mut rules, PresetGroup::LogLevels);
        assert!(is_preset_group_active(&rules, PresetGroup::LogLevels));
        let count_after_add = rules.len();
        assert!(count_after_add >= 5);

        toggle_preset_group(&mut rules, PresetGroup::LogLevels);
        assert!(!is_preset_group_active(&rules, PresetGroup::LogLevels));
        assert_eq!(rules.len(), count_after_add);

        toggle_preset_group(&mut rules, PresetGroup::LogLevels);
        assert!(is_preset_group_active(&rules, PresetGroup::LogLevels));
        assert_eq!(rules.len(), count_after_add);
    }

    #[test]
    fn all_four_builtin_preset_groups_match_expected_tokens() {
        let engine = HighlighterEngine::new(true, &default_preset_rules());
        let mut out = Vec::new();

        // Log levels + HTTP status + IPv4 + URL + ISO timestamp
        let line = "2026-06-15T12:34:56Z ERROR 502 10.0.4.21 https://example.com/status";
        engine.highlight_row(line, None, &mut out);
        assert_eq!(out.len(), 5, "expected timestamp, ERROR, 502, IPv4, URL");

        // UUID + HTTP 2xx + WARN
        out.clear();
        let line2 = "WARN req=550e8400-e29b-41d4-a716-446655440000 200";
        engine.highlight_row(line2, None, &mut out);
        assert_eq!(out.len(), 3, "expected WARN, UUID, 200");

        // Git diff hunk, added, removed
        out.clear();
        let hunk = "@@ -10,4 +10,5 @@ fn main()";
        engine.highlight_row(hunk, None, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(
            (out[0].start_col, out[0].end_col),
            (0, u16::try_from(hunk.len()).unwrap())
        );

        out.clear();
        engine.highlight_row("+let fast = true;", None, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].start_col, out[0].end_col), (0, 17));

        out.clear();
        engine.highlight_row("-let slow = true;", None, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].start_col, out[0].end_col), (0, 17));
    }

    #[test]
    fn unicode_case_insensitive_and_blank_row_bailout() {
        let blue = RgbColor::new(56, 189, 248);
        let rules = vec![test_kw("uni", "Über", true, false, blue, 10)];
        let engine = HighlighterEngine::new(true, &rules);

        let mut out = Vec::new();
        engine.highlight_row("     \t   ", None, &mut out);
        assert_eq!(out, [] as [HighlightSpan; 0]);

        let text = "hello über world";
        let map = build_col_map(text);
        engine.highlight_row(text, Some(&map), &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].start_col, out[0].end_col), (6, 10));
    }

    #[test]
    fn duplicate_literal_with_different_whole_word_flags_both_work() {
        let red = RgbColor::new(248, 113, 113);
        let amber = RgbColor::new(251, 191, 36);
        let rules = vec![
            test_kw("err.word", "ERR", false, true, red, 10),
            test_kw("err.sub", "ERR", false, false, amber, 40),
        ];
        let engine = HighlighterEngine::new(true, &rules);
        let mut out = Vec::new();
        engine.highlight_row("ERR MYERR", None, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].start_col, out[0].end_col), (0, 3));
        assert_eq!(out[0].style.fg, Some(red));
        assert_eq!((out[1].start_col, out[1].end_col), (6, 9));
        assert_eq!(out[1].style.fg, Some(amber));
    }
}
