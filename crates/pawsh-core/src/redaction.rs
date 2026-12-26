//! Shared secret redaction engine scrubbing credentials, API keys, tokens, auth headers,
//! database connection strings, and PEM private keys before writing terminal logs/recordings
//! or sending context to external AI providers.
//!
//! Built-in coverage:
//! - PEM private key blocks (`-----BEGIN ... PRIVATE KEY-----` ... `-----END ... PRIVATE KEY-----`)
//!   and single-line PEM headers/footers (plus stateful streaming via [`StreamingRedactor`])
//! - AWS Access Key IDs (`AKIA...`, `ASIA...`, `AIDA...`, `AROA...`, `ANPA...`, `ANVA...`) &
//!   `aws_secret_access_key` / `aws_session_token` assignments
//! - GitHub tokens (`ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, `github_pat_`) & GitLab PATs (`glpat-`)
//! - Slack tokens (`xoxb-`, `xoxp-`, `xoxa-`, `xoxr-`, `xoxs-`)
//! - OpenAI / Anthropic / Google Gemini API keys (`sk-...`, `sk-proj-...`, `sk-ant-...`, `AIza...`)
//! - HTTP `Authorization: Bearer ...` and `Authorization: Basic ...` headers
//! - Standalone JWTs (`eyJ... . eyJ... . ...`)
//! - Database & service connection strings with embedded credentials (`postgres://user:pass@host`, etc.)
//! - Generic secret assignments (`password=`, `passwd=`, `pwd=`, `secret=`, `token=`, `api_key=`,
//!   `access_token=`, `auth_token=`, `refresh_token=`, `client_secret=`, `private_key=`, across
//!   CLI `key=value`, YAML `key: value`, and JSON `"key": "value"` forms)
//! - User-configurable **denylist** (extra patterns to redact) and **allowlist** (exempted spans)
//!   regexes with safe validation (invalid regexes never panic)

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use thiserror::Error;
use zeroize::Zeroizing;

/// Replacement token substituted for generic redacted secret payloads.
pub const REDACTED_PLACEHOLDER: &str = "[REDACTED]";
/// Replacement token for PEM private key headers/blocks.
pub const REDACTED_PEM_PLACEHOLDER: &str = "[REDACTED_PEM_PRIVATE_KEY]";

/// Category of secret detected and scrubbed by [`SecretRedactor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RedactionCategory {
    PemPrivateKey,
    AwsKey,
    GitHubToken,
    GitLabToken,
    SlackToken,
    ApiKey,
    HttpAuthHeader,
    Jwt,
    ConnectionString,
    GenericSecret,
    Custom,
}

impl RedactionCategory {
    /// Stable lowercase identifier for logging, serialization, and UI mapping.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PemPrivateKey => "pem_private_key",
            Self::AwsKey => "aws_key",
            Self::GitHubToken => "github_token",
            Self::GitLabToken => "gitlab_token",
            Self::SlackToken => "slack_token",
            Self::ApiKey => "api_key",
            Self::HttpAuthHeader => "http_auth_header",
            Self::Jwt => "jwt",
            Self::ConnectionString => "connection_string",
            Self::GenericSecret => "generic_secret",
            Self::Custom => "custom",
        }
    }
}

/// Validation or compilation error for a user-supplied redaction regex pattern.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RedactionPatternError {
    #[error("redaction regex pattern cannot be empty")]
    EmptyPattern,
    #[error("invalid {list_kind} regex `{pattern}`: {reason}")]
    InvalidRegex {
        list_kind: &'static str,
        pattern: String,
        reason: String,
    },
}

/// Structured result returned by [`SecretRedactor::redact_detailed`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RedactionResult {
    /// Sanitized text with all non-allowlisted secret spans replaced.
    pub text: String,
    /// Total number of secret occurrences redacted.
    pub redacted_count: usize,
    /// Per-category counts of redacted secrets in deterministic category order.
    pub categories: BTreeMap<RedactionCategory, usize>,
}

impl RedactionResult {
    /// Returns `true` when one or more secret spans were scrubbed.
    #[inline]
    pub fn has_redactions(&self) -> bool {
        self.redacted_count > 0
    }

    /// Merges redaction counters from `other` into `self` (without altering `self.text`).
    pub fn merge_stats_from(&mut self, other: &Self) {
        self.redacted_count = self.redacted_count.saturating_add(other.redacted_count);
        for (&category, &count) in &other.categories {
            *self.categories.entry(category).or_insert(0) += count;
        }
    }
}

#[derive(Clone, Copy)]
enum MatchMode {
    /// Replace the entire regex match.
    FullMatch,
    /// Replace capture group 1 (used when prefix/suffix context such as `Bearer ` or `://user:` is preserved).
    CaptureGroup1,
    /// Key/value assignment where capture group 1 is the full value token (including optional quotes)
    /// and capture groups 2/3/4 extract the unquoted inner value for allowlist/placeholder checks.
    KeyValueAssignment { skip_literals: bool },
}

struct BuiltinRule {
    regex: Regex,
    replacement: &'static str,
    category: RedactionCategory,
    priority: u8,
    mode: MatchMode,
}

#[derive(Clone, Copy)]
struct BuiltinRuleSpec {
    pattern: &'static str,
    replacement: &'static str,
    category: RedactionCategory,
    priority: u8,
    mode: MatchMode,
}

