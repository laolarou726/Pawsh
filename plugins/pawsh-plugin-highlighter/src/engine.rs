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

fn deserialize_group_selector<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct GroupSelectorVisitor;

    impl serde::de::Visitor<'_> for GroupSelectorVisitor {
        type Value = String;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a capture group name or 1-based index")
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }

        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
            Ok(v)
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
            if v >= 0 {
                Ok(v.to_string())
            } else {
                Ok(String::new())
            }
        }
    }

    deserializer.deserialize_any(GroupSelectorVisitor)
}

/// Per-capture-group style override for [`RuleKind::Regex`] rules.
///
/// Enables section coloring where different capture groups within a single regex match
/// receive distinct colors and text attributes (for example, Linux `drwxr-xr-x` or
/// PowerShell `dar--l` permission flags).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureGroupStyle {
    /// Capture group selector:
    /// - A named capture group (e.g. `"owner"`, `"dir"`), which also automatically matches
    ///   alternation variants named `"<name>_<digits>"` (e.g. `"owner_2"`).
    /// - A 1-based capture group index (e.g. `"1"`, `"2"`).
    /// - A comma-separated list of names and/or indices sharing this style (e.g. `"1,4"`).
    #[serde(deserialize_with = "deserialize_group_selector")]
    pub group: String,
    pub fg: Option<RgbColor>,
    pub bg: Option<RgbColor>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl Default for CaptureGroupStyle {
    fn default() -> Self {
        Self {
            group: "1".to_string(),
            fg: Some(RgbColor::new(56, 189, 248)),
            bg: None,
            bold: false,
            italic: false,
            underline: false,
        }
    }
}

impl CaptureGroupStyle {
    /// Creates a new capture-group style targeting `group`.
    pub fn new(
        group: impl Into<String>,
        fg: Option<RgbColor>,
        bg: Option<RgbColor>,
        bold: bool,
        italic: bool,
        underline: bool,
    ) -> Self {
        Self {
            group: group.into(),
            fg,
            bg,
            bold,
            italic,
            underline,
        }
    }

    /// Extracts the compact [`HighlightStyle`] applied to this capture group's matched span.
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
    /// Optional per-capture-group style overrides for [`RuleKind::Regex`] rules.
    ///
    /// When empty, the entire match (or `(?P<hl>...)` span) uses the rule's base style with
    /// zero capture-group overhead. When non-empty, each configured capture group emits its own
    /// non-overlapping [`HighlightSpan`], while unmatched bytes inside the overall match fall
    /// back to the rule's base style (or remain unstyled if the base style is empty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_styles: Vec<CaptureGroupStyle>,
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
            group_styles: Vec::new(),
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

    /// Returns `true` when this regex rule has at least one capture-group entry with a
    /// non-empty visual style.
    #[inline]
    pub fn has_active_group_styles(&self) -> bool {
        self.kind == RuleKind::Regex
            && self
                .group_styles
                .iter()
                .any(|gs| !gs.group.trim().is_empty() && !gs.style().is_empty())
    }
}

/// Current built-in preset schema version used to migrate legacy saved user configs cleanly.
pub const CURRENT_BUILTIN_VERSION: u32 = 3;

const fn legacy_builtin_version() -> u32 {
    0
}

// Legacy v1 patterns recognized by `HighlighterConfig::migrate_builtins()` so unmodified
// built-in rules in existing users' saved configs upgrade seamlessly without overwriting
// user-customized rules.
const LEGACY_HTTP_5XX_PATTERN: &str = r"\b5[0-9]{2}\b";
const LEGACY_HTTP_4XX_PATTERN: &str = r"\b4[0-9]{2}\b";
const LEGACY_HTTP_2XX_PATTERN: &str = r"\b2[0-9]{2}\b";
const LEGACY_URL_PATTERN: &str = r#"https?://[^\s"'<>)\]]+"#;
const LEGACY_IPV4_PATTERN: &str = r"\b(?:(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)\.){3}(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)\b";
const LEGACY_UUID_PATTERN: &str =
    r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b";
const LEGACY_TIMESTAMP_PATTERN: &str =
    r"\b\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2})?\b";
const LEGACY_GIT_HUNK_PATTERN: &str = r"^@@\s+-\d+(?:,\d+)?\s+\+\d+(?:,\d+)?\s+@@.*$";
const LEGACY_GIT_ADDED_PATTERN: &str = r"^\+(?:[^+].*)?$";
const LEGACY_GIT_REMOVED_PATTERN: &str = r"^-(?:[^-].*)?$";

// Curated built-in regex patterns.
// Rules using boundary context wrap the highlighted token in `(?P<hl>...)` so Rust's linear-time
// `regex` engine enforces exact non-overlapping boundaries without lookaround or highlighting
// surrounding delimiters.

const HTTP_5XX_PATTERN: &str = r"(?:^|[^0-9A-Za-z_.\-/:#+])(?P<hl>50[0-9]|51[01]|52[0-9]|530|59[89])(?:$|[^0-9A-Za-z_.\-/:#%])";
const HTTP_4XX_PATTERN: &str = r"(?:^|[^0-9A-Za-z_.\-/:#+])(?P<hl>40[0-9]|41[0-8]|42[1-689]|431|451|499)(?:$|[^0-9A-Za-z_.\-/:#%])";
const HTTP_2XX_PATTERN: &str =
    r"(?:^|[^0-9A-Za-z_.\-/:#+])(?P<hl>20[0-8]|226)(?:$|[^0-9A-Za-z_.\-/:#%])";

const URL_PATTERN: &str = r#"(?:https?|wss?|s?ftp|ssh)://(?:\[[0-9A-Fa-f:.%]+\](?::\d{1,5})?(?:/[^\s"'<>)\]]*[^\s"'<>)\],.;:]|/)?|[^\s"'<>)\]]*[^\s"'<>)\],.;:])"#;

const IPV4_PATTERN: &str = concat!(
    r"(?:^|[^0-9A-Za-z.])(?P<hl>",
    r"(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)",
    r"(?:/(?:3[0-2]|[12]\d|\d)",
    r"|:(?:6553[0-5]|655[0-2]\d|65[0-4]\d{2}|6[0-4]\d{3}|[1-5]\d{4}|[1-9]\d{0,3}|0))?",
    r")(?:$|[^0-9A-Za-z.:/]|[:/](?:$|[^0-9]))",
);

macro_rules! ipv6_core {
    () => {
        concat!(
            r"(?:[0-9A-Fa-f]{1,4}:){7}[0-9A-Fa-f]{1,4}",
            r"|(?:[0-9A-Fa-f]{1,4}:){6}(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)",
            r"|(?:[0-9A-Fa-f]{1,4}:){5}:(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)",
            r"|(?:[0-9A-Fa-f]{1,4}:){4}:(?:[0-9A-Fa-f]{1,4}:)?(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)",
            r"|(?:[0-9A-Fa-f]{1,4}:){3}:(?:[0-9A-Fa-f]{1,4}:){0,2}(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)",
            r"|(?:[0-9A-Fa-f]{1,4}:){2}:(?:[0-9A-Fa-f]{1,4}:){0,3}(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)",
            r"|[0-9A-Fa-f]{1,4}::(?:[0-9A-Fa-f]{1,4}:){0,4}(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)",
            r"|::(?:[0-9A-Fa-f]{1,4}:){0,5}(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)",
            r"|(?:[0-9A-Fa-f]{1,4}:){7}:",
            r"|(?:[0-9A-Fa-f]{1,4}:){6}:[0-9A-Fa-f]{1,4}?",
            r"|(?:[0-9A-Fa-f]{1,4}:){5}:(?:[0-9A-Fa-f]{1,4}(?::[0-9A-Fa-f]{1,4})?)?",
            r"|(?:[0-9A-Fa-f]{1,4}:){4}:(?:[0-9A-Fa-f]{1,4}(?::[0-9A-Fa-f]{1,4}){0,2})?",
            r"|(?:[0-9A-Fa-f]{1,4}:){3}:(?:[0-9A-Fa-f]{1,4}(?::[0-9A-Fa-f]{1,4}){0,3})?",
            r"|(?:[0-9A-Fa-f]{1,4}:){2}:(?:[0-9A-Fa-f]{1,4}(?::[0-9A-Fa-f]{1,4}){0,4})?",
            r"|[0-9A-Fa-f]{1,4}::(?:[0-9A-Fa-f]{1,4}(?::[0-9A-Fa-f]{1,4}){0,5})?",
            r"|::[0-9A-Fa-f]{1,4}(?::[0-9A-Fa-f]{1,4}){0,6}",
        )
    };
}

const IPV6_PATTERN: &str = concat!(
    r"(?:^|[^0-9A-Za-z_:.])(?P<hl_b>",
    r"\[(?:",
    ipv6_core!(),
    r"|::)(?:%[0-9A-Za-z](?:[0-9A-Za-z._-]*[0-9A-Za-z])?)?\]",
    r"(?::(?:6553[0-5]|655[0-2]\d|65[0-4]\d{2}|6[0-4]\d{3}|[1-5]\d{4}|[1-9]\d{0,3}|0))?",
    r")(?:$|[^0-9A-Za-z_.:/]|[:/](?:$|[^0-9A-Za-z:]))",
    r"|(?:^|[^0-9A-Za-z_:.\[])(?P<hl_u>(?:",
    ipv6_core!(),
    r")(?:%[0-9A-Za-z](?:[0-9A-Za-z._-]*[0-9A-Za-z])?)?",
    r"(?:/(?:12[0-8]|1[01]\d|[1-9]?\d))?",
    r"|::/(?:12[0-8]|1[01]\d|[1-9]?\d)",
    r")(?:$|[^0-9A-Za-z_.:/\]]|[:/](?:$|[^0-9A-Za-z:]))",
);

const MAC_PATTERN: &str =
    r"(?:^|[^0-9A-Za-z_:-])(?P<hl>(?:[0-9A-Fa-f]{2}:){5}[0-9A-Fa-f]{2})(?:$|[^0-9A-Za-z_:-])";

const ISO_TIMESTAMP_PATTERN: &str = concat!(
    r"(?:^|[^0-9A-Za-z])(?P<hl>",
    r"(?:19|20)\d{2}(?:",
    r"-(?:(?:0[13578]|1[02])-(?:0[1-9]|[12]\d|3[01])|(?:0[469]|11)-(?:0[1-9]|[12]\d|30)|02-(?:0[1-9]|[12]\d))",
    r"|/(?:(?:0?[13578]|1[02])/(?:0?[1-9]|[12]\d|3[01])|(?:0?[469]|11)/(?:0?[1-9]|[12]\d|30)|0?2/(?:0?[1-9]|[12]\d))",
    r")[Tt ](?:[01]\d|2[0-3]):[0-5]\d:[0-5]\d(?:[.,]\d{1,9})?",
    r"(?:[Zz]|[+-](?:[01]\d|2[0-3]):?[0-5]\d)?",
    r")(?:$|[^0-9A-Za-z])",
);

const NUMERIC_DATE_PATTERN: &str = concat!(
    r"(?:^|[^0-9A-Za-z])(?P<hl>",
    r"(?:19|20)\d{2}(?:",
    r"-(?:(?:0[13578]|1[02])-(?:0[1-9]|[12]\d|3[01])|(?:0[469]|11)-(?:0[1-9]|[12]\d|30)|02-(?:0[1-9]|[12]\d))",
    r"|/(?:(?:0?[13578]|1[02])/(?:0?[1-9]|[12]\d|3[01])|(?:0?[469]|11)/(?:0?[1-9]|[12]\d|30)|0?2/(?:0?[1-9]|[12]\d))",
    r"))(?:$|[^0-9A-Za-z])",
);

const COMPACT_DATE_PATTERN: &str = concat!(
    r"(?:^|[^0-9A-Za-z])(?P<hl>",
    r"(?:19|20)\d{2}(?:(?:0[13578]|1[02])(?:0[1-9]|[12]\d|3[01])|(?:0[469]|11)(?:0[1-9]|[12]\d|30)|02(?:0[1-9]|[12]\d))",
    r")(?:$|[^0-9A-Za-z])",
);

const MONTH_NAME_DATE_PATTERN: &str = concat!(
    r"(?:^|[^0-9A-Za-z])(?P<hl>",
    // Day-first with mandatory 4-digit year (e.g. `28 Dec 2026`, `15-Mar-2026`, `Mon, 28 Dec 2026 20:45:09 GMT`, `28/Dec/2026:20:45:09 +0000`)
    r"(?:(?:Mon(?:day)?|Tue(?:s(?:day)?)?|Wed(?:nesday)?|Thu(?:rs(?:day)?)?|Fri(?:day)?|Sat(?:urday)?|Sun(?:day)?),? +)?",
    r"(?:3[01]|[12]\d|0?[1-9])(?:",
    r" +(?:Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|Jun(?:e)?|Jul(?:y)?|Aug(?:ust)?|Sep(?:t(?:ember)?)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?),? +",
    r"|-(?:Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|Jun(?:e)?|Jul(?:y)?|Aug(?:ust)?|Sep(?:t(?:ember)?)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)-",
    r"|/(?:Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|Jun(?:e)?|Jul(?:y)?|Aug(?:ust)?|Sep(?:t(?:ember)?)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)/",
    r")(?:19|20)\d{2}",
    r"(?:(?:[:T]| +)(?:[01]\d|2[0-3]):[0-5]\d(?::[0-5]\d)?(?: +(?:(?-i:UTC|GMT|[ECMP][SD]T|CET|CEST|BST|IST|JST|KST|CST|HKT|SGT|AEST|AEDT|NZST|NZDT)|[+-](?:[01]\d|2[0-3]):?[0-5]\d))?)?",
    // Month-first space-separated (e.g. `Mon Dec 28 20:45:09 2026`, `Mon Dec 28 20:45:09 2026 +0800`, `Dec 28 20:45`, `Dec 28, 2026`, `Dec 28`, `MAR 15`, `JUN 04`)
    r"|(?:(?:Mon(?:day)?|Tue(?:s(?:day)?)?|Wed(?:nesday)?|Thu(?:rs(?:day)?)?|Fri(?:day)?|Sat(?:urday)?|Sun(?:day)?),? +)?",
    r"(?:Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|Jun(?:e)?|Jul(?:y)?|Aug(?:ust)?|Sep(?:t(?:ember)?)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)",
    r" +(?:3[01]|[12]\d|0?[1-9])(?:",
    r"(?:, *| +)(?:19|20)\d{2}(?: +(?:[01]\d|2[0-3]):[0-5]\d(?::[0-5]\d)?(?: +(?:(?-i:UTC|GMT|[ECMP][SD]T|CET|CEST|BST|IST|JST|KST|CST|HKT|SGT|AEST|AEDT|NZST|NZDT)|[+-](?:[01]\d|2[0-3]):?[0-5]\d))?)?",
    r"| +(?:[01]\d|2[0-3]):[0-5]\d(?::[0-5]\d)?(?: +(?:(?-i:UTC|GMT|[ECMP][SD]T|CET|CEST|BST|IST|JST|KST|CST|HKT|SGT|AEST|AEDT|NZST|NZDT)|[+-](?:[01]\d|2[0-3]):?[0-5]\d))?(?: +(?:19|20)\d{2}(?: +(?:(?-i:UTC|GMT|[ECMP][SD]T|CET|CEST|BST|IST|JST|KST|CST|HKT|SGT|AEST|AEDT|NZST|NZDT)|[+-](?:[01]\d|2[0-3]):?[0-5]\d))?)?",
    r")?",
    // Month-first hyphenated with mandatory year (e.g. `Dec-28-2026`)
    r"|(?:Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|Jun(?:e)?|Jul(?:y)?|Aug(?:ust)?|Sep(?:t(?:ember)?)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)-(?:3[01]|[12]\d|0?[1-9])-(?:19|20)\d{2}(?: +(?:[01]\d|2[0-3]):[0-5]\d(?::[0-5]\d)?(?: +(?:(?-i:UTC|GMT|[ECMP][SD]T|CET|CEST|BST|IST|JST|KST|CST|HKT|SGT|AEST|AEDT|NZST|NZDT)|[+-](?:[01]\d|2[0-3]):?[0-5]\d))?)?",
    r")(?:$|[^0-9A-Za-z])",
);

const LEGACY_V2_UNIX_PERM_PATTERN: &str = concat!(
    r"(?:^|[\s(\[\x22'|,:;=])(?P<hl>(?:",
    r"[dlcbpsD][r-][w-][xsS-][r-][w-][xsS-][r-][w-][xtT-]",
    r"|-(?:r[w-][xsS-]|-w[xsS-]|--[xsS])[r-][w-][xsS-][r-][w-][xtT-]",
    r"|----(?:r[w-][xsS-]|-w[xsS-]|--[xsS])[r-][w-][xtT-]",
    r"|-------(?:r[w-][xtT-]|-w[xtT-]|--[xtT])",
    r")[@+.]?)(?:$|[\s)\]\x22'|,;])",
);

const LEGACY_V2_POWERSHELL_MODE_PATTERN: &str = concat!(
    r"(?:^|[\s(\[\x22'|,:;=])(?P<hl>(?:",
    r"[dl][a-][r-][h-][s-][l-]",
    r"|-a[r-][h-][s-][l-]",
    r"|--r[h-][s-][l-]",
    r"|---h[s-][l-]",
    r"|----s[l-]",
    r"|-----l",
    r"))(?:$|[\s)\]\x22'|,;])",
);

const LEGACY_V2_PERM_ORANGE: RgbColor = RgbColor::new(251, 146, 60);
const PERM_DASH_SLATE: RgbColor = RgbColor::new(148, 163, 184);

// Section-colored Unix / Linux `ls -l` permissions:
// - `dir` (`d`), `link` (`l`), `special` (`c`/`b`/`p`/`s`/`D`) file-type indicators
// - `owner`, `group`, `other` active permission triads (empty `---` triads & `-` type fall back to muted slate)
// - optional `acl` (`@`, `+`, `.`) extended-attribute / ACL / SELinux indicator
const UNIX_PERM_PATTERN: &str = concat!(
    r"(?:^|[\s(\[\x22'|,:;=])(?P<hl>(?:",
    r"(?:(?P<dir>d)|(?P<link>l)|(?P<special>[cbpsD]))(?:(?P<owner>r[w-][xsS-]|-w[xsS-]|--[xsS])|---)(?:(?P<group>r[w-][xsS-]|-w[xsS-]|--[xsS])|---)(?:(?P<other>r[w-][xtT-]|-w[xtT-]|--[xtT])|---)",
    r"|-(?P<owner_2>r[w-][xsS-]|-w[xsS-]|--[xsS])(?:(?P<group_2>r[w-][xsS-]|-w[xsS-]|--[xsS])|---)(?:(?P<other_2>r[w-][xtT-]|-w[xtT-]|--[xtT])|---)",
    r"|----(?P<group_3>r[w-][xsS-]|-w[xsS-]|--[xsS])(?:(?P<other_3>r[w-][xtT-]|-w[xtT-]|--[xtT])|---)",
    r"|-------(?P<other_4>r[w-][xtT-]|-w[xtT-]|--[xtT])",
    r")(?P<acl>[@+.])?)(?:$|[\s)\]\x22'|,;])",
);

// Section-colored PowerShell `Get-ChildItem` 6-flag mode (`[dl-][a-][r-][h-][s-][l-]`):
// - `dir` (`d`), `link` (`l` in slot 1 or 6), `arc` (`a`), `ro` (`r`), `hid` (`h`), `sys` (`s`)
// - unset `-` slots fall back to the rule's muted slate base color
const POWERSHELL_MODE_PATTERN: &str = concat!(
    r"(?:^|[\s(\[\x22'|,:;=])(?P<hl>(?:",
    r"(?:(?P<dir>d)|(?P<link>l))(?:(?P<arc>a)|-)(?:(?P<ro>r)|-)(?:(?P<hid>h)|-)(?:(?P<sys>s)|-)(?:(?P<link_2>l)|-)",
    r"|-(?P<arc_2>a)(?:(?P<ro_2>r)|-)(?:(?P<hid_2>h)|-)(?:(?P<sys_2>s)|-)(?:(?P<link_3>l)|-)",
    r"|--(?P<ro_3>r)(?:(?P<hid_3>h)|-)(?:(?P<sys_3>s)|-)(?:(?P<link_4>l)|-)",
    r"|---(?P<hid_4>h)(?:(?P<sys_4>s)|-)(?:(?P<link_5>l)|-)",
    r"|----(?P<sys_5>s)(?:(?P<link_6>l)|-)",
    r"|-----(?P<link_7>l)",
    r"))(?:$|[\s)\]\x22'|,;])",
);

fn unix_perm_group_styles() -> Vec<CaptureGroupStyle> {
    vec![
        CaptureGroupStyle::new(
            "dir",
            Some(RgbColor::new(56, 189, 248)),
            None,
            true,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "link",
            Some(RgbColor::new(34, 211, 238)),
            None,
            true,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "special",
            Some(RgbColor::new(244, 114, 182)),
            None,
            true,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "owner",
            Some(RgbColor::new(74, 222, 128)),
            None,
            false,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "group",
            Some(RgbColor::new(251, 191, 36)),
            None,
            false,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "other",
            Some(RgbColor::new(251, 146, 60)),
            None,
            false,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "acl",
            Some(RgbColor::new(167, 139, 250)),
            None,
            true,
            false,
            false,
        ),
    ]
}

fn powershell_mode_group_styles() -> Vec<CaptureGroupStyle> {
    vec![
        CaptureGroupStyle::new(
            "dir",
            Some(RgbColor::new(56, 189, 248)),
            None,
            true,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "link",
            Some(RgbColor::new(34, 211, 238)),
            None,
            true,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "arc",
            Some(RgbColor::new(74, 222, 128)),
            None,
            false,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "ro",
            Some(RgbColor::new(251, 191, 36)),
            None,
            false,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "hid",
            Some(RgbColor::new(167, 139, 250)),
            None,
            false,
            false,
            false,
        ),
        CaptureGroupStyle::new(
            "sys",
            Some(RgbColor::new(248, 113, 113)),
            None,
            true,
            false,
            false,
        ),
    ]
}

const GIT_ADDED_PATTERN: &str = r"^\+(?:[^+\-=].*|[\-=][^\-=+].*)$";
const GIT_REMOVED_PATTERN: &str =
    r"^-(?:[^\-ar]|a(?:[^r\-]|$)|r(?:[^w\-]|$)|a[r\-](?:[^h\-]|$)|r[w\-](?:[^xsS\-]|$)).*$";

/// Curated built-in rule preset packs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PresetGroup {
    LogLevels,
    HttpStatus,
    NetworkAndIds,
    DatesAndTimes,
    FilePermissions,
    GitDiff,
}

impl PresetGroup {
    pub const ALL: [Self; 6] = [
        Self::LogLevels,
        Self::HttpStatus,
        Self::NetworkAndIds,
        Self::DatesAndTimes,
        Self::FilePermissions,
        Self::GitDiff,
    ];

    /// Whether rules in this preset group are enabled by default in fresh configurations.
    ///
    /// `GitDiff` is opt-in because modern `git diff` already emits ANSI colors and whole-line
    /// `^+`/`^-` heuristics otherwise collide with normal shell output (lists, flags, prompts).
    #[inline]
    pub const fn enabled_by_default(self) -> bool {
        !matches!(self, Self::GitDiff)
    }