const BUILTIN_RULE_SPECS: &[BuiltinRuleSpec] = &[
    // 1. Full multi-line PEM private key blocks (highest priority)
    BuiltinRuleSpec {
        pattern: r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----",
        replacement: REDACTED_PEM_PLACEHOLDER,
        category: RedactionCategory::PemPrivateKey,
        priority: 0,
        mode: MatchMode::FullMatch,
    },
    // 2. Single-line PEM private key headers / footers
    BuiltinRuleSpec {
        pattern: r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----",
        replacement: REDACTED_PEM_PLACEHOLDER,
        category: RedactionCategory::PemPrivateKey,
        priority: 1,
        mode: MatchMode::FullMatch,
    },
    BuiltinRuleSpec {
        pattern: r"-----END [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----",
        replacement: REDACTED_PEM_PLACEHOLDER,
        category: RedactionCategory::PemPrivateKey,
        priority: 1,
        mode: MatchMode::FullMatch,
    },
    // 3. AWS Access Key IDs & Secret Access Key / Session Token assignments
    BuiltinRuleSpec {
        pattern: r"\b(?:AKIA|ASIA|AIDA|AROA|ANPA|ANVA)[0-9A-Z]{16}\b",
        replacement: "[REDACTED_AWS_KEY]",
        category: RedactionCategory::AwsKey,
        priority: 2,
        mode: MatchMode::FullMatch,
    },
    BuiltinRuleSpec {
        pattern: r#"(?i)(?:["']?(?:\b|[A-Za-z0-9_-]*[_-])(?:aws_secret_access_key|aws_session_token|aws_secret_key|secret_access_key|secretaccesskey)\b["']?\s*[:=]\s*)("([^"\r\n]+)"|'([^'\r\n]+)'|([^\s;,&|'"`}\]]+))"#,
        replacement: REDACTED_PLACEHOLDER,
        category: RedactionCategory::AwsKey,
        priority: 2,
        mode: MatchMode::KeyValueAssignment {
            skip_literals: true,
        },
    },
    // 4. GitHub & GitLab Personal Access Tokens
    BuiltinRuleSpec {
        pattern: r"\bgithub_pat_[A-Za-z0-9_]{20,}\b",
        replacement: "[REDACTED_GITHUB_TOKEN]",
        category: RedactionCategory::GitHubToken,
        priority: 2,
        mode: MatchMode::FullMatch,
    },
    BuiltinRuleSpec {
        pattern: r"\bgh[pousr]_[A-Za-z0-9_]{20,}\b",
        replacement: "[REDACTED_GITHUB_TOKEN]",
        category: RedactionCategory::GitHubToken,
        priority: 2,
        mode: MatchMode::FullMatch,
    },
    BuiltinRuleSpec {
        pattern: r"\bglpat-[A-Za-z0-9_\-]{20,}\b",
        replacement: "[REDACTED_GITLAB_TOKEN]",
        category: RedactionCategory::GitLabToken,
        priority: 2,
        mode: MatchMode::FullMatch,
    },
    // 5. Slack tokens (xoxb-, xoxp-, xoxa-, xoxr-, xoxs-)
    BuiltinRuleSpec {
        pattern: r"\bxox[baprs]-[A-Za-z0-9\-]{10,}\b",
        replacement: "[REDACTED_SLACK_TOKEN]",
        category: RedactionCategory::SlackToken,
        priority: 2,
        mode: MatchMode::FullMatch,
    },
    // 6. OpenAI, Anthropic, and Google / Gemini API keys
    BuiltinRuleSpec {
        pattern: r"\bsk-(?:proj-|ant-api\d+-|ant-|svcacct-)?[A-Za-z0-9\-_]{20,}\b",
        replacement: "[REDACTED_API_KEY]",
        category: RedactionCategory::ApiKey,
        priority: 2,
        mode: MatchMode::FullMatch,
    },
    BuiltinRuleSpec {
        pattern: r"\bAIza[0-9A-Za-z\-_]{30,}\b",
        replacement: "[REDACTED_API_KEY]",
        category: RedactionCategory::ApiKey,
        priority: 2,
        mode: MatchMode::FullMatch,
    },
    // 7. HTTP Authorization: Bearer ... and Basic ... headers (plain, curl -H, JSON/YAML)
    BuiltinRuleSpec {
        pattern: r#"(?i)["']?\b(?:Proxy-)?Authorization\b["']?\s*[:=]\s*["']?Bearer\s+([A-Za-z0-9\-._~+/]+=*)"#,
        replacement: "[REDACTED_TOKEN]",
        category: RedactionCategory::HttpAuthHeader,
        priority: 3,
        mode: MatchMode::CaptureGroup1,
    },
    BuiltinRuleSpec {
        pattern: r#"(?i)["']?\b(?:Proxy-)?Authorization\b["']?\s*[:=]\s*["']?Basic\s+([A-Za-z0-9+/]{4,}={0,2})"#,
        replacement: "[REDACTED_TOKEN]",
        category: RedactionCategory::HttpAuthHeader,
        priority: 3,
        mode: MatchMode::CaptureGroup1,
    },
    BuiltinRuleSpec {
        pattern: r"(?i)\bBearer\s+([A-Za-z0-9\-._~+/]{12,}=*)",
        replacement: "[REDACTED_TOKEN]",
        category: RedactionCategory::HttpAuthHeader,
        priority: 3,
        mode: MatchMode::CaptureGroup1,
    },
    // 8. Standalone JWTs (header.payload.signature)
    BuiltinRuleSpec {
        pattern: r"\beyJ[A-Za-z0-9_-]{4,}\.eyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\b",
        replacement: "[REDACTED_JWT]",
        category: RedactionCategory::Jwt,
        priority: 4,
        mode: MatchMode::FullMatch,
    },
    // 9. Database & service connection strings with embedded user:password@host
    BuiltinRuleSpec {
        pattern: r#"(?i)\b(?:postgres(?:ql)?|mysql|mariadb|mongodb(?:\+srv)?|rediss?|amqps?|mssql|sqlserver|clickhouse|cockroachdb|oracle|https?|ftps?|socks5h?|ldaps?)://[^/\s:@"'`]*:([^/@\s"'`]+)@"#,
        replacement: REDACTED_PLACEHOLDER,
        category: RedactionCategory::ConnectionString,
        priority: 5,
        mode: MatchMode::CaptureGroup1,
    },
    // 10. Generic secret assignments (CLI key=value, YAML key: value, JSON "key": "value")
    BuiltinRuleSpec {
        pattern: r#"(?i)(?:["']?(?:\b|[A-Za-z0-9_-]*[_-])(?:password|passwd|pwd|secret|token|api_key|apikey|api-key|access_token|accesstoken|auth_token|authtoken|refresh_token|refreshtoken|client_secret|clientsecret|private_key|privatekey)\b["']?\s*[:=]\s*)("([^"\r\n]+)"|'([^'\r\n]+)'|([^\s;,&|'"`}\]]+))"#,
        replacement: REDACTED_PLACEHOLDER,
        category: RedactionCategory::GenericSecret,
        priority: 7,
        mode: MatchMode::KeyValueAssignment {
            skip_literals: true,
        },
    },
];