    pub const fn i18n_key(self) -> &'static str {
        self.msg_key().key()
    }

    #[inline]
    pub const fn msg_key(self) -> HighlighterKey {
        match self {
            Self::LogLevels => HighlighterKey::PresetLogLevels,
            Self::HttpStatus => HighlighterKey::PresetHttpStatus,
            Self::NetworkAndIds => HighlighterKey::PresetNetworkIds,
            Self::DatesAndTimes => HighlighterKey::PresetDatesTimes,
            Self::FilePermissions => HighlighterKey::PresetFilePermissions,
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
                HTTP_5XX_PATTERN,
                false,
                false,
                Some(RgbColor::new(248, 113, 113)),
                None,
                true,
                false,
                false,
                80,
            ),
            re_rule(
                "preset.http.4xx",
                "HTTP 4xx",
                HTTP_4XX_PATTERN,
                false,
                false,
                Some(RgbColor::new(251, 191, 36)),
                None,
                true,
                false,
                false,
                82,
            ),
            re_rule(
                "preset.http.2xx",
                "HTTP 2xx",
                HTTP_2XX_PATTERN,
                false,
                false,
                Some(RgbColor::new(52, 211, 153)),
                None,
                false,
                false,
                false,
                84,
            ),
        ],
        PresetGroup::NetworkAndIds => vec![
            re_rule(
                "preset.net.url",
                "URL",
                URL_PATTERN,
                false,
                false,
                Some(RgbColor::new(34, 211, 238)),
                None,
                false,
                false,
                true,
                50,
            ),
            re_rule(
                "preset.net.uuid",
                "UUID",
                LEGACY_UUID_PATTERN,
                false,
                false,
                Some(RgbColor::new(129, 140, 248)),
                None,
                false,
                false,
                false,
                55,
            ),
            re_rule(
                "preset.net.ipv6",
                "IPv6",
                IPV6_PATTERN,
                false,
                false,
                Some(RgbColor::new(45, 212, 191)),
                None,
                false,
                false,
                false,
                60,
            ),
            re_rule(
                "preset.net.ipv4",
                "IPv4",
                IPV4_PATTERN,
                false,
                false,
                Some(RgbColor::new(45, 212, 191)),
                None,
                false,
                false,
                false,
                62,
            ),
            re_rule(
                "preset.net.mac",
                "MAC Address",
                MAC_PATTERN,
                false,
                false,
                Some(RgbColor::new(244, 114, 182)),
                None,
                false,
                false,
                false,
                64,
            ),
        ],
        PresetGroup::DatesAndTimes => vec![
            re_rule(
                "preset.net.timestamp",
                "ISO Timestamp",
                ISO_TIMESTAMP_PATTERN,
                false,
                false,
                Some(RgbColor::new(167, 139, 250)),
                None,
                false,
                false,
                false,
                70,
            ),
            re_rule(
                "preset.date.month_name",
                "Month-Name Date",
                MONTH_NAME_DATE_PATTERN,
                true,
                false,
                Some(RgbColor::new(167, 139, 250)),
                None,
                false,
                false,
                false,
                72,
            ),
            re_rule(
                "preset.date.numeric",
                "Date (YYYY-MM-DD)",
                NUMERIC_DATE_PATTERN,
                false,
                false,
                Some(RgbColor::new(167, 139, 250)),
                None,
                false,
                false,
                false,
                74,
            ),
            re_rule(
                "preset.date.compact",
                "Date (YYYYMMDD)",
                COMPACT_DATE_PATTERN,
                false,
                false,
                Some(RgbColor::new(167, 139, 250)),
                None,
                false,
                false,
                false,
                76,
            ),
        ],
        PresetGroup::FilePermissions => vec![
            re_rule_with_groups(
                "preset.perm.unix",
                "Unix Permissions",
                UNIX_PERM_PATTERN,
                false,
                false,
                Some(PERM_DASH_SLATE),
                None,
                false,
                false,
                false,
                58,
                unix_perm_group_styles(),
            ),
            re_rule_with_groups(
                "preset.perm.powershell",
                "PowerShell Mode",
                POWERSHELL_MODE_PATTERN,
                false,
                false,
                Some(PERM_DASH_SLATE),
                None,
                false,
                false,
                false,
                58,
                powershell_mode_group_styles(),
            ),
        ],
        PresetGroup::GitDiff => vec![
            re_rule(
                "preset.git.hunk",
                "Git Diff Hunk",
                LEGACY_GIT_HUNK_PATTERN,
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
                GIT_ADDED_PATTERN,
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
                GIT_REMOVED_PATTERN,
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

/// Returns Pawsh's complete default preset rule pack across all curated preset groups.
pub fn default_preset_rules() -> Vec<HighlightRule> {
    let mut rules = Vec::with_capacity(28);
    for group in PresetGroup::ALL {
        let default_enabled = group.enabled_by_default();
        for mut rule in preset_rules(group) {
            rule.enabled = default_enabled;
            rules.push(rule);
        }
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
        group_styles: Vec::new(),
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
    re_rule_with_groups(
        id,
        name,
        pattern,
        case_insensitive,
        whole_word,
        fg,
        bg,
        bold,
        italic,
        underline,
        priority,
        Vec::new(),
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "compact preset helper constructs a Regex HighlightRule with capture-group styles inline"
)]
fn re_rule_with_groups(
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
    group_styles: Vec<CaptureGroupStyle>,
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
        group_styles,
    }
}

/// Persisted configuration for `pawsh.highlighter`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HighlighterConfig {
    pub enabled: bool,
    pub rules: Vec<HighlightRule>,
    /// Tracks which built-in rule revision has already been applied so legacy saved configs
    /// pick up bug fixes and new built-in rules once without overriding later user deletions.
    #[serde(default = "legacy_builtin_version")]
    pub builtin_version: u32,
}

impl Default for HighlighterConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            rules: default_preset_rules(),
            builtin_version: CURRENT_BUILTIN_VERSION,
        }
    }
}

impl HighlighterConfig {
    /// Parses configuration from a plugin TOML value (also supports embedded JSON string
    /// `"config_json"` for compact serialization), falling back cleanly to defaults and
    /// migrating legacy built-in presets non-destructively.
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        let Some(val) = raw else {
            return Self::default();
        };
        let mut parsed = if let Some(json_str) =
            val.get("config_json").and_then(toml::Value::as_str)
            && let Ok(cfg) = serde_json::from_str::<Self>(json_str)
        {
            cfg
        } else {
            val.clone().try_into::<Self>().unwrap_or_default()
        };
        parsed.migrate_builtins();
        parsed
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

    /// Parses configuration from a JSON string and migrates legacy built-in presets cleanly.
    pub fn from_json_str(json: &str) -> Result<Self, serde_json::Error> {
        let mut parsed: Self = serde_json::from_str(json)?;
        parsed.migrate_builtins();
        Ok(parsed)
    }