static BUILTIN_RULES: OnceLock<Vec<BuiltinRule>> = OnceLock::new();
static PEM_BEGIN_RE: OnceLock<Option<Regex>> = OnceLock::new();
static PEM_END_RE: OnceLock<Option<Regex>> = OnceLock::new();

fn builtin_rules() -> &'static [BuiltinRule] {
    BUILTIN_RULES.get_or_init(|| {
        BUILTIN_RULE_SPECS
            .iter()
            .filter_map(|spec| {
                Regex::new(spec.pattern).ok().map(|regex| BuiltinRule {
                    regex,
                    replacement: spec.replacement,
                    category: spec.category,
                    priority: spec.priority,
                    mode: spec.mode,
                })
            })
            .collect()
    })
}

fn pem_begin_re() -> Option<&'static Regex> {
    PEM_BEGIN_RE
        .get_or_init(|| Regex::new(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----").ok())
        .as_ref()
}

fn pem_end_re() -> Option<&'static Regex> {
    PEM_END_RE
        .get_or_init(|| Regex::new(r"-----END [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----").ok())
        .as_ref()
}

#[derive(Clone, Copy)]
struct CandidateSpan {
    replace_start: usize,
    replace_end: usize,
    replacement: &'static str,
    category: RedactionCategory,
    priority: u8,
}

#[inline]
fn is_already_redacted(val: &str) -> bool {
    val.trim().starts_with("[REDACTED")
}

#[inline]
fn is_ignorable_literal(val: &str) -> bool {
    matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "" | "true" | "false" | "null" | "none" | "nil" | "undefined"
    )
}

fn collect_allowlist_spans(input: &str, allowlist_rules: &[Regex]) -> Vec<(usize, usize)> {
    if allowlist_rules.is_empty() {
        return Vec::new();
    }
    let mut spans = Vec::new();
    for re in allowlist_rules {
        for m in re.find_iter(input) {
            if m.start() < m.end() {
                spans.push((m.start(), m.end()));
            }
        }
    }
    if spans.len() <= 1 {
        return spans;
    }
    spans.sort_unstable_by_key(|&(start, end)| (start, end));
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for (start, end) in spans {
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            if end > last.1 {
                last.1 = end;
            }
            continue;
        }
        merged.push((start, end));
    }
    merged
}

#[inline]
fn is_span_covered(merged_allow: &[(usize, usize)], start: usize, end: usize) -> bool {
    if merged_allow.is_empty() {
        return false;
    }
    let idx = merged_allow.partition_point(|&(a_start, _)| a_start <= start);
    if idx == 0 {
        return false;
    }
    let (a_start, a_end) = merged_allow[idx - 1];
    a_start <= start && end <= a_end
}

fn overlaps_any(accepted_intervals: &BTreeMap<usize, usize>, start: usize, end: usize) -> bool {
    if let Some((_, &prev_end)) = accepted_intervals.range(..=start).next_back()
        && prev_end > start
    {
        return true;
    }
    if let Some((&next_start, _)) = accepted_intervals.range(start..).next()
        && next_start < end
    {
        return true;
    }
    false
}

/// Stateless secret redactor combining Pawsh's built-in rules with optional user denylist
/// (additional secrets to scrub) and allowlist (exempted spans) regexes.
#[derive(Clone, Debug, Default)]
pub struct SecretRedactor {
    enabled: bool,
    denylist_rules: Vec<Regex>,
    allowlist_rules: Vec<Regex>,
}

impl SecretRedactor {
    /// Creates a redactor with built-in patterns plus any valid custom denylist regex patterns.
    ///
    /// Invalid custom regexes are skipped cleanly (use [`validate_custom_pattern`] or
    /// [`Self::try_with_lists`] for UI validation feedback).
    pub fn new(enabled: bool, custom_patterns: &[String]) -> Self {
        Self::with_lists_lossy(enabled, custom_patterns, &[])
    }

    /// Creates a redactor with built-in patterns plus valid user denylist and allowlist regexes,
    /// skipping invalid user regexes cleanly without panicking.
    pub fn with_lists_lossy(
        enabled: bool,
        denylist_patterns: &[String],
        allowlist_patterns: &[String],
    ) -> Self {
        let compile_lossy = |patterns: &[String]| -> Vec<Regex> {
            patterns
                .iter()
                .filter_map(|pat| {
                    let trimmed = pat.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Regex::new(trimmed).ok()
                    }
                })
                .collect()
        };
        Self {
            enabled,
            denylist_rules: compile_lossy(denylist_patterns),
            allowlist_rules: compile_lossy(allowlist_patterns),
        }
    }

    /// Strictly validates and compiles every denylist and allowlist regex pattern,
    /// returning a structured [`RedactionPatternError`] on the first invalid pattern.
    pub fn try_with_lists(
        enabled: bool,
        denylist_patterns: &[String],
        allowlist_patterns: &[String],
    ) -> Result<Self, RedactionPatternError> {
        let compile_strict = |patterns: &[String],
                              list_kind: &'static str|
         -> Result<Vec<Regex>, RedactionPatternError> {
            let mut compiled = Vec::with_capacity(patterns.len());
            for pat in patterns {
                let trimmed = pat.trim();
                if trimmed.is_empty() {
                    return Err(RedactionPatternError::EmptyPattern);
                }
                let re =
                    Regex::new(trimmed).map_err(|err| RedactionPatternError::InvalidRegex {
                        list_kind,
                        pattern: trimmed.to_string(),
                        reason: err.to_string(),
                    })?;
                compiled.push(re);
            }
            Ok(compiled)
        };

        Ok(Self {
            enabled,
            denylist_rules: compile_strict(denylist_patterns, "denylist")?,
            allowlist_rules: compile_strict(allowlist_patterns, "allowlist")?,
        })
    }

    /// Creates an enabled redactor with built-in patterns only.
    pub fn builtin_only() -> Self {
        Self::new(true, &[])
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Number of compiled custom / denylist regex rules.
    #[inline]
    pub fn custom_rule_count(&self) -> usize {
        self.denylist_rules.len()
    }

    /// Number of compiled user denylist regex rules.
    #[inline]
    pub fn denylist_rule_count(&self) -> usize {
        self.denylist_rules.len()
    }

    /// Number of compiled user allowlist regex rules.
    #[inline]
    pub fn allowlist_rule_count(&self) -> usize {
        self.allowlist_rules.len()
    }

    /// Scrubs all matching non-allowlisted secrets from `input` and returns the full
    /// [`RedactionResult`] containing sanitized text, total count, and per-category counts.
    pub fn redact_detailed(&self, input: &str) -> RedactionResult {
        if !self.enabled || input.is_empty() {
            return RedactionResult {
                text: input.to_string(),
                redacted_count: 0,
                categories: BTreeMap::new(),
            };
        }

        let merged_allow = collect_allowlist_spans(input, &self.allowlist_rules);
        let mut candidates: Vec<CandidateSpan> = Vec::new();

        for rule in builtin_rules() {
            match rule.mode {
                MatchMode::FullMatch => {
                    for m in rule.regex.find_iter(input) {
                        if m.start() >= m.end() {
                            continue;
                        }
                        if is_already_redacted(m.as_str()) {
                            continue;
                        }
                        if is_span_covered(&merged_allow, m.start(), m.end()) {
                            continue;
                        }
                        candidates.push(CandidateSpan {
                            replace_start: m.start(),
                            replace_end: m.end(),
                            replacement: rule.replacement,
                            category: rule.category,
                            priority: rule.priority,
                        });
                    }
                }
                MatchMode::CaptureGroup1 => {
                    for caps in rule.regex.captures_iter(input) {
                        let Some(val) = caps.get(1) else {
                            continue;
                        };
                        if val.start() >= val.end() {
                            continue;
                        }
                        if is_already_redacted(val.as_str()) {
                            continue;
                        }
                        if is_span_covered(&merged_allow, val.start(), val.end()) {
                            continue;
                        }
                        candidates.push(CandidateSpan {
                            replace_start: val.start(),
                            replace_end: val.end(),
                            replacement: rule.replacement,
                            category: rule.category,
                            priority: rule.priority,
                        });
                    }
                }
                MatchMode::KeyValueAssignment { skip_literals } => {
                    for caps in rule.regex.captures_iter(input) {
                        let Some(full_val) = caps.get(1) else {
                            continue;
                        };
                        let inner = caps
                            .get(2)
                            .or_else(|| caps.get(3))
                            .or_else(|| caps.get(4))
                            .unwrap_or(full_val);
                        if full_val.start() >= full_val.end() || inner.start() >= inner.end() {
                            continue;
                        }
                        let inner_str = inner.as_str();
                        if is_already_redacted(inner_str)
                            || (skip_literals && is_ignorable_literal(inner_str))
                        {
                            continue;
                        }
                        if is_span_covered(&merged_allow, full_val.start(), full_val.end())
                            || is_span_covered(&merged_allow, inner.start(), inner.end())
                        {
                            continue;
                        }
                        candidates.push(CandidateSpan {
                            replace_start: full_val.start(),
                            replace_end: full_val.end(),
                            replacement: rule.replacement,
                            category: rule.category,
                            priority: rule.priority,
                        });
                    }
                }
            }
        }

        // User-defined denylist regexes (priority 6, ahead of generic key=value fallback)
        for re in &self.denylist_rules {
            for m in re.find_iter(input) {
                if m.start() >= m.end() {
                    continue;
                }
                if is_already_redacted(m.as_str()) {
                    continue;
                }
                if is_span_covered(&merged_allow, m.start(), m.end()) {
                    continue;
                }
                candidates.push(CandidateSpan {
                    replace_start: m.start(),
                    replace_end: m.end(),
                    replacement: REDACTED_PLACEHOLDER,
                    category: RedactionCategory::Custom,
                    priority: 6,
                });
            }
        }

        if candidates.is_empty() {
            return RedactionResult {
                text: input.to_string(),
                redacted_count: 0,
                categories: BTreeMap::new(),
            };
        }

        // Resolve overlapping spans deterministically: higher priority first, then earliest start,
        // then longest span.
        candidates.sort_unstable_by_key(|c| {
            (
                c.priority,
                c.replace_start,
                Reverse(c.replace_end.saturating_sub(c.replace_start)),
            )
        });

        let mut accepted_intervals: BTreeMap<usize, usize> = BTreeMap::new();
        let mut accepted: Vec<CandidateSpan> = Vec::with_capacity(candidates.len());
        for cand in candidates {
            if !overlaps_any(&accepted_intervals, cand.replace_start, cand.replace_end) {
                accepted_intervals.insert(cand.replace_start, cand.replace_end);
                accepted.push(cand);
            }
        }

        accepted.sort_unstable_by_key(|c| c.replace_start);

        let mut out = String::with_capacity(input.len());
        let mut categories: BTreeMap<RedactionCategory, usize> = BTreeMap::new();
        let mut cursor = 0usize;
        for span in &accepted {
            if span.replace_start > cursor {
                out.push_str(&input[cursor..span.replace_start]);
            }
            out.push_str(span.replacement);
            cursor = span.replace_end;
            *categories.entry(span.category).or_insert(0) += 1;
        }
        if cursor < input.len() {
            out.push_str(&input[cursor..]);
        }

        RedactionResult {
            text: out,
            redacted_count: accepted.len(),
            categories,
        }
    }

    /// Scrubs all matching secrets from `input` and returns the sanitized string.
    pub fn redact(&self, input: &str) -> String {
        self.redact_detailed(input).text
    }

    /// Scrubs UTF-8 text inside raw output bytes (preserving non-matching ANSI sequences intact),
    /// zeroizing the temporary decoded UTF-8 buffer on drop.
    pub fn redact_bytes(&self, bytes: &[u8]) -> Vec<u8> {
        if !self.enabled || bytes.is_empty() {
            return bytes.to_vec();
        }
        let lossy = Zeroizing::new(String::from_utf8_lossy(bytes).into_owned());
        self.redact(&lossy).into_bytes()
    }
}