    /// Non-destructively migrates saved configurations from older built-in preset revisions:
    /// - Upgrades unmodified legacy built-in patterns/priorities that had false positives
    ///   (e.g. overly broad HTTP 2xx/4xx/5xx, unbounded IPv4, whole-line Git Diff).
    /// - Appends newly introduced built-in rules (IPv6, MAC, Unix & PowerShell permissions,
    ///   numeric/compact/month-name dates) while respecting user-disabled groups and empty lists.
    /// - Never modifies user-edited patterns or custom rules, and never re-inserts rules once
    ///   `builtin_version >= CURRENT_BUILTIN_VERSION`.
    pub fn migrate_builtins(&mut self) {
        if self.builtin_version >= CURRENT_BUILTIN_VERSION {
            return;
        }
        if self.rules.is_empty() {
            self.builtin_version = CURRENT_BUILTIN_VERSION;
            return;
        }

        if self.builtin_version < 2 {
            let legacy_net_rules: Vec<&HighlightRule> = self
                .rules
                .iter()
                .filter(|r| {
                    matches!(
                        r.id.as_str(),
                        "preset.net.url" | "preset.net.ipv4" | "preset.net.uuid"
                    )
                })
                .collect();
            let net_group_enabled =
                legacy_net_rules.is_empty() || legacy_net_rules.iter().any(|r| r.enabled);
            let date_group_enabled = self
                .rules
                .iter()
                .find(|r| r.id == "preset.net.timestamp")
                .is_none_or(|r| r.enabled);

            let all_legacy_git_unmodified = [
                ("preset.git.hunk", LEGACY_GIT_HUNK_PATTERN),
                ("preset.git.added", LEGACY_GIT_ADDED_PATTERN),
                ("preset.git.removed", LEGACY_GIT_REMOVED_PATTERN),
            ]
            .iter()
            .all(|(id, pat)| {
                self.rules
                    .iter()
                    .find(|r| r.id == *id)
                    .is_none_or(|r| r.pattern == *pat)
            });

            for rule in &mut self.rules {
                match rule.id.as_str() {
                    "preset.http.5xx" if rule.pattern == LEGACY_HTTP_5XX_PATTERN => {
                        rule.pattern = HTTP_5XX_PATTERN.to_string();
                        if rule.priority == 60 {
                            rule.priority = 80;
                        }
                    }
                    "preset.http.4xx" if rule.pattern == LEGACY_HTTP_4XX_PATTERN => {
                        rule.pattern = HTTP_4XX_PATTERN.to_string();
                        if rule.priority == 65 {
                            rule.priority = 82;
                        }
                    }
                    "preset.http.2xx" if rule.pattern == LEGACY_HTTP_2XX_PATTERN => {
                        rule.pattern = HTTP_2XX_PATTERN.to_string();
                        if rule.priority == 70 {
                            rule.priority = 84;
                        }
                    }
                    "preset.net.url" if rule.pattern == LEGACY_URL_PATTERN => {
                        rule.pattern = URL_PATTERN.to_string();
                        if rule.priority == 80 {
                            rule.priority = 50;
                        }
                    }
                    "preset.net.ipv4" if rule.pattern == LEGACY_IPV4_PATTERN => {
                        rule.pattern = IPV4_PATTERN.to_string();
                        if rule.priority == 85 {
                            rule.priority = 62;
                        }
                    }
                    "preset.net.uuid" if rule.pattern == LEGACY_UUID_PATTERN => {
                        if rule.priority == 90 {
                            rule.priority = 55;
                        }
                    }
                    "preset.net.timestamp" if rule.pattern == LEGACY_TIMESTAMP_PATTERN => {
                        rule.pattern = ISO_TIMESTAMP_PATTERN.to_string();
                        if rule.priority == 95 {
                            rule.priority = 70;
                        }
                        if rule.fg == Some(RgbColor::new(148, 163, 184)) {
                            rule.fg = Some(RgbColor::new(167, 139, 250));
                        }
                    }
                    "preset.git.hunk" if rule.pattern == LEGACY_GIT_HUNK_PATTERN => {
                        if all_legacy_git_unmodified {
                            rule.enabled = false;
                        }
                    }
                    "preset.git.added" if rule.pattern == LEGACY_GIT_ADDED_PATTERN => {
                        rule.pattern = GIT_ADDED_PATTERN.to_string();
                        if all_legacy_git_unmodified {
                            rule.enabled = false;
                        }
                    }
                    "preset.git.removed" if rule.pattern == LEGACY_GIT_REMOVED_PATTERN => {
                        rule.pattern = GIT_REMOVED_PATTERN.to_string();
                        rule.enabled = false;
                    }
                    _ => {}
                }
            }

            // Insert newly introduced v2 built-in rules if not already present.
            let existing_ids: HashSet<String> = self.rules.iter().map(|r| r.id.clone()).collect();
            let new_groups = [
                (PresetGroup::NetworkAndIds, net_group_enabled),
                (PresetGroup::DatesAndTimes, date_group_enabled),
                (PresetGroup::FilePermissions, true),
            ];
            for (group, group_enabled) in new_groups {
                for mut candidate in preset_rules(group) {
                    if !existing_ids.contains(&candidate.id)
                        && matches!(
                            candidate.id.as_str(),
                            "preset.net.ipv6"
                                | "preset.net.mac"
                                | "preset.date.month_name"
                                | "preset.date.numeric"
                                | "preset.date.compact"
                                | "preset.perm.unix"
                                | "preset.perm.powershell"
                        )
                    {
                        candidate.enabled = group_enabled;
                        self.rules.push(candidate);
                    }
                }
            }
        }

        // v2 -> v3: upgrade unmodified single-color Unix & PowerShell permission presets to
        // capture-group section coloring without clobbering user edits or resurrecting deletions.
        if self.builtin_version < 3 {
            for rule in &mut self.rules {
                match rule.id.as_str() {
                    "preset.perm.unix"
                        if rule.pattern == LEGACY_V2_UNIX_PERM_PATTERN
                            && rule.group_styles.is_empty() =>
                    {
                        rule.pattern = UNIX_PERM_PATTERN.to_string();
                        if rule.fg == Some(LEGACY_V2_PERM_ORANGE) {
                            rule.fg = Some(PERM_DASH_SLATE);
                        }
                        rule.group_styles = unix_perm_group_styles();
                    }
                    "preset.perm.powershell"
                        if rule.pattern == LEGACY_V2_POWERSHELL_MODE_PATTERN
                            && rule.group_styles.is_empty() =>
                    {
                        rule.pattern = POWERSHELL_MODE_PATTERN.to_string();
                        if rule.fg == Some(LEGACY_V2_PERM_ORANGE) {
                            rule.fg = Some(PERM_DASH_SLATE);
                        }
                        rule.group_styles = powershell_mode_group_styles();
                    }
                    _ => {}
                }
            }
        }

        self.builtin_version = CURRENT_BUILTIN_VERSION;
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

enum HighlightCapture {
    WholeMatch,
    Single(usize),
    Many(Box<[usize]>),
}

impl HighlightCapture {
    fn from_regex(regex: &Regex) -> Self {
        let indices: Vec<usize> = regex
            .capture_names()
            .enumerate()
            .filter_map(|(idx, name)| {
                name.is_some_and(|n| n == "hl" || n.starts_with("hl_"))
                    .then_some(idx)
            })
            .collect();
        match indices.as_slice() {
            [] => Self::WholeMatch,
            &[idx] => Self::Single(idx),
            _ => Self::Many(indices.into_boxed_slice()),
        }
    }

    #[inline]
    fn resolve(&self, locs: &regex::CaptureLocations) -> Option<(usize, usize)> {
        match self {
            Self::WholeMatch => None,
            Self::Single(idx) => locs.get(*idx),
            Self::Many(indices) => indices.iter().find_map(|&idx| locs.get(idx)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct CompiledGroupTarget {
    /// 1-based capture group index in the compiled `regex::Regex`.
    group_idx: usize,
    /// Style applied to this capture group's span (an empty style intentionally leaves the
    /// group unstyled even when the rule has a non-empty base fallback style).
    style: HighlightStyle,
    /// Declaration order in `HighlightRule::group_styles` for deterministic tie-breaking.
    order: u16,
}

/// Returns `true` when `capture_name` is `<base>_<digits>` (e.g. `owner_2` for `owner`),
/// enabling Rust's linear-time `regex` engine (which forbids duplicate named groups across
/// alternation branches) to share one semantic group style cleanly.
#[inline]
fn is_alternation_variant(capture_name: &str, base: &str) -> bool {
    let Some(rest) = capture_name.strip_prefix(base) else {
        return false;
    };
    let Some(suffix) = rest.strip_prefix('_') else {
        return false;
    };
    !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
}

/// Strips a trailing `_<digits>` alternation suffix from `name` (e.g. `owner_2` -> `owner`).
#[inline]
fn strip_alternation_suffix(name: &str) -> &str {
    if let Some((prefix, suffix)) = name.rsplit_once('_')
        && !prefix.is_empty()
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
    {
        return prefix;
    }
    name
}

fn compile_group_targets(
    regex: &Regex,
    group_styles: &[CaptureGroupStyle],
) -> Box<[CompiledGroupTarget]> {
    if group_styles.is_empty() {
        return Box::new([]);
    }

    // Track exact named selectors so alternation-suffix matching (`owner` -> `owner_2`) never
    // steals a capture group that another entry targets explicitly by exact name.
    let mut exact_selectors: HashSet<&str> = HashSet::new();
    for gs in group_styles {
        for tok in gs.group.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if tok.parse::<usize>().is_err() {
                exact_selectors.insert(tok);
            }
        }
    }

    let capture_names: Vec<Option<&str>> = regex.capture_names().collect();
    let mut targets: Vec<CompiledGroupTarget> = Vec::new();
    let mut seen_indices: HashSet<usize> = HashSet::new();

    for (order_usize, gs) in group_styles.iter().enumerate() {
        let order = u16::try_from(order_usize).unwrap_or(u16::MAX);
        let style = gs.style();
        for tok in gs.group.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(idx) = tok.parse::<usize>() {
                if idx >= 1 && idx < capture_names.len() && seen_indices.insert(idx) {
                    targets.push(CompiledGroupTarget {
                        group_idx: idx,
                        style,
                        order,
                    });
                }
            } else {
                for (idx, name_opt) in capture_names.iter().enumerate().skip(1) {
                    let Some(name) = *name_opt else {
                        continue;
                    };
                    let matched = if name == tok {
                        true
                    } else if !exact_selectors.contains(name) {
                        is_alternation_variant(name, tok)
                    } else {
                        false
                    };
                    if matched && seen_indices.insert(idx) {
                        targets.push(CompiledGroupTarget {
                            group_idx: idx,
                            style,
                            order,
                        });
                    }
                }
            }
        }
    }

    // Order by capture index so left-to-right regex patterns stay sorted without sorting per match.
    targets.sort_unstable_by_key(|t| t.group_idx);
    targets.into_boxed_slice()
}

#[derive(Clone, Copy, Debug)]
struct RawGroupSpan {
    start: usize,
    end: usize,
    style: HighlightStyle,
    order: u16,
}

const STACK_GROUP_CAP: usize = 16;

struct StackGroupSpans {
    inline: [RawGroupSpan; STACK_GROUP_CAP],
    inline_len: usize,
    spill: Vec<RawGroupSpan>,
}

impl StackGroupSpans {
    #[inline]
    fn new() -> Self {
        Self {
            inline: [RawGroupSpan {
                start: 0,
                end: 0,
                style: HighlightStyle::default(),
                order: 0,
            }; STACK_GROUP_CAP],
            inline_len: 0,
            spill: Vec::new(),
        }
    }

    #[inline]
    fn clear(&mut self) {
        self.inline_len = 0;
        self.spill.clear();
    }

    #[inline]
    fn as_slice(&self) -> &[RawGroupSpan] {
        if self.spill.is_empty() {
            &self.inline[..self.inline_len]
        } else {
            &self.spill
        }
    }

    #[inline]
    fn as_mut_slice(&mut self) -> &mut [RawGroupSpan] {
        if self.spill.is_empty() {
            &mut self.inline[..self.inline_len]
        } else {
            &mut self.spill
        }
    }

    #[inline]
    fn push(&mut self, span: RawGroupSpan) {
        if self.spill.is_empty() {
            if self.inline_len < STACK_GROUP_CAP {
                self.inline[self.inline_len] = span;
                self.inline_len += 1;
                return;
            }
            self.spill.reserve(STACK_GROUP_CAP * 2);
            self.spill
                .extend_from_slice(&self.inline[..self.inline_len]);
        }
        self.spill.push(span);
    }

    fn insert_sorted(&mut self, span: RawGroupSpan) {
        let pos = self
            .as_slice()
            .partition_point(|existing| existing.start < span.start);
        if self.spill.is_empty() {
            if self.inline_len < STACK_GROUP_CAP {
                self.inline.copy_within(pos..self.inline_len, pos + 1);
                self.inline[pos] = span;
                self.inline_len += 1;
                return;
            }
            self.spill.reserve(STACK_GROUP_CAP * 2);
            self.spill
                .extend_from_slice(&self.inline[..self.inline_len]);
        }
        self.spill.insert(pos, span);
    }
}

#[inline]
fn is_group_slice_sorted_non_overlapping(spans: &[RawGroupSpan]) -> bool {
    let mut i = 1;
    while i < spans.len() {
        if spans[i - 1].end > spans[i].start {
            return false;
        }
        i += 1;
    }
    true
}

/// Resolves overlapping or nested capture-group spans within a single regex match into a sorted,
/// strictly non-overlapping sequence. Narrower (more specific inner) groups take precedence over
/// wrapping outer groups, with earlier declaration `order` breaking ties.
fn resolve_nested_group_spans(raw: &mut StackGroupSpans, resolved: &mut StackGroupSpans) {
    resolved.clear();
    let slice = raw.as_mut_slice();
    slice.sort_unstable_by(|a, b| {
        (a.end - a.start)
            .cmp(&(b.end - b.start))
            .then_with(|| a.order.cmp(&b.order))
            .then_with(|| a.start.cmp(&b.start))
    });

    let mut fragments = StackGroupSpans::new();
    for &cand in slice.iter() {
        fragments.clear();
        let mut cur_start = cand.start;
        let cur_end = cand.end;

        for &occ in resolved.as_slice() {
            if occ.end <= cur_start {
                continue;
            }
            if occ.start >= cur_end {
                break;
            }
            if cur_start < occ.start {
                fragments.push(RawGroupSpan {
                    start: cur_start,
                    end: occ.start,
                    style: cand.style,
                    order: cand.order,
                });
            }
            cur_start = cur_start.max(occ.end);
            if cur_start >= cur_end {
                break;
            }
        }
        if cur_start < cur_end {
            fragments.push(RawGroupSpan {
                start: cur_start,
                end: cur_end,
                style: cand.style,
                order: cand.order,
            });
        }
        for &frag in fragments.as_slice() {
            resolved.insert_sorted(frag);
        }
    }
}

struct CompiledRegexRule {
    regex: Regex,
    /// Optional capture group(s) named `hl` or `hl_*`. When present, only the matched capture's
    /// byte span is highlighted and scanning resumes at `span_end` so adjacent tokens sharing a
    /// single delimiter (e.g. `10.0.0.1,10.0.0.2`) both match cleanly.
    hl_capture: HighlightCapture,
    /// Pre-resolved per-capture-group style targets. Empty on rules without section coloring so
    /// the standard fast path incurs zero overhead.
    group_targets: Box<[CompiledGroupTarget]>,
    style: HighlightStyle,
    priority: u16,
}

impl CompiledRegexRule {
    #[inline]
    fn scan(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>) {
        if self.group_targets.is_empty() {
            if self.style.is_empty() {
                return;
            }
            if matches!(self.hl_capture, HighlightCapture::WholeMatch) {
                for mat in self.regex.find_iter(row_text) {
                    if mat.start() < mat.end() {
                        push_byte_span(
                            row_text,
                            col_map,
                            mat.start(),
                            mat.end(),
                            self.style,
                            self.priority,
                            out,
                        );
                    }
                }
            } else {
                let mut locs = self.regex.capture_locations();
                let mut search_pos = 0usize;
                while search_pos < row_text.len() {
                    let Some(whole) = self.regex.captures_read_at(&mut locs, row_text, search_pos)
                    else {
                        break;
                    };
                    let (span_start, span_end) = self
                        .hl_capture
                        .resolve(&locs)
                        .unwrap_or_else(|| (whole.start(), whole.end()));
                    if span_start < span_end {
                        push_byte_span(
                            row_text,
                            col_map,
                            span_start,
                            span_end,
                            self.style,
                            self.priority,
                            out,
                        );
                    }
                    search_pos = advance_search_pos(row_text, search_pos, span_end, whole.end());
                }
            }
            return;
        }

        self.scan_with_group_styles(row_text, col_map, out);
    }

    fn scan_with_group_styles(
        &self,
        row_text: &str,
        col_map: Option<&[u16]>,
        out: &mut Vec<HighlightSpan>,
    ) {
        let mut locs = self.regex.capture_locations();
        let mut raw_spans = StackGroupSpans::new();
        let mut resolved_spans = StackGroupSpans::new();
        let mut search_pos = 0usize;

        while search_pos < row_text.len() {
            let Some(whole) = self.regex.captures_read_at(&mut locs, row_text, search_pos) else {
                break;
            };
            let (hl_start, hl_end) = self
                .hl_capture
                .resolve(&locs)
                .unwrap_or_else(|| (whole.start(), whole.end()));

            raw_spans.clear();
            let mut max_end = hl_end;

            for target in &self.group_targets {
                if let Some((g_start, g_end)) = locs.get(target.group_idx)
                    && g_start < g_end
                {
                    raw_spans.push(RawGroupSpan {
                        start: g_start,
                        end: g_end,
                        style: target.style,
                        order: target.order,
                    });
                    if g_end > max_end {
                        max_end = g_end;
                    }
                }
            }

            let emitted_groups: &[RawGroupSpan] = if raw_spans.as_slice().len() <= 1
                || is_group_slice_sorted_non_overlapping(raw_spans.as_slice())
            {
                raw_spans.as_slice()
            } else {
                raw_spans.as_mut_slice().sort_unstable_by(|a, b| {
                    a.start
                        .cmp(&b.start)
                        .then_with(|| (a.end - a.start).cmp(&(b.end - b.start)))
                        .then_with(|| a.order.cmp(&b.order))
                });
                if is_group_slice_sorted_non_overlapping(raw_spans.as_slice()) {
                    raw_spans.as_slice()
                } else {
                    resolve_nested_group_spans(&mut raw_spans, &mut resolved_spans);
                    resolved_spans.as_slice()
                }
            };

            let has_base = !self.style.is_empty();
            let mut base_cursor = hl_start;

            for &group_span in emitted_groups {
                if has_base && group_span.start > base_cursor && base_cursor < hl_end {
                    let gap_end = group_span.start.min(hl_end);
                    if gap_end > base_cursor {
                        push_byte_span(
                            row_text,
                            col_map,
                            base_cursor,
                            gap_end,
                            self.style,
                            self.priority,
                            out,
                        );
                    }
                }
                if !group_span.style.is_empty() {
                    push_byte_span(
                        row_text,
                        col_map,
                        group_span.start,
                        group_span.end,
                        group_span.style,
                        self.priority,
                        out,
                    );
                }
                if group_span.end > base_cursor {
                    base_cursor = base_cursor.max(group_span.end.min(hl_end));
                }
            }

            if has_base && base_cursor < hl_end {
                push_byte_span(
                    row_text,
                    col_map,
                    base_cursor,
                    hl_end,
                    self.style,
                    self.priority,
                    out,
                );
            }

            search_pos = advance_search_pos(row_text, search_pos, max_end, whole.end());
        }
    }
}

#[inline]
fn advance_search_pos(
    row_text: &str,
    search_pos: usize,
    primary_end: usize,
    whole_end: usize,
) -> usize {
    if primary_end > search_pos {
        primary_end
    } else if whole_end > search_pos {
        whole_end
    } else {
        match row_text[search_pos..].chars().next() {
            Some(ch) => search_pos + ch.len_utf8(),
            None => row_text.len(),
        }
    }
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
        let mut regex_candidates: Vec<(
            String,
            HighlightStyle,
            u16,
            &[CaptureGroupStyle],
            &HighlightRule,
        )> = Vec::new();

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
            if style.is_empty() && !rule.has_active_group_styles() {
                continue;
            }
            active_rule_count += 1;

            match rule.kind {
                RuleKind::Keyword => {
                    if rule.case_insensitive && !rule.pattern.is_ascii() {
                        // Non-ASCII Unicode case folding is handled accurately via regex engine.
                        let escaped = regex::escape(&rule.pattern);
                        let effective = build_effective_regex(&escaped, true, rule.whole_word);
                        regex_candidates.push((effective, style, rule.priority, &[], rule));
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
                    regex_candidates.push((
                        effective,
                        style,
                        rule.priority,
                        rule.group_styles.as_slice(),
                        rule,
                    ));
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
                    &[],
                    // Safe sentinel fallback only for synthetic overflow; never errors since re compiled.
                    &rules[0],
                ));
                drop(re);
            }
        }

        // Validate and compile individual regexes + single prefilter RegexSet.
        let mut valid_patterns: Vec<String> = Vec::with_capacity(regex_candidates.len());
        let mut regex_rules: Vec<CompiledRegexRule> = Vec::with_capacity(regex_candidates.len());
        for (effective, style, priority, group_styles, rule) in regex_candidates {
            match RegexBuilder::new(&effective)
                .size_limit(4 * 1024 * 1024)
                .build()
            {
                Ok(regex) => {
                    let hl_capture = HighlightCapture::from_regex(&regex);
                    let group_targets = compile_group_targets(&regex, group_styles);
                    if style.is_empty() && !group_targets.iter().any(|t| !t.style.is_empty()) {
                        continue;
                    }
                    valid_patterns.push(effective);
                    regex_rules.push(CompiledRegexRule {
                        regex,
                        hl_capture,
                        group_targets,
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

        // 3. Single-pass RegexSet prefilter -> targeted regex scan only for matched rules.
        if !self.regex_rules.is_empty() {
            if let Some(set) = self.regex_set.as_ref() {
                // `is_match` performs zero heap allocations on non-matching rows.
                if set.is_match(row_text) {
                    for rule_idx in &set.matches(row_text) {
                        self.regex_rules[rule_idx].scan(row_text, col_map, out);
                    }
                }
            } else {
                for compiled in &self.regex_rules {
                    compiled.scan(row_text, col_map, out);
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

/// Metadata for a user-visible capture group extracted from a regex pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegexCaptureGroupInfo {
    /// 1-based capture index in the compiled regex.
    pub index: usize,
    /// Optional capture name (normalized without trailing `_<digits>` alternation suffixes).
    pub name: Option<String>,
}

impl RegexCaptureGroupInfo {
    /// Canonical selector string (`name` when named, otherwise 1-based decimal `index`).
    pub fn selector(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.index.to_string())
    }
}

/// Single-pass inspection result for a rule's pattern used by the Settings UI editor.
#[derive(Clone, Debug, Default)]
pub struct PatternInspection {
    pub error: Option<String>,
    pub capture_groups: Vec<RegexCaptureGroupInfo>,
    all_capture_names: Vec<Option<String>>,
}

impl PatternInspection {
    /// Returns `true` when `selector` resolves to at least one capture group in the pattern.
    /// When the pattern is invalid or a keyword rule, returns `true` to avoid misleading errors.
    pub fn matches_selector(&self, selector: &str) -> bool {
        if self.error.is_some() || self.all_capture_names.is_empty() {
            return true;
        }
        let mut any_token = false;
        let mut all_matched = true;
        for tok in selector.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            any_token = true;
            let matched = if let Ok(idx) = tok.parse::<usize>() {
                idx >= 1 && idx < self.all_capture_names.len()
            } else {
                self.all_capture_names
                    .iter()
                    .skip(1)
                    .flatten()
                    .any(|name| name == tok || is_alternation_variant(name, tok))
            };
            if !matched {
                all_matched = false;
                break;
            }
        }
        any_token && all_matched
    }
}

/// Validates `pattern` and, for valid `RuleKind::Regex` patterns, extracts deduplicated
/// user-visible capture groups (excluding internal `hl` / `hl_*` wrappers and collapsing
/// `<name>_<digits>` alternation variants).
pub fn inspect_rule_pattern(
    pattern: &str,
    kind: RuleKind,
    case_insensitive: bool,
    whole_word: bool,
) -> PatternInspection {
    if pattern.is_empty() {
        return PatternInspection {
            error: Some("Pattern cannot be empty".to_string()),
            ..PatternInspection::default()
        };
    }
    if kind != RuleKind::Regex {
        return PatternInspection::default();
    }
    let effective = build_effective_regex(pattern, case_insensitive, whole_word);
    match RegexBuilder::new(&effective)
        .size_limit(4 * 1024 * 1024)
        .build()
    {
        Ok(regex) => {
            let all_capture_names: Vec<Option<String>> = regex
                .capture_names()
                .map(|n| n.map(str::to_string))
                .collect();
            let mut capture_groups = Vec::new();
            let mut seen_names: HashSet<String> = HashSet::new();
            for (idx, name_opt) in all_capture_names.iter().enumerate().skip(1) {
                match name_opt.as_deref() {
                    Some(name) if name == "hl" || name.starts_with("hl_") => {}
                    Some(name) => {
                        let canonical = strip_alternation_suffix(name);
                        if seen_names.insert(canonical.to_string()) {
                            capture_groups.push(RegexCaptureGroupInfo {
                                index: idx,
                                name: Some(canonical.to_string()),
                            });
                        }
                    }
                    None => {
                        capture_groups.push(RegexCaptureGroupInfo {
                            index: idx,
                            name: None,
                        });
                    }
                }
            }
            PatternInspection {
                error: None,
                capture_groups,
                all_capture_names,
            }
        }
        Err(err) => PatternInspection {
            error: Some(err.to_string()),
            ..PatternInspection::default()
        },
    }
}

/// Extracts user-visible capture groups from a regex pattern (empty if invalid).
pub fn inspect_regex_capture_groups(
    pattern: &str,
    case_insensitive: bool,
    whole_word: bool,
) -> Vec<RegexCaptureGroupInfo> {
    inspect_rule_pattern(pattern, RuleKind::Regex, case_insensitive, whole_word).capture_groups
}

/// Validates a single pattern string against `kind`, returning `Err(message)` on invalid regex
/// or empty pattern.
pub fn validate_rule_pattern(
    pattern: &str,
    kind: RuleKind,
    case_insensitive: bool,
    whole_word: bool,
) -> Result<(), String> {
    if let Some(err) = inspect_rule_pattern(pattern, kind, case_insensitive, whole_word).error {
        return Err(err);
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
            group_styles: Vec::new(),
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
            group_styles: Vec::new(),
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

    fn matched_slices<'a>(engine: &HighlighterEngine, line: &'a str) -> Vec<&'a str> {
        let mut out = Vec::new();
        engine.highlight_row(line, None, &mut out);
        out.into_iter()
            .map(|s| &line[usize::from(s.start_col)..usize::from(s.end_col)])
            .collect()
    }

    /// Merges adjacent (contiguous) highlight spans into whole matched token slices while
    /// verifying spans are strictly sorted and non-overlapping.
    fn coalesced_matched_slices<'a>(engine: &HighlighterEngine, line: &'a str) -> Vec<&'a str> {
        let mut out = Vec::new();
        engine.highlight_row(line, None, &mut out);
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for span in out {
            let s = usize::from(span.start_col);
            let e = usize::from(span.end_col);
            assert!(s < e, "emitted empty span ({s}..{e})");
            if let Some(last) = ranges.last_mut() {
                assert!(
                    last.1 <= s,
                    "overlapping or unsorted spans: {last:?} followed by ({s}..{e})"
                );
                if last.1 == s {
                    last.1 = e;
                    continue;
                }
            }
            ranges.push((s, e));
        }
        ranges.into_iter().map(|(s, e)| &line[s..e]).collect()
    }

    fn matched_sections<'a>(
        engine: &HighlighterEngine,
        line: &'a str,
    ) -> Vec<(&'a str, Option<RgbColor>, bool)> {
        let mut out = Vec::new();
        engine.highlight_row(line, None, &mut out);
        out.into_iter()
            .map(|s| {
                (
                    &line[usize::from(s.start_col)..usize::from(s.end_col)],
                    s.style.fg,
                    s.style.bold,
                )
            })
            .collect()
    }

    fn single_rule_engine(group: PresetGroup, rule_id: &str) -> HighlighterEngine {
        let rule = preset_rules(group)
            .into_iter()
            .find(|r| r.id == rule_id)
            .unwrap_or_else(|| panic!("missing preset rule {rule_id}"));
        HighlighterEngine::new(true, &[rule])
    }

    #[test]
    fn all_builtin_preset_groups_compile_cleanly_with_regex_set() {
        let mut all_enabled = default_preset_rules();
        for rule in &mut all_enabled {
            rule.enabled = true;
        }
        let compiled = CompiledRuleSet::compile(true, &all_enabled);
        assert!(
            compiled.errors().is_empty(),
            "preset compilation errors: {:?}",
            compiled.errors()
        );
        assert!(
            compiled.regex_set.is_some(),
            "all built-in regex rules must compile into a single RegexSet prefilter"
        );
        assert!(!compiled.matches_whitespace_only);
    }

    #[test]
    fn all_builtin_preset_groups_match_expected_tokens() {
        let mut rules = default_preset_rules();
        assert!(!is_preset_group_active(&rules, PresetGroup::GitDiff));
        let engine = HighlighterEngine::new(true, &rules);

        // Log levels + HTTP status + IPv4 + URL + ISO timestamp
        let line = "2026-06-15T12:34:56Z ERROR 502 10.0.4.21 https://example.com/status";
        assert_eq!(
            matched_slices(&engine, line),
            vec![
                "2026-06-15T12:34:56Z",
                "ERROR",
                "502",
                "10.0.4.21",
                "https://example.com/status",
            ]
        );

        // UUID + HTTP 2xx + WARN
        let line2 = "WARN req=550e8400-e29b-41d4-a716-446655440000 200";
        assert_eq!(
            matched_slices(&engine, line2),
            vec!["WARN", "550e8400-e29b-41d4-a716-446655440000", "200"]
        );

        // Git diff preset is opt-in; once enabled, hunk/added/removed match cleanly
        toggle_preset_group(&mut rules, PresetGroup::GitDiff);
        assert!(is_preset_group_active(&rules, PresetGroup::GitDiff));
        let git_engine = HighlighterEngine::new(true, &rules);

        let hunk = "@@ -10,4 +10,5 @@ fn main()";
        assert_eq!(matched_slices(&git_engine, hunk), vec![hunk]);
        assert_eq!(
            matched_slices(&git_engine, "+let fast = true;"),
            vec!["+let fast = true;"]
        );
        assert_eq!(
            matched_slices(&git_engine, "-let slow = true;"),
            vec!["-let slow = true;"]
        );
        // Even with Git Diff enabled, file modes, Unix permissions, and ASCII tables do NOT trigger diff colors
        assert_eq!(
            coalesced_matched_slices(
                &git_engine,
                "-a----         2025/02/24     10:30  notes.txt"
            ),
            vec!["-a----", "2025/02/24"]
        );
        assert_eq!(
            coalesced_matched_slices(
                &git_engine,
                "-rw-r--r-- 1 root root 1024 Dec 28 20:45 box.sh"
            ),
            vec!["-rw-r--r--", "Dec 28 20:45"]
        );
        assert_eq!(
            matched_slices(&git_engine, "+------+------+"),
            [] as [&str; 0]
        );
    }

    #[test]
    fn screenshot_regressions_fixed_with_accurate_highlighting() {
        let engine = HighlighterEngine::new(true, &default_preset_rules());
        let git_removed_pink = Some(RgbColor::new(251, 113, 133));
        let date_violet = Some(RgbColor::new(167, 139, 250));
        let ip_teal = Some(RgbColor::new(45, 212, 191));

        // Screenshot 1: PowerShell Get-ChildItem modes (`-a----` uses section colors, NOT Git Diff pink/red!)
        for mode in ["d-r---", "d-----", "dar--l", "-a----", "-a-h--", "l-----"] {
            let mut spans = Vec::new();
            engine.highlight_row(mode, None, &mut spans);
            assert!(
                spans.len() >= 2,
                "expected multi-section spans for PowerShell mode {mode}, got {spans:?}"
            );
            assert_eq!(
                coalesced_matched_slices(&engine, mode),
                vec![mode],
                "section spans must cover entire PowerShell mode {mode} contiguously"
            );
            assert!(
                spans.iter().all(|s| s.style.fg != git_removed_pink),
                "mode {mode} should use permission section colors, not Git Diff Removed pink/red"
            );
        }

        // Screenshot 2 line 1: `5.10.234-1` must NOT partially highlight `.234`, while `2025-02-24` IS colored
        let motd = "Linux localhost 5.10.0-34-amd64 #1 SMP Debian 5.10.234-1 (2025-02-24) x86_64";
        let mut spans = Vec::new();
        engine.highlight_row(motd, None, &mut spans);
        assert_eq!(matched_slices(&engine, motd), vec!["2025-02-24"]);
        assert_eq!(spans[0].style.fg, date_violet);

        // Screenshot 2 line 2: `Mon Dec 28 20:45:09 2026` highlighted as one date span,
        // and `142.249.36.198` highlighted as ONE unbroken IPv4 span (no green `249` override!)
        let login = "Last login: Mon Dec 28 20:45:09 2026 from 142.249.36.198";
        spans.clear();
        engine.highlight_row(login, None, &mut spans);
        assert_eq!(
            matched_slices(&engine, login),
            vec!["Mon Dec 28 20:45:09 2026", "142.249.36.198"]
        );
        assert_eq!(spans[0].style.fg, date_violet);
        assert_eq!(spans[1].style.fg, ip_teal);

        // Screenshot 2 shell message: `-bash: ll: command not found` is NOT falsely matched as git diff removed
        assert_eq!(
            matched_slices(&engine, "-bash: ll: command not found"),
            [] as [&str; 0]
        );
    }

    #[test]
    fn ipv4_positive_and_negative_matches() {
        let engine = single_rule_engine(PresetGroup::NetworkAndIds, "preset.net.ipv4");

        // Positive matches (bare, CIDR, port, punctuation, adjacent)
        let positives = [
            ("142.249.36.198", vec!["142.249.36.198"]),
            ("0.0.0.0", vec!["0.0.0.0"]),
            ("255.255.255.255", vec!["255.255.255.255"]),
            ("127.0.0.1:8080", vec!["127.0.0.1:8080"]),
            ("0.0.0.0:0", vec!["0.0.0.0:0"]),
            ("192.168.1.1:65535", vec!["192.168.1.1:65535"]),
            ("10.0.0.0/8", vec!["10.0.0.0/8"]),
            ("192.168.0.0/16", vec!["192.168.0.0/16"]),
            ("172.16.0.1/32", vec!["172.16.0.1/32"]),
            ("0.0.0.0/0", vec!["0.0.0.0/0"]),
            ("10.0.0.1: connection refused", vec!["10.0.0.1"]),
            ("peers=10.0.0.1,10.0.0.2", vec!["10.0.0.1", "10.0.0.2"]),
            (
                "(192.168.1.10:443) -> [10.20.30.40/24]",
                vec!["192.168.1.10:443", "10.20.30.40/24"],
            ),
        ];
        for (input, expected) in positives {
            assert_eq!(
                matched_slices(&engine, input),
                expected,
                "IPv4 positive case failed for `{input}`"
            );
        }

        // Negative non-matches (versions, extra octets, out-of-range octets/CIDR/ports, leading zeros)
        let negatives = [
            "5.10.234-1",
            "5.10.0-34-amd64",
            "1.2.3.4.5",
            "0.1.2.3.4",
            "10.0.0.1.2",
            "256.1.1.1",
            "1.2.3.256",
            "999.999.999.999",
            "01.2.3.4",
            "10.01.0.1",
            "v1.2.3.4",
            "10.0.0.1a",
            "10.0.0.1/33",
            "10.0.0.1/08",
            "10.0.0.1:65536",
            "10.0.0.1:99999",
            "10.0.0.1:080",
            "10.0.0.1/24/32",
            "10.0.0.1:80:90",
        ];
        for input in negatives {
            assert!(
                matched_slices(&engine, input).is_empty(),
                "IPv4 should NOT match `{input}`, got {:?}",
                matched_slices(&engine, input)
            );
        }
    }

    #[test]
    fn ipv6_positive_and_negative_matches() {
        let engine = single_rule_engine(PresetGroup::NetworkAndIds, "preset.net.ipv6");

        let positives = [
            (
                "2001:0db8:85a3:0000:0000:8a2e:0370:7334",
                vec!["2001:0db8:85a3:0000:0000:8a2e:0370:7334"],
            ),
            ("from ::1", vec!["::1"]),
            ("fe80::1", vec!["fe80::1"]),
            ("fe80::", vec!["fe80::"]),
            ("2001:db8::1", vec!["2001:db8::1"]),
            ("2001:db8::8a2e:370:7334", vec!["2001:db8::8a2e:370:7334"]),
            ("1:2:3:4:5:6:7::", vec!["1:2:3:4:5:6:7::"]),
            ("::ffff:192.0.2.128", vec!["::ffff:192.0.2.128"]),
            (
                "0:0:0:0:0:ffff:192.0.2.128",
                vec!["0:0:0:0:0:ffff:192.0.2.128"],
            ),
            ("64:ff9b::192.0.2.33", vec!["64:ff9b::192.0.2.33"]),
            ("[::1]", vec!["[::1]"]),
            ("[::1]:8080", vec!["[::1]:8080"]),
            ("[::]", vec!["[::]"]),
            ("[::]:80", vec!["[::]:80"]),
            ("[2001:db8::1]:443", vec!["[2001:db8::1]:443"]),
            ("[fe80::1%eth0]:22", vec!["[fe80::1%eth0]:22"]),
            ("fe80::1%eth0", vec!["fe80::1%eth0"]),
            (
                "fe80::a00:27ff:fe4e:66a1%en0",
                vec!["fe80::a00:27ff:fe4e:66a1%en0"],
            ),
            ("fe80::1%12", vec!["fe80::1%12"]),
            ("2001:DB8::ABCD", vec!["2001:DB8::ABCD"]),
            ("FE80::1%eth0", vec!["FE80::1%eth0"]),
            ("fe80::1%eth0/64", vec!["fe80::1%eth0/64"]),
            ("2001:db8::/32", vec!["2001:db8::/32"]),
            ("fe80::/10", vec!["fe80::/10"]),
            ("::1/128", vec!["::1/128"]),
            ("::/0", vec!["::/0"]),
            ("fe80::1: unreachable", vec!["fe80::1"]),
            ("[::1],[2001:db8::2]", vec!["[::1]", "[2001:db8::2]"]),
        ];
        for (input, expected) in positives {
            assert_eq!(
                matched_slices(&engine, input),
                expected,
                "IPv6 positive case failed for `{input}`"
            );
        }

        let negatives = [
            "20:45:09",
            "12:34:56",
            "00:00:00",
            "23:59:59.123",
            "std::vec::Vec",
            "crate::engine::CompiledRuleSet",
            "foo::bar",
            "foo::1",
            "::1foo",
            "x :: Int",
            "arr[::1]",
            "items[::2]",
            "arr[2001:db8::1]",
            "aa:bb:cc:dd:ee:ff",
            "00:1A:2B:3C:4D:5E",
            "1:2:3:4",
            "1:2:3:4:5:6:7:8:9",
            "2001::db8::1",
            "1:2:3:4:5:6::7:8",
            "2001:db8::1/129",
            "2001:db8::1/08",
            "[::1]:99999",
            "[2001:db8::1]:65536",
            "localhost:8080",
        ];
        for input in negatives {
            assert!(
                matched_slices(&engine, input).is_empty(),
                "IPv6 should NOT match `{input}`, got {:?}",
                matched_slices(&engine, input)
            );
        }
    }

    #[test]
    fn mac_address_positive_and_negative_matches() {
        let engine = single_rule_engine(PresetGroup::NetworkAndIds, "preset.net.mac");

        assert_eq!(
            matched_slices(
                &engine,
                "link/ether 52:54:00:12:34:56 brd ff:ff:ff:ff:ff:ff"
            ),
            vec!["52:54:00:12:34:56", "ff:ff:ff:ff:ff:ff"]
        );
        for neg in [
            "20:45:09",
            "00:1a:2b:3c:4d:5e:6f",
            "aa:00:1a:2b:3c:4d:5e",
            "2001:0db8:85a3:0000:0000:8a2e:0370:7334",
        ] {
            assert!(
                matched_slices(&engine, neg).is_empty(),
                "MAC should NOT match `{neg}`"
            );
        }
    }

    #[test]
    fn unix_and_powershell_permissions_positive_and_negative_matches() {
        let unix = single_rule_engine(PresetGroup::FilePermissions, "preset.perm.unix");
        let ps = single_rule_engine(PresetGroup::FilePermissions, "preset.perm.powershell");

        let unix_positives = [
            "drwxr-xr-x 2 root root 4096 Dec 28 20:45 data",
            "-rw-r--r-- 1 root root 1024 Dec 28 20:45 box.sh",
            "lrwxrwxrwx 1 root root 11 Dec 28 20:45 python -> python3",
            "crw-rw---- 1 root dialout 4, 64 Dec 28 20:45 ttyS0",
            "brw-rw---- 1 root disk 8, 0 Dec 28 20:45 sda",
            "prw-r--r-- 1 user user 0 Dec 28 20:45 fifo",
            "srwxrwxrwx 1 root root 0 Dec 28 20:45 docker.sock",
            "drwsr-sr-t 2 root root 4096 Dec 28 20:45 tmp",
            "-rwsr-xr-x 1 root root 54096 Dec 28 20:45 sudo",
            "-rwS------ 1 root root 64 Dec 28 20:45 setuid_noexec",
            "drwxr-xr-T 2 root root 4096 Dec 28 20:45 sticky_noexec",
            "drwxr-xr-x@ 5 user staff 160 Dec 28 20:45 Desktop",
            "drwxr-xr-x+ 5 user staff 160 Dec 28 20:45 shared",
            "-rw-r--r--. 1 root root 100 Dec 28 20:45 selinux.conf",
            "---------x 1 root root 0 Dec 28 20:45 exec_only",
        ];
        for line in unix_positives {
            let expected = line.split_whitespace().next().unwrap();
            assert_eq!(
                coalesced_matched_slices(&unix, line),
                vec![expected],
                "Unix perm should match `{expected}` in `{line}`"
            );
        }

        for neg in [
            "----------",
            "---------- 1 root root",
            "-----------",
            "foo-rw-r--r--",
            "-rw-r--r--bar",
            "drwxr-xr-x-",
            "xrw-r--r--",
            "drwxr-xr-z",
        ] {
            assert!(
                matched_slices(&unix, neg).is_empty(),
                "Unix perm should NOT match `{neg}`, got {:?}",
                matched_slices(&unix, neg)
            );
        }

        let ps_positives = [
            "d-----         2025/2/24     10:30                Documents",
            "d-r---         2025/2/24     10:30                Desktop",
            "dar--l         2025/2/24     10:30                Links",
            "darhsl         2025/2/24     10:30                AllFlags",
            "-a----         2025/2/24     10:30           1024 notes.txt",
            "-a-h--         2025/2/24     10:30            256 .gitignore",
            "l-----         2025/2/24     10:30                symlink",
            "lar--l",
            "-arhs-",
            "--r---",
            "---h--",
            "----s-",
            "-----l",
        ];
        for line in ps_positives {
            let expected = line.split_whitespace().next().unwrap();
            assert_eq!(
                coalesced_matched_slices(&ps, line),
                vec![expected],
                "PowerShell mode should match `{expected}` in `{line}`"
            );
        }

        for neg in [
            "------",
            "----                 -------------         ------ ----",
            "D-----",
            "d------",
            "foo-a----",
            "-a----bar",
            "--a---",
            "d-x---",
        ] {
            assert!(
                matched_slices(&ps, neg).is_empty(),
                "PowerShell mode should NOT match `{neg}`, got {:?}",
                matched_slices(&ps, neg)
            );
        }
    }

    #[test]
    fn date_and_timestamp_formats_positive_and_negative_matches() {
        let dates_engine = HighlighterEngine::new(true, &preset_rules(PresetGroup::DatesAndTimes));

        // 1. ISO-8601 timestamps
        let iso_positives = [
            "2026-06-15T12:34:56Z",
            "2026-06-15T12:34:56.123456Z",
            "2026-06-15T12:34:56+08:00",
            "2026-06-15T12:34:56-0500",
            "2026-06-15 12:34:56",
            "2026-06-15 12:34:56,789",
            "2026/06/15 12:34:56",
            "2026/6/5 09:05:01",
        ];
        for ts in iso_positives {
            assert_eq!(
                matched_slices(&dates_engine, ts),
                vec![ts],
                "ISO timestamp should match `{ts}` as one span"
            );
        }

        // 2. Numeric dates (`yyyy-MM-dd` and `yyyy/MM/dd`)
        for (input, expected) in [
            ("2025-02-24", vec!["2025-02-24"]),
            ("(2025-02-24)", vec!["2025-02-24"]),
            ("2026/12/28", vec!["2026/12/28"]),
            ("2025/2/24", vec!["2025/2/24"]),
            ("backup-2026-12-28.tar.gz", vec!["2026-12-28"]),
            ("1999-12-31", vec!["1999-12-31"]),
        ] {
            assert_eq!(
                matched_slices(&dates_engine, input),
                expected,
                "Numeric date failed for `{input}`"
            );
        }

        // 3. Compact dates (`yyyyMMdd`)
        for (input, expected) in [
            ("20261228", vec!["20261228"]),
            ("20250224", vec!["20250224"]),
            ("19991231", vec!["19991231"]),
            ("20000229", vec!["20000229"]),
            ("backup_20261228.tar.gz", vec!["20261228"]),
            ("app-20260101.log", vec!["20260101"]),
            ("20260101,20260102", vec!["20260101", "20260102"]),
        ] {
            assert_eq!(
                matched_slices(&dates_engine, input),
                expected,
                "Compact date failed for `{input}`"
            );
        }

        // 4. Month-name dates (all 12 months, 3-letter & full, case-insensitive, weekday/time/year forms)
        let month_positives = [
            "Mon Dec 28 20:45:09 2026",
            "Mon Dec  8 20:45:09 2026",
            "Mon Dec 28 20:45:09 UTC 2026",
            "Mon Dec 28 20:45:09 +0800 2026",
            "Mon Dec 28 20:45:09 2026 +0800",
            "28 Dec, 2026",
            "Dec 28 20:45:09",
            "Dec 28 20:45",
            "Dec 28  2025",
            "Dec 28, 2026",
            "December 28, 2026",
            "Monday, December 28, 2026",
            "Dec 28",
            "28 Dec 2026",
            "28 December 2026",
            "Mon, 28 Dec 2026 20:45:09 GMT",
            "Mon, 28 Dec 2026 20:45:09 +0800",
            "MAR 15",
            "JUN 04",
            "15-Mar-2026",
            "15-MAR-2026 12:34:56",
            "28/Dec/2026:20:45:09 +0000",
            "Dec-28-2026",
            "jan 1",
            "January 01",
            "feb 14",
            "February 28",
            "mar 3",
            "March 31",
            "apr 10",
            "April 30",
            "May 5",
            "may 20",
            "jun 4",
            "June 15",
            "jul 7",
            "July 4",
            "aug 8",
            "August 19",
            "sep 9",
            "Sept 10",
            "September 30",
            "oct 31",
            "October 12",
            "nov 11",
            "November 25",
            "dec 25",
        ];
        for sample in month_positives {
            assert_eq!(
                matched_slices(&dates_engine, sample),
                vec![sample],
                "Month-name date should match `{sample}` as a single span"
            );
        }

        // Month-name date does NOT swallow log level keyword after time
        assert_eq!(
            matched_slices(&dates_engine, "Dec 28 20:45:09 INFO starting"),
            vec!["Dec 28 20:45:09"]
        );

        // 5. Negative non-matches across all date rules
        let negatives = [
            "12345678",
            "99991231",
            "00000101",
            "20260001",
            "20261301",
            "20260100",
            "20260132",
            "20260230",
            "20260431",
            "202612281",
            "120261228",
            "0x20261228",
            "dead20261228",
            "20261228beef",
            "a29f788aab53",
            "2025-13-01",
            "2025-02-30",
            "2025-04-31",
            "1234-05-06",
            "12025-02-24",
            "2025-02-240",
            "2026-06-15T25:00:00Z",
            "5.10.234-1",
            "may be",
            "step 3 may fail",
            "exit code 1 may indicate error",
            "Dec 32",
            "Jun 00",
            "Mar 15px",
            "myDec 28",
            "feature-may-1",
            "Dec 2026",
            "20:45:09",
        ];
        for neg in negatives {
            assert!(
                matched_slices(&dates_engine, neg).is_empty(),
                "Date rules should NOT match `{neg}`, got {:?}",
                matched_slices(&dates_engine, neg)
            );
        }
    }

    #[test]
    fn http_status_strict_boundaries_prevent_false_positives() {
        let engine = HighlighterEngine::new(true, &preset_rules(PresetGroup::HttpStatus));

        for (input, expected) in [
            ("HTTP/1.1 200 OK", vec!["200"]),
            ("HTTP/2 204", vec!["204"]),
            ("status=404", vec!["404"]),
            ("status: 429", vec!["429"]),
            ("ERROR: upstream 502", vec!["502"]),
            ("[500] (503)", vec!["500", "503"]),
            ("200 201 204", vec!["200", "201", "204"]),
        ] {
            assert_eq!(
                matched_slices(&engine, input),
                expected,
                "HTTP status positive failed for `{input}`"
            );
        }

        for neg in [
            "5.10.234-1",
            "5.10.200-1",
            "142.249.36.198",
            "10.0.200.1",
            "src/main.rs:204",
            "app.py:404",
            "server.go:500",
            "512 MB",
            "443",
            "234",
            "256",
            "0.200",
            "200%",
            "500ms",
            "/api/404",
            "sha-512",
            "404.html",
        ] {
            assert!(
                matched_slices(&engine, neg).is_empty(),
                "HTTP status should NOT match `{neg}`, got {:?}",
                matched_slices(&engine, neg)
            );
        }
    }

    #[test]
    fn priority_overlaps_preserve_composite_tokens_and_cjk_capture_offsets() {
        let engine = HighlighterEngine::new(true, &default_preset_rules());

        // URL beats embedded IPv4, port, date, and HTTP status
        assert_eq!(
            matched_slices(&engine, "See https://10.0.0.1:8080/logs/2026-06-15/404."),
            vec!["https://10.0.0.1:8080/logs/2026-06-15/404"]
        );

        // Bracketed IPv6 URL stays one single URL span
        assert_eq!(
            matched_slices(&engine, "curl https://[2001:db8::1]:8443/health"),
            vec!["https://[2001:db8::1]:8443/health"]
        );

        // IPv6 beats IPv4 inside IPv4-mapped IPv6
        assert_eq!(
            matched_slices(&engine, "peer ::ffff:192.0.2.128 connected"),
            vec!["::ffff:192.0.2.128"]
        );

        // UUID beats compact yyyyMMdd date in its first 8 hex digits
        assert_eq!(
            matched_slices(&engine, "id=20261228-e29b-41d4-a716-446655440000"),
            vec!["20261228-e29b-41d4-a716-446655440000"]
        );

        // IPv4:port beats HTTP status on port 404/500/200
        assert_eq!(
            matched_slices(&engine, "dial 10.0.200.1:404 failed"),
            vec!["10.0.200.1:404"]
        );

        // CJK multi-byte row with `(?P<hl>...)` capture rules maps terminal columns accurately
        let cjk = "日期2026-12-28地址10.0.0.1完毕";
        // 日(0..2) 期(2..4) 2026-12-28(4..14) 地(14..16) 址(16..18) 10.0.0.1(18..26) 完(26..28) 毕(28..30)
        let col_map = build_col_map(cjk);
        let mut spans = Vec::new();
        engine.highlight_row(cjk, Some(&col_map), &mut spans);
        assert_eq!(spans.len(), 2);
        assert_eq!((spans[0].start_col, spans[0].end_col), (4, 14));
        assert_eq!((spans[1].start_col, spans[1].end_col), (18, 26));
    }

    #[test]
    fn legacy_saved_config_migrates_cleanly_without_clobbering_user_edits() {
        // Simulate a v2.0.2 (legacy v1) saved config without `builtin_version`
        let legacy_json = serde_json::json!({
            "enabled": true,
            "rules": [
                {
                    "id": "preset.http.2xx",
                    "name": "HTTP 2xx",
                    "pattern": LEGACY_HTTP_2XX_PATTERN,
                    "kind": "regex",
                    "case_insensitive": false,
                    "whole_word": false,
                    "fg": { "r": 52, "g": 211, "b": 153 },
                    "bg": null,
                    "bold": false,
                    "italic": false,
                    "underline": false,
                    "priority": 70,
                    "enabled": true
                },
                {
                    "id": "preset.http.4xx",
                    "name": "HTTP 4xx",
                    "pattern": r"\b404\b",
                    "kind": "regex",
                    "case_insensitive": false,
                    "whole_word": false,
                    "fg": { "r": 251, "g": 191, "b": 36 },
                    "bg": null,
                    "bold": true,
                    "italic": false,
                    "underline": false,
                    "priority": 65,
                    "enabled": false
                },
                {
                    "id": "preset.net.ipv4",
                    "name": "IPv4",
                    "pattern": LEGACY_IPV4_PATTERN,
                    "kind": "regex",
                    "case_insensitive": false,
                    "whole_word": false,
                    "fg": { "r": 45, "g": 212, "b": 191 },
                    "bg": null,
                    "bold": false,
                    "italic": false,
                    "underline": false,
                    "priority": 85,
                    "enabled": true
                },
                {
                    "id": "preset.net.timestamp",
                    "name": "ISO Timestamp",
                    "pattern": LEGACY_TIMESTAMP_PATTERN,
                    "kind": "regex",
                    "case_insensitive": false,
                    "whole_word": false,
                    "fg": { "r": 148, "g": 163, "b": 184 },
                    "bg": null,
                    "bold": false,
                    "italic": false,
                    "underline": false,
                    "priority": 95,
                    "enabled": true
                },
                {
                    "id": "preset.git.removed",
                    "name": "Git Diff Removed",
                    "pattern": LEGACY_GIT_REMOVED_PATTERN,
                    "kind": "regex",
                    "case_insensitive": false,
                    "whole_word": false,
                    "fg": { "r": 251, "g": 113, "b": 133 },
                    "bg": null,
                    "bold": false,
                    "italic": false,
                    "underline": false,
                    "priority": 115,
                    "enabled": true
                },
                {
                    "id": "custom.rule.1",
                    "name": "My Custom",
                    "pattern": "DEPLOY_OK",
                    "kind": "keyword",
                    "case_insensitive": true,
                    "whole_word": true,
                    "fg": { "r": 96, "g": 165, "b": 250 },
                    "bg": null,
                    "bold": true,
                    "italic": false,
                    "underline": false,
                    "priority": 12,
                    "enabled": true
                }
            ]
        })
        .to_string();

        let mut table = toml::map::Map::new();
        table.insert("enabled".to_string(), toml::Value::Boolean(true));
        table.insert("config_json".to_string(), toml::Value::String(legacy_json));
        let migrated = HighlighterConfig::from_toml(Some(&toml::Value::Table(table)));

        assert_eq!(migrated.builtin_version, CURRENT_BUILTIN_VERSION);

        // Unmodified legacy HTTP 2xx upgraded and reprioritized
        let http2 = migrated
            .rules
            .iter()
            .find(|r| r.id == "preset.http.2xx")
            .unwrap();
        assert_eq!(http2.pattern, HTTP_2XX_PATTERN);
        assert_eq!(http2.priority, 84);

        // User-customized HTTP 4xx pattern AND disabled state preserved untouched
        let http4 = migrated
            .rules
            .iter()
            .find(|r| r.id == "preset.http.4xx")
            .unwrap();
        assert_eq!(http4.pattern, r"\b404\b");
        assert!(!http4.enabled);

        // Unmodified legacy IPv4 upgraded
        let ipv4 = migrated
            .rules
            .iter()
            .find(|r| r.id == "preset.net.ipv4")
            .unwrap();
        assert_eq!(ipv4.pattern, IPV4_PATTERN);
        assert_eq!(ipv4.priority, 62);

        // Unmodified legacy Git Diff Removed hardened and disabled by default
        let git_rem = migrated
            .rules
            .iter()
            .find(|r| r.id == "preset.git.removed")
            .unwrap();
        assert_eq!(git_rem.pattern, GIT_REMOVED_PATTERN);
        assert!(!git_rem.enabled);

        // Custom user rule preserved intact
        assert!(migrated.rules.iter().any(|r| r.id == "custom.rule.1"));

        // Newly added built-in rules appended cleanly
        for new_id in [
            "preset.net.ipv6",
            "preset.net.mac",
            "preset.date.month_name",
            "preset.date.numeric",
            "preset.date.compact",
            "preset.perm.unix",
            "preset.perm.powershell",
        ] {
            assert!(
                migrated.rules.iter().any(|r| r.id == new_id && r.enabled),
                "migrated config should include enabled {new_id}"
            );
        }

        // Once migrated to v2, deleting a rule persists and is NOT resurrected on reload
        let mut after_delete = migrated;
        after_delete.rules.retain(|r| r.id != "preset.net.ipv6");
        let saved = after_delete.to_toml();
        let reloaded = HighlighterConfig::from_toml(Some(&saved));
        assert!(!reloaded.rules.iter().any(|r| r.id == "preset.net.ipv6"));

        // An intentionally empty legacy config stays empty
        let empty_legacy = r#"{"enabled":true,"rules":[]}"#;
        let restored_empty = HighlighterConfig::from_json_str(empty_legacy).unwrap();
        assert_eq!(restored_empty.rules, [] as [HighlightRule; 0]);
        assert_eq!(restored_empty.builtin_version, CURRENT_BUILTIN_VERSION);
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

    #[test]
    fn unix_permissions_section_coloring_emits_distinct_spans() {
        let unix = single_rule_engine(PresetGroup::FilePermissions, "preset.perm.unix");
        let dir_sky = Some(RgbColor::new(56, 189, 248));
        let link_cyan = Some(RgbColor::new(34, 211, 238));
        let special_pink = Some(RgbColor::new(244, 114, 182));
        let owner_green = Some(RgbColor::new(74, 222, 128));
        let group_amber = Some(RgbColor::new(251, 191, 36));
        let other_orange = Some(RgbColor::new(251, 146, 60));
        let acl_violet = Some(RgbColor::new(167, 139, 250));
        let dash_slate = Some(PERM_DASH_SLATE);

        assert_eq!(
            matched_sections(&unix, "drwxr-xr-x 2 root root 4096 data"),
            vec![
                ("d", dir_sky, true),
                ("rwx", owner_green, false),
                ("r-x", group_amber, false),
                ("r-x", other_orange, false),
            ]
        );
        assert_eq!(
            matched_sections(&unix, "-rw-r--r-- 1 root root 1024 box.sh"),
            vec![
                ("-", dash_slate, false),
                ("rw-", owner_green, false),
                ("r--", group_amber, false),
                ("r--", other_orange, false),
            ]
        );
        assert_eq!(
            matched_sections(&unix, "-rw------- 1 user user 411 id_ed25519"),
            vec![
                ("-", dash_slate, false),
                ("rw-", owner_green, false),
                ("------", dash_slate, false),
            ]
        );
        assert_eq!(
            matched_sections(&unix, "lrwxrwxrwx 1 root root 7 sh -> dash"),
            vec![
                ("l", link_cyan, true),
                ("rwx", owner_green, false),
                ("rwx", group_amber, false),
                ("rwx", other_orange, false),
            ]
        );
        assert_eq!(
            matched_sections(&unix, "crw-rw---- 1 root dialout 4, 64 ttyS0"),
            vec![
                ("c", special_pink, true),
                ("rw-", owner_green, false),
                ("rw-", group_amber, false),
                ("---", dash_slate, false),
            ]
        );
        assert_eq!(
            matched_sections(&unix, "-rwsr-sr-t+ 1 root root 1234 suid"),
            vec![
                ("-", dash_slate, false),
                ("rws", owner_green, false),
                ("r-s", group_amber, false),
                ("r-t", other_orange, false),
                ("+", acl_violet, true),
            ]
        );
        assert_eq!(
            matched_sections(&unix, "---------x 1 root root 0 exec_only"),
            vec![("-------", dash_slate, false), ("--x", other_orange, false)]
        );
        // Adjacent tokens sharing a comma delimiter both get full section coloring.
        assert_eq!(
            coalesced_matched_slices(&unix, "drwxr-xr-x,lrwxrwxrwx"),
            vec!["drwxr-xr-x", "lrwxrwxrwx"]
        );
    }

    #[test]
    fn powershell_mode_section_coloring_emits_distinct_spans() {
        let ps = single_rule_engine(PresetGroup::FilePermissions, "preset.perm.powershell");
        let dir_sky = Some(RgbColor::new(56, 189, 248));
        let link_cyan = Some(RgbColor::new(34, 211, 238));
        let arc_green = Some(RgbColor::new(74, 222, 128));
        let ro_amber = Some(RgbColor::new(251, 191, 36));
        let hid_violet = Some(RgbColor::new(167, 139, 250));
        let sys_red = Some(RgbColor::new(248, 113, 113));
        let dash_slate = Some(PERM_DASH_SLATE);

        assert_eq!(
            matched_sections(&ps, "d-----         2025/2/24     10:30 Documents"),
            vec![("d", dir_sky, true), ("-----", dash_slate, false)]
        );
        assert_eq!(
            matched_sections(&ps, "-a----         2025/2/24     10:30 notes.txt"),
            vec![
                ("-", dash_slate, false),
                ("a", arc_green, false),
                ("----", dash_slate, false),
            ]
        );
        assert_eq!(
            matched_sections(&ps, "darhsl         2025/2/24     10:30 AllFlags"),
            vec![
                ("d", dir_sky, true),
                ("a", arc_green, false),
                ("r", ro_amber, false),
                ("h", hid_violet, false),
                ("s", sys_red, true),
                ("l", link_cyan, true),
            ]
        );
        assert_eq!(
            matched_sections(&ps, "-arhs-"),
            vec![
                ("-", dash_slate, false),
                ("a", arc_green, false),
                ("r", ro_amber, false),
                ("h", hid_violet, false),
                ("s", sys_red, true),
                ("-", dash_slate, false),
            ]
        );
        assert_eq!(
            matched_sections(&ps, "l-----"),
            vec![("l", link_cyan, true), ("-----", dash_slate, false)]
        );
        assert_eq!(
            matched_sections(&ps, "-----l"),
            vec![("-----", dash_slate, false), ("l", link_cyan, true)]
        );
        // Adjacent comma-separated modes both highlight cleanly.
        assert_eq!(
            coalesced_matched_slices(&ps, "d-----,-a----"),
            vec!["d-----", "-a----"]
        );
    }

    #[test]
    fn general_capture_group_coloring_handles_indices_names_commas_nesting_optional_and_cjk() {
        let cyan = RgbColor::new(34, 211, 238);
        let green = RgbColor::new(74, 222, 128);
        let amber = RgbColor::new(251, 191, 36);
        let slate = RgbColor::new(148, 163, 184);
        let red = RgbColor::new(248, 113, 113);

        // 1. Indexed capture groups + empty base style (unmatched separator `=` stays unstyled)
        let kv_rule = HighlightRule {
            id: "test.kv".to_string(),
            name: "KV".to_string(),
            pattern: r"\b(\w+)=([A-Za-z0-9._-]+)".to_string(),
            kind: RuleKind::Regex,
            case_insensitive: false,
            whole_word: false,
            fg: None,
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            priority: 40,
            enabled: true,
            group_styles: vec![
                CaptureGroupStyle::new("1", Some(cyan), None, true, false, false),
                CaptureGroupStyle::new("2", Some(green), None, false, false, false),
            ],
        };
        let kv_engine = HighlighterEngine::new(true, &[kv_rule]);
        assert!(kv_engine.is_enabled());
        assert_eq!(
            matched_sections(&kv_engine, "env=prod region=us-east"),
            vec![
                ("env", Some(cyan), true),
                ("prod", Some(green), false),
                ("region", Some(cyan), true),
                ("us-east", Some(green), false),
            ]
        );

        // 2. Optional and zero-length capture groups + comma-separated selector
        let opt_rule = HighlightRule {
            id: "test.opt".to_string(),
            name: "Optional".to_string(),
            pattern: r"(?P<proto>https?)://(?P<empty>)(?P<host>[a-z.]+)(?::(?P<port>\d+))?"
                .to_string(),
            kind: RuleKind::Regex,
            case_insensitive: false,
            whole_word: false,
            fg: Some(slate),
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            priority: 50,
            enabled: true,
            group_styles: vec![
                CaptureGroupStyle::new("proto,port", Some(amber), None, true, false, false),
                CaptureGroupStyle::new("empty", Some(red), None, true, false, false),
                CaptureGroupStyle::new("host", Some(cyan), None, false, false, false),
            ],
        };
        let opt_engine = HighlighterEngine::new(true, &[opt_rule]);
        // Without optional :port (zero-length `empty` emits no span)
        assert_eq!(
            matched_sections(&opt_engine, "https://example.com"),
            vec![
                ("https", Some(amber), true),
                ("://", Some(slate), false),
                ("example.com", Some(cyan), false),
            ]
        );
        // With optional :port
        assert_eq!(
            matched_sections(&opt_engine, "http://api.local:8080"),
            vec![
                ("http", Some(amber), true),
                ("://", Some(slate), false),
                ("api.local", Some(cyan), false),
                (":", Some(slate), false),
                ("8080", Some(amber), true),
            ]
        );

        // 3. Nested capture groups: narrower inner group overrides wrapping outer group cleanly
        let nested_rule = HighlightRule {
            id: "test.nested".to_string(),
            name: "Nested".to_string(),
            pattern: r"(?P<outer>\[(?P<inner>[A-Z]+)\])".to_string(),
            kind: RuleKind::Regex,
            case_insensitive: false,
            whole_word: false,
            fg: None,
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            priority: 30,
            enabled: true,
            group_styles: vec![
                CaptureGroupStyle::new("outer", Some(slate), None, false, false, false),
                CaptureGroupStyle::new("inner", Some(green), None, true, false, false),
            ],
        };
        let nested_engine = HighlighterEngine::new(true, &[nested_rule]);
        assert_eq!(
            matched_sections(&nested_engine, "status [OK] done"),
            vec![
                ("[", Some(slate), false),
                ("OK", Some(green), true),
                ("]", Some(slate), false),
            ]
        );

        // 4. Cross-rule overlap resolution: higher-priority keyword splits multi-span group rule
        let group_rule = HighlightRule {
            id: "test.pair".to_string(),
            name: "Pair".to_string(),
            pattern: r"(?P<lhs>\w+):(?P<rhs>\w+)".to_string(),
            kind: RuleKind::Regex,
            case_insensitive: false,
            whole_word: false,
            fg: Some(slate),
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            priority: 60,
            enabled: true,
            group_styles: vec![
                CaptureGroupStyle::new("lhs", Some(cyan), None, false, false, false),
                CaptureGroupStyle::new("rhs", Some(green), None, false, false, false),
            ],
        };
        let high_kw = test_kw("err", "ERR", false, false, red, 10);
        let combined = HighlighterEngine::new(true, &[group_rule, high_kw]);
        assert_eq!(
            matched_sections(&combined, "code:myERRval"),
            vec![
                ("code", Some(cyan), false),
                (":", Some(slate), false),
                ("my", Some(green), false),
                ("ERR", Some(red), true),
                ("val", Some(green), false),
            ]
        );

        // 5. CJK wide-char column mapping with capture groups
        let perm_engine = HighlighterEngine::new(true, &preset_rules(PresetGroup::FilePermissions));
        let cjk_line = "目录 drwxr-xr-x 权限 d-r---";
        // 目(0..2) 录(2..4) ' '(4..5) d(5..6) rwx(6..9) r-x(9..12) r-x(12..15) ' '(15..16)
        // 权(16..18) 限(18..20) ' '(20..21) d(21..22) -(22..23) r(23..24) ---(24..27)
        let col_map = build_col_map(cjk_line);
        let mut spans = Vec::new();
        perm_engine.highlight_row(cjk_line, Some(&col_map), &mut spans);
        let cols: Vec<(u16, u16)> = spans.iter().map(|s| (s.start_col, s.end_col)).collect();
        assert_eq!(
            cols,
            vec![
                (5, 6),
                (6, 9),
                (9, 12),
                (12, 15),
                (21, 22),
                (22, 23),
                (23, 24),
                (24, 27),
            ]
        );

        // 6. Pattern inspection deduplicates alternation variants and validates selectors
        let unix_insp = inspect_rule_pattern(UNIX_PERM_PATTERN, RuleKind::Regex, false, false);
        assert!(unix_insp.error.is_none());
        let names: Vec<String> = unix_insp
            .capture_groups
            .iter()
            .map(RegexCaptureGroupInfo::selector)
            .collect();
        assert_eq!(
            names,
            vec!["dir", "link", "special", "owner", "group", "other", "acl"]
        );
        assert!(unix_insp.matches_selector("owner"));
        assert!(unix_insp.matches_selector("dir,link"));
        assert!(!unix_insp.matches_selector("nonexistent"));

        // 7. JSON deserialization accepts both string and integer group selectors + backward compat
        let raw_json = r#"{
            "id": "custom.int",
            "name": "Int Group",
            "pattern": "(\\w+)=(\\d+)",
            "kind": "regex",
            "group_styles": [
                { "group": 1, "fg": { "r": 34, "g": 211, "b": 238 }, "bold": true },
                { "group": "2", "fg": { "r": 74, "g": 222, "b": 128 } }
            ]
        }"#;
        let parsed: HighlightRule = serde_json::from_str(raw_json).unwrap();
        assert_eq!(parsed.group_styles.len(), 2);
        assert_eq!(parsed.group_styles[0].group, "1");
        assert_eq!(parsed.group_styles[1].group, "2");
        assert!(parsed.group_styles[0].bold);
        assert!(!parsed.group_styles[1].bold);
    }

    #[test]
    fn v2_saved_config_migrates_unmodified_permission_rules_without_clobbering_edits() {
        let v2_json = serde_json::json!({
            "enabled": true,
            "builtin_version": 2,
            "rules": [
                {
                    "id": "preset.perm.unix",
                    "name": "Unix Permissions",
                    "pattern": LEGACY_V2_UNIX_PERM_PATTERN,
                    "kind": "regex",
                    "case_insensitive": false,
                    "whole_word": false,
                    "fg": { "r": 251, "g": 146, "b": 60 },
                    "bg": null,
                    "bold": false,
                    "italic": false,
                    "underline": false,
                    "priority": 58,
                    "enabled": true
                },
                {
                    "id": "preset.perm.powershell",
                    "name": "PowerShell Mode",
                    "pattern": r"\bd-----\b",
                    "kind": "regex",
                    "case_insensitive": false,
                    "whole_word": false,
                    "fg": { "r": 251, "g": 146, "b": 60 },
                    "bg": null,
                    "bold": false,
                    "italic": false,
                    "underline": false,
                    "priority": 58,
                    "enabled": false
                }
            ]
        })
        .to_string();

        let migrated = HighlighterConfig::from_json_str(&v2_json).unwrap();
        assert_eq!(migrated.builtin_version, CURRENT_BUILTIN_VERSION);

        // Unmodified v2 Unix Permissions upgraded to section coloring
        let unix = migrated
            .rules
            .iter()
            .find(|r| r.id == "preset.perm.unix")
            .unwrap();
        assert_eq!(unix.pattern, UNIX_PERM_PATTERN);
        assert_eq!(unix.fg, Some(PERM_DASH_SLATE));
        assert_eq!(unix.group_styles, unix_perm_group_styles());

        // User-customized PowerShell Mode preserved untouched
        let ps = migrated
            .rules
            .iter()
            .find(|r| r.id == "preset.perm.powershell")
            .unwrap();
        assert_eq!(ps.pattern, r"\bd-----\b");
        assert!(!ps.enabled);
        assert_eq!(ps.group_styles, [] as [CaptureGroupStyle; 0]);

        // Rules deleted in v2 (e.g. preset.net.ipv6) are NOT resurrected during v2 -> v3
        assert!(!migrated.rules.iter().any(|r| r.id == "preset.net.ipv6"));
    }
}