/// Stateful streaming redactor that also scrubs multi-line PEM private key body lines
/// arriving across separate terminal lines or raw I/O chunks.
#[derive(Clone, Debug)]
pub struct StreamingRedactor {
    inner: SecretRedactor,
    in_pem_block: bool,
}

impl StreamingRedactor {
    pub fn new(redactor: SecretRedactor) -> Self {
        Self {
            inner: redactor,
            in_pem_block: false,
        }
    }

    /// Redacts a single completed line while maintaining multi-line PEM private key block state.
    pub fn redact_line(&mut self, line: &str) -> String {
        if !self.inner.is_enabled() {
            return line.to_string();
        }
        let has_begin = pem_begin_re().is_some_and(|re| re.is_match(line));
        let has_end = pem_end_re().is_some_and(|re| re.is_match(line));

        if self.in_pem_block {
            if has_end {
                self.in_pem_block = false;
            }
            return REDACTED_PEM_PLACEHOLDER.to_string();
        }
        if has_begin {
            if !has_end {
                self.in_pem_block = true;
            }
            return self.inner.redact(line);
        }
        self.inner.redact(line)
    }

    /// Redacts an arbitrary raw terminal chunk (for `.cast` recording or raw ANSI logging),
    /// handling multi-line PEM blocks that span chunk boundaries.
    pub fn redact_chunk(&mut self, chunk: &str) -> String {
        if !self.inner.is_enabled() || chunk.is_empty() {
            return chunk.to_string();
        }
        let has_begin = pem_begin_re().is_some_and(|re| re.is_match(chunk));
        let has_end = pem_end_re().is_some_and(|re| re.is_match(chunk));

        if self.in_pem_block {
            if let Some(m) = pem_end_re().and_then(|re| re.find(chunk)) {
                self.in_pem_block = false;
                let suffix = &chunk[m.end()..];
                let mut out = String::from(REDACTED_PEM_PLACEHOLDER);
                if !suffix.is_empty() {
                    out.push_str(&self.inner.redact(suffix));
                }
                return out;
            }
            return REDACTED_PEM_PLACEHOLDER.to_string();
        }

        if has_begin
            && !has_end
            && let Some(m) = pem_begin_re().and_then(|re| re.find(chunk))
        {
            self.in_pem_block = true;
            let prefix = &chunk[..m.start()];
            let mut out = self.inner.redact(prefix);
            out.push_str(REDACTED_PEM_PLACEHOLDER);
            return out;
        }

        self.inner.redact(chunk)
    }
}

/// Validates a user-supplied redaction regex pattern (denylist or allowlist) before saving.
pub fn validate_redaction_pattern(pattern: &str) -> Result<(), RedactionPatternError> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err(RedactionPatternError::EmptyPattern);
    }
    Regex::new(trimmed)
        .map(|_| ())
        .map_err(|err| RedactionPatternError::InvalidRegex {
            list_kind: "custom",
            pattern: trimmed.to_string(),
            reason: err.to_string(),
        })
}

/// Validates a user-supplied custom redaction regex pattern, returning a human-readable error string.
pub fn validate_custom_pattern(pattern: &str) -> Result<(), String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err("pattern cannot be empty".to_string());
    }
    Regex::new(trimmed).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_rules_and_pem_markers_compile_cleanly() {
        assert_eq!(builtin_rules().len(), BUILTIN_RULE_SPECS.len());
        assert!(pem_begin_re().is_some());
        assert!(pem_end_re().is_some());
    }

    #[test]
    fn redacts_all_required_builtin_secret_types_with_accurate_counts_and_categories() {
        let redactor = SecretRedactor::builtin_only();

        // 1. AWS Access Keys (AKIA, ASIA) and Secret Access Keys
        let aws = redactor.redact_detailed(
            "export AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE\n\
             export AWS_SESSION_KEY=ASIA1234567890ABCDEF\n\
             aws_secret_access_key=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\n\
             {\"aws_session_token\": \"FwoGZXIvYXdzEBYaDExampleToken\"}",
        );
        assert!(!aws.text.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!aws.text.contains("ASIA1234567890ABCDEF"));
        assert!(!aws.text.contains("wJalrXUtnFEMI"));
        assert!(!aws.text.contains("FwoGZXIvYXdzEBYaDExampleToken"));
        assert_eq!(aws.redacted_count, 4);
        assert_eq!(aws.categories.get(&RedactionCategory::AwsKey), Some(&4));

        // 2. JWTs
        let jwt = redactor.redact_detailed(
            "jwt=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
        );
        assert!(!jwt.text.contains("dozjgNryP4J3jVmNHl0w5N"));
        assert!(jwt.text.contains("[REDACTED_JWT]"));
        assert_eq!(jwt.redacted_count, 1);
        assert_eq!(jwt.categories.get(&RedactionCategory::Jwt), Some(&1));

        // 3. Key=value, JSON, and YAML secret assignments
        let kv = redactor.redact_detailed(
            "password=SuperSecret123! passwd=PasswdVal9 pwd=PwdVal8\n\
             {\"secret\": \"JsonSecret42\", \"token\": \"JsonTok99\", \"api_key\": \"JsonKey77\"}\n\
             yaml_block:\n  api_key: YamlKey123\n  password: 'YamlPass456'\n  require_password: false",
        );
        for leaked in [
            "SuperSecret123",
            "PasswdVal9",
            "PwdVal8",
            "JsonSecret42",
            "JsonTok99",
            "JsonKey77",
            "YamlKey123",
            "YamlPass456",
        ] {
            assert!(!kv.text.contains(leaked), "secret leaked: {leaked}");
        }
        assert!(kv.text.contains("password=[REDACTED]"));
        assert!(kv.text.contains("passwd=[REDACTED]"));
        assert!(kv.text.contains("pwd=[REDACTED]"));
        assert!(kv.text.contains("\"secret\": [REDACTED]"));
        assert!(kv.text.contains("\"token\": [REDACTED]"));
        assert!(kv.text.contains("\"api_key\": [REDACTED]"));
        assert!(kv.text.contains("api_key: [REDACTED]"));
        // Boolean literal is not treated as a secret
        assert!(kv.text.contains("require_password: false"));
        assert_eq!(kv.redacted_count, 8);
        assert_eq!(
            kv.categories.get(&RedactionCategory::GenericSecret),
            Some(&8)
        );

        // 4. PEM private key blocks
        let pem = redactor.redact_detailed(
            "key:\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU=\nline2secret\n-----END OPENSSH PRIVATE KEY-----\ndone",
        );
        assert!(!pem.text.contains("b3BlbnNzaC1rZXktdjE"));
        assert!(!pem.text.contains("line2secret"));
        assert_eq!(pem.text, "key:\n[REDACTED_PEM_PRIVATE_KEY]\ndone");
        assert_eq!(pem.redacted_count, 1);
        assert_eq!(
            pem.categories.get(&RedactionCategory::PemPrivateKey),
            Some(&1)
        );

        // 5. GitHub tokens (all prefixes)
        let gh = redactor.redact_detailed(
            "ghp_1234567890abcdefghij1234567890 \
             gho_1234567890abcdefghij1234567890 \
             ghu_1234567890abcdefghij1234567890 \
             ghs_1234567890abcdefghij1234567890 \
             ghr_1234567890abcdefghij1234567890 \
             github_pat_11AAAAAA0123456789_abcdefghijklmnop",
        );
        assert!(!gh.text.contains("1234567890abcdef"));
        assert!(!gh.text.contains("github_pat_"));
        assert_eq!(gh.redacted_count, 6);
        assert_eq!(gh.categories.get(&RedactionCategory::GitHubToken), Some(&6));

        // 6. Slack tokens (all prefixes)
        let slack = redactor.redact_detailed(
            "xoxb-111111111111-222222222222-abcdefghijklmnop \
             xoxp-111111111111-222222222222-abcdefghijklmnop \
             xoxa-2-111111111111-abcdefghij \
             xoxr-111111111111-abcdefghij \
             xoxs-111111111111-abcdefghij",
        );
        assert!(!slack.text.contains("xoxb-"));
        assert!(!slack.text.contains("xoxp-"));
        assert!(!slack.text.contains("xoxa-"));
        assert!(!slack.text.contains("xoxr-"));
        assert!(!slack.text.contains("xoxs-"));
        assert_eq!(slack.redacted_count, 5);
        assert_eq!(
            slack.categories.get(&RedactionCategory::SlackToken),
            Some(&5)
        );

        // 7. OpenAI, Anthropic, and Gemini API keys
        let api_keys = redactor.redact_detailed(
            "sk-1234567890abcdefghijklmnop \
             sk-proj-1234567890abcdefghijklmnop \
             sk-ant-api03-1234567890abcdefghijklmnop \
             sk-ant-1234567890abcdefghijklmnop \
             AIzaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGewQe",
        );
        assert!(!api_keys.text.contains("1234567890abcdef"));
        assert!(!api_keys.text.contains("AIzaSy"));
        assert_eq!(api_keys.redacted_count, 5);
        assert_eq!(
            api_keys.categories.get(&RedactionCategory::ApiKey),
            Some(&5)
        );

        // 8. HTTP Authorization: Bearer and Basic headers
        let http_auth = redactor.redact_detailed(
            "curl -H \"Authorization: Bearer tok_live_9876543210\" \\\n\
             -H \"Authorization: Basic YWRtaW46c3VwZXJzZWNyZXQ=\" https://api.example.com",
        );
        assert!(!http_auth.text.contains("tok_live_9876543210"));
        assert!(!http_auth.text.contains("YWRtaW46c3VwZXJzZWNyZXQ="));
        assert!(
            http_auth
                .text
                .contains("Authorization: Bearer [REDACTED_TOKEN]")
        );
        assert!(
            http_auth
                .text
                .contains("Authorization: Basic [REDACTED_TOKEN]")
        );
        assert_eq!(http_auth.redacted_count, 2);
        assert_eq!(
            http_auth.categories.get(&RedactionCategory::HttpAuthHeader),
            Some(&2)
        );

        // 9. Database connection strings with embedded credentials (preserving host & db)
        let db = redactor.redact_detailed(
            "DATABASE_URL=postgres://admin:S3cr3tP4ss@db.prod.internal:5432/orders\n\
             REDIS_URL=redis://:RedisPass99@10.0.0.5:6379/0\n\
             JDBC=jdbc:postgresql://svc:JdbcPass77@pg.internal:5432/app\n\
             SAFE=https://example.com:8080/users/alice@example.com",
        );
        assert!(!db.text.contains("S3cr3tP4ss"));
        assert!(!db.text.contains("RedisPass99"));
        assert!(!db.text.contains("JdbcPass77"));
        assert!(
            db.text
                .contains("postgres://admin:[REDACTED]@db.prod.internal:5432/orders")
        );
        assert!(db.text.contains("redis://:[REDACTED]@10.0.0.5:6379/0"));
        assert!(
            db.text
                .contains("jdbc:postgresql://svc:[REDACTED]@pg.internal:5432/app")
        );
        // Non-credential URL containing port and email in path must remain untouched!
        assert!(
            db.text
                .contains("https://example.com:8080/users/alice@example.com")
        );
        assert_eq!(db.redacted_count, 3);
        assert_eq!(
            db.categories.get(&RedactionCategory::ConnectionString),
            Some(&3)
        );
    }

    #[test]
    fn redaction_is_strictly_idempotent_across_all_categories() {
        let redactor = SecretRedactor::builtin_only();
        let sample = "AKIAIOSFODNN7EXAMPLE \
            Authorization: Bearer tok_abcdef123456 \
            Authorization: Basic dXNlcjpwYXNz \
            postgres://admin:secret@db.local:5432/app \
            password=hunter2 \
            ghp_1234567890abcdefghij1234567890 \
            xoxb-111111111111-abcdefghij \
            sk-proj-1234567890abcdefghijklmnop \
            eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcDEF123456 \
            -----BEGIN RSA PRIVATE KEY-----\nBODY\n-----END RSA PRIVATE KEY-----";
        let first = redactor.redact_detailed(sample);
        assert!(first.redacted_count >= 10);
        let second = redactor.redact_detailed(&first.text);
        assert_eq!(second.text, first.text);
        assert_eq!(second.redacted_count, 0);
        assert!(second.categories.is_empty());
    }

    #[test]
    fn denylist_adds_custom_redactions_and_allowlist_exempts_safe_matches() {
        let redactor = SecretRedactor::try_with_lists(
            true,
            &[r"CORP_INTERNAL_[A-Z0-9]{6}".to_string()],
            &[
                r"AKIAIOSFODNN7EXAMPLE".to_string(),
                r"dummy_local_pass".to_string(),
                r"CORP_INTERNAL_SAFE01".to_string(),
            ],
        )
        .expect("valid lists");

        let input = "docs_aws=AKIAIOSFODNN7EXAMPLE real_aws=AKIA9999888877776666 \
                     dev_cfg password=\"dummy_local_pass\" prod_cfg password=\"RealProdPass9!\" \
                     ok=CORP_INTERNAL_SAFE01 tag=CORP_INTERNAL_LIVE99";
        let res = redactor.redact_detailed(input);

        // Allowlisted items preserved intact
        assert!(res.text.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(res.text.contains("password=\"dummy_local_pass\""));
        assert!(res.text.contains("CORP_INTERNAL_SAFE01"));

        // Non-allowlisted secrets + denylist custom token scrubbed
        assert!(!res.text.contains("AKIA9999888877776666"));
        assert!(!res.text.contains("RealProdPass9!"));
        assert!(!res.text.contains("CORP_INTERNAL_LIVE99"));
        assert!(res.text.contains("[REDACTED_AWS_KEY]"));
        assert!(res.text.contains("prod_cfg password=[REDACTED]"));
        assert!(res.text.contains("tag=[REDACTED]"));
        assert_eq!(res.redacted_count, 3);
        assert_eq!(res.categories.get(&RedactionCategory::AwsKey), Some(&1));
        assert_eq!(
            res.categories.get(&RedactionCategory::GenericSecret),
            Some(&1)
        );
        assert_eq!(res.categories.get(&RedactionCategory::Custom), Some(&1));
    }

    #[test]
    fn invalid_user_regexes_surface_errors_cleanly_and_never_panic() {
        assert!(matches!(
            validate_redaction_pattern("   "),
            Err(RedactionPatternError::EmptyPattern)
        ));
        assert!(matches!(
            validate_redaction_pattern("[unclosed"),
            Err(RedactionPatternError::InvalidRegex { .. })
        ));
        assert!(validate_custom_pattern("[unclosed").is_err());
        assert!(validate_custom_pattern("").is_err());

        let bad_deny = SecretRedactor::try_with_lists(true, &["(unclosed".to_string()], &[]);
        assert!(matches!(
            bad_deny,
            Err(RedactionPatternError::InvalidRegex {
                list_kind: "denylist",
                ..
            })
        ));

        let bad_allow = SecretRedactor::try_with_lists(true, &[], &["*invalid".to_string()]);
        assert!(matches!(
            bad_allow,
            Err(RedactionPatternError::InvalidRegex {
                list_kind: "allowlist",
                ..
            })
        ));

        // Lossy constructor skips invalid patterns while keeping valid ones active.
        let lossy = SecretRedactor::with_lists_lossy(
            true,
            &["[bad".to_string(), r"CUSTOM_[0-9]{4}".to_string()],
            &["(also-bad".to_string(), r"CUSTOM_0000".to_string()],
        );
        assert_eq!(lossy.denylist_rule_count(), 1);
        assert_eq!(lossy.allowlist_rule_count(), 1);
        let res = lossy.redact_detailed("a=CUSTOM_0000 b=CUSTOM_9999");
        assert_eq!(res.text, "a=CUSTOM_0000 b=[REDACTED]");
        assert_eq!(res.redacted_count, 1);
    }

    #[test]
    fn streaming_redactor_scrubs_multiline_pem_and_chunks() {
        let redactor = SecretRedactor::new(true, &[r"INTERNAL_TOKEN_[A-Z0-9]{8}".to_string()]);
        let mut stream = StreamingRedactor::new(redactor);

        assert_eq!(
            stream.redact_line("-----BEGIN RSA PRIVATE KEY-----"),
            REDACTED_PEM_PLACEHOLDER
        );
        assert_eq!(
            stream.redact_line("MIIEpAIBAAKCAQEA7V1nSecretKeyMaterialLine1"),
            REDACTED_PEM_PLACEHOLDER
        );
        assert_eq!(
            stream.redact_line("-----END RSA PRIVATE KEY-----"),
            REDACTED_PEM_PLACEHOLDER
        );
        assert_eq!(
            stream.redact_line("connected with INTERNAL_TOKEN_ABCD1234 ok"),
            "connected with [REDACTED] ok"
        );

        let mut chunk_stream = StreamingRedactor::new(SecretRedactor::builtin_only());
        assert_eq!(
            chunk_stream.redact_chunk("prefix -----BEGIN PRIVATE KEY-----\nsecret1"),
            "prefix [REDACTED_PEM_PRIVATE_KEY]"
        );
        assert_eq!(
            chunk_stream.redact_chunk("secret2\n-----END PRIVATE KEY----- after"),
            "[REDACTED_PEM_PRIVATE_KEY] after"
        );
    }
}
