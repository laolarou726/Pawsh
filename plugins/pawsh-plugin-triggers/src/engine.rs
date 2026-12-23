//! High-performance two-stage Output Trigger Matcher Engine (`Aho-Corasick` + `RegexSet`),
//! scope matching (Global / Host & Profile globs), capture substitution (`$1` / `${name}`),
//! and escape sequence expansion (`\r`, `\n`, `\t`, `\x03`, `\e`, `\u{XXXX}`).
//!
//! Designed for microsecond line evaluation with lock-free `ArcSwap<CompiledRuleSet>` snapshots
//! compiled once per rule-set mutation so the VTE hot path is never blocked.

use crate::guardrails::TriggerGuardrails;
use crate::i18n::TriggersKey;
use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use arc_swap::ArcSwap;
use pawsh_core::SessionTarget;
use pawsh_plugin_api::NotificationUrgency;
use regex::{Captures, Regex, RegexBuilder, RegexSet, RegexSetBuilder};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use uuid::Uuid;

static DEFAULT_BUILTIN_RULES: OnceLock<Vec<TriggerRule>> = OnceLock::new();
static DEFAULT_COMPILED_SET: OnceLock<Arc<CompiledTriggerSet>> = OnceLock::new();
static EMPTY_COMPILED_SET: OnceLock<Arc<CompiledTriggerSet>> = OnceLock::new();

fn empty_compiled_set() -> Arc<CompiledTriggerSet> {
    Arc::clone(EMPTY_COMPILED_SET.get_or_init(|| Arc::new(CompiledTriggerSet::default())))
}

fn default_compiled_set() -> Arc<CompiledTriggerSet> {
    Arc::clone(DEFAULT_COMPILED_SET.get_or_init(|| {
        let rules = DEFAULT_BUILTIN_RULES.get_or_init(TriggerRule::builtin_defaults);
        Arc::new(CompiledTriggerSet::compile(rules))
    }))
}

const REGEX_SIZE_LIMIT_BYTES: usize = 4 * 1024 * 1024;
const REGEX_DFA_SIZE_LIMIT_BYTES: usize = 2 * 1024 * 1024;

/// Match engine strategy for a [`TriggerRule`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerMatchMode {
    /// Fast literal keyword matched directly via SIMD `AhoCorasick`.
    Keyword,
    /// Regular expression gated by optional `AhoCorasick` prefilter + single-pass `RegexSet`.
    #[default]
    Regex,
}

/// Legacy overly-broad built-in pattern for `builtin.env.prod_banner` (auto-migrated on load).
pub const LEGACY_BUILTIN_PROD_BANNER_PATTERN: &str = r"(?i)\b(?:PRODUCTION|PROD-CLUSTER|PROD-DB)\b";

/// Banner-context-aware pattern for `builtin.env.prod_banner` so ordinary mentions of
/// `production` in logs, builds, or dev warnings never trigger production isolation.
pub const SMART_BUILTIN_PROD_BANNER_PATTERN: &str = r"(?i)^\s*(?:[*=#!>|]{1,4}\s*)?(?:(?:WARNING|CAUTION|DANGER|ALERT)\s*[:!\-–—]+\s*(?:PRODUCTION|PROD-(?:CLUSTER|DB|ENV|SERVER))\b|(?:WELCOME\s+TO|(?:YOU\s+ARE\s+)?(?:CONNECTED|LOGGED\s+IN(?:\s+TO|TO)))\s+(?:THE\s+)?(?:PRODUCTION|PROD-(?:CLUSTER|DB|ENV|SERVER))\b|ENVIRONMENT\s*[:=]\s*(?:PRODUCTION|PROD)\b|(?:PRODUCTION|PROD)\s+(?:ENVIRONMENT|SERVER|CLUSTER|DATABASE)\b|\[(?:PRODUCTION|PROD-(?:CLUSTER|DB|ENV))\])";

/// High-level discriminant for UI scope selector chips.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TriggerScopeKind {
    Global,
    RemoteOnly,
    Scoped,
}

/// Scope restricting where a [`TriggerRule`] is active.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TriggerScope {
    /// Active across all local and remote terminal sessions.
    #[default]
    Global,
    /// Active only on remote sessions (SSH/mosh/telnet/etc.) or while an interactive remote
    /// command (`ssh`, `mosh`, `telnet`, `kubectl exec`, `docker exec`, …) runs in a local shell.
    RemoteOnly,
    /// Active only when session hostname, target label, subtitle, or profile ID matches any
    /// glob pattern (e.g. `"prod-*"`, `"*.internal"`, `"bastion"`).
    Scoped {
        #[serde(default)]
        patterns: Vec<String>,
    },
}

impl TriggerScope {
    pub fn kind(&self) -> TriggerScopeKind {
        match self {
            Self::Global => TriggerScopeKind::Global,
            Self::RemoteOnly => TriggerScopeKind::RemoteOnly,
            Self::Scoped { .. } => TriggerScopeKind::Scoped,
        }
    }

    pub fn is_global(&self) -> bool {
        matches!(self, Self::Global)
    }

    pub fn is_remote_only(&self) -> bool {
        matches!(self, Self::RemoteOnly)
    }

    pub fn patterns(&self) -> &[String] {
        match self {
            Self::Global | Self::RemoteOnly => &[],
            Self::Scoped { patterns } => patterns,
        }
    }

    /// Evaluates whether `meta` is within this rule's scope.
    pub fn matches_session(&self, meta: &SessionMatchMetadata) -> bool {
        match self {
            Self::Global => true,
            Self::RemoteOnly => meta.is_remote_context(),
            Self::Scoped { patterns } => {
                if patterns.is_empty() {
                    return false;
                }
                let candidates = meta.candidate_strings();
                if candidates.is_empty() {
                    return false;
                }
                patterns.iter().any(|pat| {
                    let p = pat.trim();
                    !p.is_empty() && candidates.iter().any(|cand| glob_match_ci(p, cand))
                })
            }
        }
    }
}

/// Session-logging action mode cooperating with `pawsh.recorder`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionLogActionMode {
    #[default]
    Toggle,
    Start,
    Stop,
}

impl SessionLogActionMode {
    pub const ALL: [Self; 3] = [Self::Toggle, Self::Start, Self::Stop];

    pub const fn i18n_key(self) -> &'static str {
        self.msg_key().key()
    }

    #[inline]
    pub const fn msg_key(self) -> TriggersKey {
        match self {
            Self::Toggle => TriggersKey::LogModeToggle,
            Self::Start => TriggersKey::LogModeStart,
            Self::Stop => TriggersKey::LogModeStop,
        }
    }

    pub const fn recorder_command_id(self) -> &'static str {
        match self {
            Self::Toggle => "pawsh.recorder.toggle_recording",
            Self::Start => "pawsh.recorder.start",
            Self::Stop => "pawsh.recorder.stop",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&m| m == self).unwrap_or(0)
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::Toggle)
    }
}

/// High-level discriminant for UI action-type segmented selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TriggerActionKind {
    SendText,
    Notify,
    HighlightBadge,
    OverrideEnvPreset,
    ToggleSessionLogging,
}

impl TriggerActionKind {
    pub const ALL: [Self; 5] = [
        Self::SendText,
        Self::Notify,
        Self::HighlightBadge,
        Self::OverrideEnvPreset,
        Self::ToggleSessionLogging,
    ];

    pub const fn i18n_key(self) -> &'static str {
        self.msg_key().key()
    }

    #[inline]
    pub const fn msg_key(self) -> TriggersKey {
        match self {
            Self::SendText => TriggersKey::ActionKindSendText,
            Self::Notify => TriggersKey::ActionKindNotify,
            Self::HighlightBadge => TriggersKey::ActionKindBadge,
            Self::OverrideEnvPreset => TriggersKey::ActionKindEnvPreset,
            Self::ToggleSessionLogging => TriggersKey::ActionKindLogging,
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&k| k == self).unwrap_or(0)
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::Notify)
    }
}

/// Concrete action executed when a [`TriggerRule`] matches and passes guardrails.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TriggerAction {
    /// Expect-style text / key sequence sent back to the matched session PTY.
    SendText {
        text: String,
        #[serde(default)]
        append_newline: bool,
        /// Redacts the sent text inside the trigger audit log (recommended for passwords/tokens).
        #[serde(default)]
        mask_in_log: bool,
    },
    /// Emits a structured desktop notification & in-app toast alert.
    Notify {
        title_template: String,
        body_template: String,
        #[serde(default)]
        urgency: NotificationUrgency,
    },
    /// Applies a temporary highlight / tab & pane badge with automatic TTL expiration.
    HighlightBadge {
        badge_text: String,
        color_hex: String,
        /// Time-to-live in milliseconds (clamped `500..=300_000`).
        ttl_ms: u64,
    },
    /// Overrides the active session's visual environment isolation preset (`prod`/`staging`/`dev`/etc.).
    OverrideEnvPreset { preset_id: String },
    /// Cooperates with `pawsh.recorder` to start, stop, or toggle session recording.
    ToggleSessionLogging {
        #[serde(default)]
        mode: SessionLogActionMode,
    },
}

impl TriggerAction {
    pub const fn kind(&self) -> TriggerActionKind {
        match self {
            Self::SendText { .. } => TriggerActionKind::SendText,
            Self::Notify { .. } => TriggerActionKind::Notify,
            Self::HighlightBadge { .. } => TriggerActionKind::HighlightBadge,
            Self::OverrideEnvPreset { .. } => TriggerActionKind::OverrideEnvPreset,
            Self::ToggleSessionLogging { .. } => TriggerActionKind::ToggleSessionLogging,
        }
    }

    #[inline]
    pub const fn is_send_text(&self) -> bool {
        matches!(self, Self::SendText { .. })
    }

    pub fn default_for_kind(kind: TriggerActionKind) -> Self {
        match kind {
            TriggerActionKind::SendText => Self::SendText {
                text: "yes\\r".to_string(),
                append_newline: false,
                mask_in_log: false,
            },
            TriggerActionKind::Notify => Self::Notify {
                title_template: "Trigger Matched".to_string(),
                body_template: "$0".to_string(),
                urgency: NotificationUrgency::Normal,
            },
            TriggerActionKind::HighlightBadge => Self::HighlightBadge {
                badge_text: "ALERT".to_string(),
                color_hex: "#EF4444".to_string(),
                ttl_ms: 12_000,
            },
            TriggerActionKind::OverrideEnvPreset => Self::OverrideEnvPreset {
                preset_id: "prod".to_string(),
            },
            TriggerActionKind::ToggleSessionLogging => Self::ToggleSessionLogging {
                mode: SessionLogActionMode::Toggle,
            },
        }
    }
}

/// Complete user-configurable output trigger rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TriggerRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub match_mode: TriggerMatchMode,
    pub pattern: String,
    /// Optional explicit literal substring prefilter checked via Aho-Corasick before regex execution.
    /// When omitted on a Regex rule, the compiler automatically extracts a safe literal prefix/anchor
    /// when possible!
    pub prefilter_keyword: Option<String>,
    pub case_insensitive: bool,
    pub scope: TriggerScope,
    pub action: TriggerAction,
    pub guardrails: TriggerGuardrails,
    /// When `true`, lower-priority rules are skipped for the same line once this rule matches.
    pub stop_on_match: bool,
}

impl Default for TriggerRule {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: "Custom Trigger".to_string(),
            enabled: true,
            match_mode: TriggerMatchMode::Regex,
            pattern: String::new(),
            prefilter_keyword: None,
            case_insensitive: false,
            scope: TriggerScope::Global,
            action: TriggerAction::default_for_kind(TriggerActionKind::Notify),
            guardrails: TriggerGuardrails::for_passive_action(),
            stop_on_match: false,
        }
    }
}

impl TriggerRule {
    /// Curated built-in starter rules (Expect `SendText` example starts disabled by default
    /// for safety while passive visual/notification rules demonstrate zero-risk automation).
    pub fn builtin_defaults() -> Vec<Self> {
        vec![
            Self {
                id: "builtin.env.prod_banner".to_string(),
                name: "Production Banner Auto-Isolation".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Regex,
                pattern: SMART_BUILTIN_PROD_BANNER_PATTERN.to_string(),
                prefilter_keyword: Some("PROD".to_string()),
                case_insensitive: true,
                scope: TriggerScope::RemoteOnly,
                action: TriggerAction::OverrideEnvPreset {
                    preset_id: "prod".to_string(),
                },
                guardrails: TriggerGuardrails {
                    cooldown_ms: 5_000,
                    max_per_minute: 5,
                    max_consecutive_auto_sends: 1,
                    fire_once: true,
                },
                stop_on_match: false,
            },
            Self {
                id: "builtin.badge.fatal_error".to_string(),
                name: "Fatal / Panic Tab Alert Badge".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Keyword,
                pattern: "FATAL".to_string(),
                prefilter_keyword: None,
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::HighlightBadge {
                    badge_text: "FATAL".to_string(),
                    color_hex: "#EF4444".to_string(),
                    ttl_ms: 15_000,
                },
                guardrails: TriggerGuardrails::for_passive_action(),
                stop_on_match: false,
            },
            Self {
                id: "builtin.notify.sudo_prompt".to_string(),
                name: "Sudo Password Prompt Alert".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Regex,
                pattern: r"\[sudo\] password for (?P<user>[^:]+):".to_string(),
                prefilter_keyword: Some("[sudo]".to_string()),
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::Notify {
                    title_template: "Sudo Prompt (${user})".to_string(),
                    body_template: "Terminal is waiting for password: $0".to_string(),
                    urgency: NotificationUrgency::Normal,
                },
                guardrails: TriggerGuardrails {
                    cooldown_ms: 3_000,
                    max_per_minute: 10,
                    max_consecutive_auto_sends: 1,
                    fire_once: false,
                },
                stop_on_match: false,
            },
            Self {
                id: "builtin.expect.ssh_host_confirm".to_string(),
                name: "SSH Host Key Confirmation (Expect Example)".to_string(),
                enabled: false,
                match_mode: TriggerMatchMode::Regex,
                pattern: r"Are you sure you want to continue connecting \(yes/no".to_string(),
                prefilter_keyword: Some("continue connecting".to_string()),
                case_insensitive: false,
                scope: TriggerScope::Scoped {
                    patterns: vec!["*.lab.local".to_string(), "dev-*".to_string()],
                },
                action: TriggerAction::SendText {
                    text: "yes\\r".to_string(),
                    append_newline: false,
                    mask_in_log: false,
                },
                guardrails: TriggerGuardrails {
                    cooldown_ms: 2_000,
                    max_per_minute: 3,
                    max_consecutive_auto_sends: 1,
                    fire_once: true,
                },
                stop_on_match: false,
            },
        ]
    }
}

/// Session identity metadata used for per-host / per-profile scope matching.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionMatchMetadata {
    pub label: String,
    pub hostname: Option<String>,
    pub profile_id: Option<String>,
    pub subtitle: Option<String>,
    pub transport_id: String,
    pub title: Option<String>,
    /// `true` while an interactive remote command (`ssh`, `mosh`, `kubectl exec`, …) runs.
    pub in_remote_command: bool,
    /// `true` when the session target carries an explicit `env_tag` or `payload["environment"]`.
    pub has_explicit_env: bool,
    /// Active remote host/resource extracted from a running remote command.
    pub active_remote_host: Option<String>,
}

impl SessionMatchMetadata {
    /// Returns `true` for non-local transports or while an interactive remote command is active.
    pub fn is_remote_context(&self) -> bool {
        (!self.transport_id.is_empty()
            && !self
                .transport_id
                .eq_ignore_ascii_case(pawsh_core::LOCAL_TRANSPORT_ID))
            || self.in_remote_command
    }

    pub fn from_target(target: &SessionTarget) -> Self {
        let mut hostname = None;
        let mut profile_id = None;

        if let Some(obj) = target.payload.as_object() {
            hostname = obj
                .get("host")
                .or_else(|| obj.get("hostname"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            profile_id = obj
                .get("id")
                .or_else(|| obj.get("profile_id"))
                .or_else(|| obj.get("alias"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
        }

        if hostname.is_none()
            && let Some(sub) = target.subtitle.as_deref()
            && let Some((_, host_part)) = sub.split_once('@')
        {
            let h = host_part.split(':').next().unwrap_or(host_part).trim();
            if !h.is_empty() {
                hostname = Some(h.to_string());
            }
        }

        let has_explicit_env = target
            .env_tag
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
            || target.payload.get("environment").is_some();

        Self {
            label: target.label.clone(),
            hostname,
            profile_id,
            subtitle: target.subtitle.clone(),
            transport_id: target.transport_id.clone(),
            title: Some(target.label.clone()),
            in_remote_command: false,
            has_explicit_env,
            active_remote_host: None,
        }
    }

    pub fn from_sample_host(host: &str) -> Self {
        let trimmed = host.trim();
        if trimmed.is_empty() {
            return Self::default();
        }
        Self {
            label: trimmed.to_string(),
            hostname: Some(trimmed.to_string()),
            profile_id: Some(trimmed.to_string()),
            subtitle: None,
            transport_id: "ssh".to_string(),
            title: Some(trimmed.to_string()),
            in_remote_command: false,
            has_explicit_env: false,
            active_remote_host: None,
        }
    }

    pub fn candidate_strings(&self) -> Vec<&str> {
        let mut out = Vec::with_capacity(6);
        if !self.label.is_empty() {
            out.push(self.label.as_str());
        }
        if let Some(h) = self.hostname.as_deref().filter(|s| !s.is_empty()) {
            out.push(h);
        }
        if let Some(r) = self.active_remote_host.as_deref().filter(|s| !s.is_empty()) {
            out.push(r);
        }
        if let Some(p) = self.profile_id.as_deref().filter(|s| !s.is_empty()) {
            out.push(p);
        }
        if let Some(s) = self.subtitle.as_deref().filter(|s| !s.is_empty()) {
            out.push(s);
        }
        if let Some(t) = self.title.as_deref().filter(|s| !s.is_empty()) {
            out.push(t);
        }
        out
    }

    pub fn display_label(&self) -> &str {
        if let Some(h) = self.hostname.as_deref().filter(|s| !s.is_empty()) {
            h
        } else if !self.label.is_empty() {
            &self.label
        } else if let Some(t) = self.title.as_deref().filter(|s| !s.is_empty()) {
            t
        } else {
            "local"
        }
    }
}

/// Compilation error reported for a specific rule pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerCompileError {
    pub rule_id: String,
    pub message: String,
}

/// Captured match details for a single fired rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerMatch {
    pub rule: TriggerRule,
    pub matched_text: String,
    pub numbered_groups: Vec<Option<String>>,
    pub named_groups: BTreeMap<String, String>,
}

impl TriggerMatch {
    /// Expands capture references (`$0`, `$1`..`$9`, `${1}`, `${name}`, `$$` -> `$`) in `template`.
    pub fn expand_captures(&self, template: &str) -> String {
        expand_capture_template(
            template,
            &self.matched_text,
            &self.numbered_groups,
            &self.named_groups,
        )
    }
}

#[derive(Clone, Debug)]
struct CompiledRuleSlot {
    rule: TriggerRule,
    /// Index into `regex_set` + `individual_regexes` when `match_mode == Regex`.
    regex_idx: Option<usize>,
    /// `true` when this rule requires an Aho-Corasick prefilter hit before matching.
    has_prefilter: bool,
}

/// Immutable compiled rule set swapped atomically via [`ArcSwap`].
#[derive(Debug, Default)]
pub struct CompiledTriggerSet {
    slots: Vec<CompiledRuleSlot>,
    ac_cs: Option<AhoCorasick>,
    ac_cs_slot_map: Vec<usize>,
    ac_ci: Option<AhoCorasick>,
    ac_ci_slot_map: Vec<usize>,
    regex_set: Option<RegexSet>,
    regexes: Vec<Regex>,
    errors: Vec<TriggerCompileError>,
}

impl CompiledTriggerSet {
    /// Compiles all enabled rules into Stage-1 Aho-Corasick automata + Stage-2 `RegexSet`.
    pub fn compile(rules: &[TriggerRule]) -> Self {
        let mut slots = Vec::new();
        let mut cs_literals: Vec<String> = Vec::new();
        let mut cs_slot_map: Vec<usize> = Vec::new();
        let mut ci_literals: Vec<String> = Vec::new();
        let mut ci_slot_map: Vec<usize> = Vec::new();
        let mut regex_patterns: Vec<String> = Vec::new();
        let mut regexes: Vec<Regex> = Vec::new();
        let mut errors: Vec<TriggerCompileError> = Vec::new();

        for rule in rules {
            if !rule.enabled {
                continue;
            }
            let pat = rule.pattern.as_str();
            if pat.trim().is_empty() {
                errors.push(TriggerCompileError {
                    rule_id: rule.id.clone(),
                    message: "Pattern cannot be empty".to_string(),
                });
                continue;
            }

            let slot_idx = slots.len();
            match rule.match_mode {
                TriggerMatchMode::Keyword => {
                    if rule.case_insensitive {
                        ci_literals.push(pat.to_string());
                        ci_slot_map.push(slot_idx);
                    } else {
                        cs_literals.push(pat.to_string());
                        cs_slot_map.push(slot_idx);
                    }
                    slots.push(CompiledRuleSlot {
                        rule: rule.clone(),
                        regex_idx: None,
                        has_prefilter: true,
                    });
                }
                TriggerMatchMode::Regex => {
                    let effective_pattern = if rule.case_insensitive {
                        format!("(?i){pat}")
                    } else {
                        pat.to_string()
                    };
                    match RegexBuilder::new(&effective_pattern)
                        .size_limit(REGEX_SIZE_LIMIT_BYTES)
                        .dfa_size_limit(REGEX_DFA_SIZE_LIMIT_BYTES)
                        .build()
                    {
                        Ok(compiled_re) => {
                            let regex_idx = regexes.len();
                            regex_patterns.push(effective_pattern);
                            regexes.push(compiled_re);

                            // Stage-1 Aho-Corasick literal prefilter: explicit user keyword OR
                            // safe auto-extracted literal prefix from the regex pattern.
                            let prefilter = rule
                                .prefilter_keyword
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string)
                                .or_else(|| extract_safe_literal_prefilter(pat));

                            let has_prefilter = if let Some(lit) = prefilter {
                                // Use case-insensitive prefilter when rule is case-insensitive OR
                                // pattern contains `(?i)` flag.
                                if rule.case_insensitive || pat.contains("(?i") {
                                    ci_literals.push(lit);
                                    ci_slot_map.push(slot_idx);
                                } else {
                                    cs_literals.push(lit);
                                    cs_slot_map.push(slot_idx);
                                }
                                true
                            } else {
                                false
                            };

                            slots.push(CompiledRuleSlot {
                                rule: rule.clone(),
                                regex_idx: Some(regex_idx),
                                has_prefilter,
                            });
                        }
                        Err(err) => {
                            errors.push(TriggerCompileError {
                                rule_id: rule.id.clone(),
                                message: err.to_string(),
                            });
                        }
                    }
                }
            }
        }

        let ac_cs = if cs_literals.is_empty() {
            None
        } else {
            AhoCorasickBuilder::new()
                .match_kind(MatchKind::Standard)
                .build(&cs_literals)
                .ok()
        };
        let ac_ci = if ci_literals.is_empty() {
            None
        } else {
            AhoCorasickBuilder::new()
                .ascii_case_insensitive(true)
                .match_kind(MatchKind::Standard)
                .build(&ci_literals)
                .ok()
        };
        let regex_set = if regex_patterns.is_empty() {
            None
        } else {
            RegexSetBuilder::new(&regex_patterns)
                .size_limit(REGEX_SIZE_LIMIT_BYTES * 2)
                .dfa_size_limit(REGEX_DFA_SIZE_LIMIT_BYTES * 2)
                .build()
                .ok()
        };

        Self {
            slots,
            ac_cs,
            ac_cs_slot_map: cs_slot_map,
            ac_ci,
            ac_ci_slot_map: ci_slot_map,
            regex_set,
            regexes,
            errors,
        }
    }

    pub fn errors(&self) -> &[TriggerCompileError] {
        &self.errors
    }

    pub fn compiled_rule_count(&self) -> usize {
        self.slots.len()
    }

    /// Evaluates `line` against all compiled rules in two stages:
    /// 1. Stage-1 SIMD Aho-Corasick pass identifying keyword hits and regex prefilter candidates
    /// 2. Stage-2 Scope check + single-pass `RegexSet` + capture extraction ONLY on matched rules
    ///
    /// Uses stack-only bitmasks and arrays when `slots.len() <= 64` (zero heap allocation on
    /// non-matching lines!).
    pub fn evaluate_line(&self, line: &str, meta: &SessionMatchMetadata) -> Vec<TriggerMatch> {
        let slot_count = self.slots.len();
        if slot_count == 0 || line.is_empty() {
            return Vec::new();
        }
        if slot_count <= 64 {
            return self.evaluate_line_small(line, meta);
        }
        self.evaluate_line_heap(line, meta)
    }

    fn evaluate_line_small(&self, line: &str, meta: &SessionMatchMetadata) -> Vec<TriggerMatch> {
        let mut ac_hits_mask = 0u64;
        let mut kw_match_spans: [Option<(usize, usize)>; 64] = [None; 64];

        if let Some(ref ac) = self.ac_cs {
            for m in ac.find_overlapping_iter(line) {
                if let Some(&slot_idx) = self.ac_cs_slot_map.get(m.pattern().as_usize()) {
                    ac_hits_mask |= 1u64 << slot_idx;
                    if kw_match_spans[slot_idx].is_none() {
                        kw_match_spans[slot_idx] = Some((m.start(), m.end()));
                    }
                }
            }
        }
        if let Some(ref ac) = self.ac_ci {
            for m in ac.find_overlapping_iter(line) {
                if let Some(&slot_idx) = self.ac_ci_slot_map.get(m.pattern().as_usize()) {
                    ac_hits_mask |= 1u64 << slot_idx;
                    if kw_match_spans[slot_idx].is_none() {
                        kw_match_spans[slot_idx] = Some((m.start(), m.end()));
                    }
                }
            }
        }

        let mut any_regex_candidate = false;
        let mut scope_ok_mask = 0u64;
        for (idx, slot) in self.slots.iter().enumerate() {
            let bit = 1u64 << idx;
            if slot.has_prefilter && (ac_hits_mask & bit) == 0 {
                continue;
            }
            if !slot.rule.scope.matches_session(meta) {
                continue;
            }
            scope_ok_mask |= bit;
            if slot.regex_idx.is_some() {
                any_regex_candidate = true;
            }
        }

        if scope_ok_mask == 0 {
            return Vec::new();
        }

        let regex_set_matches = if any_regex_candidate {
            self.regex_set.as_ref().map(|rs| rs.matches(line))
        } else {
            None
        };

        let mut matches = Vec::new();
        for (idx, slot) in self.slots.iter().enumerate() {
            if (scope_ok_mask & (1u64 << idx)) == 0 {
                continue;
            }
            match slot.regex_idx {
                None => {
                    let matched_text = kw_match_spans[idx].map_or_else(
                        || slot.rule.pattern.clone(),
                        |(s, e)| line[s..e].to_string(),
                    );
                    matches.push(TriggerMatch {
                        rule: slot.rule.clone(),
                        matched_text,
                        numbered_groups: Vec::new(),
                        named_groups: BTreeMap::new(),
                    });
                    if slot.rule.stop_on_match {
                        break;
                    }
                }
                Some(re_idx) => {
                    let hit = regex_set_matches
                        .as_ref()
                        .is_some_and(|set| set.matched(re_idx));
                    if !hit {
                        continue;
                    }
                    let re = &self.regexes[re_idx];
                    if let Some(caps) = re.captures(line) {
                        matches.push(build_regex_match(&slot.rule, re, &caps));
                        if slot.rule.stop_on_match {
                            break;
                        }
                    }
                }
            }
        }
        matches
    }

    fn evaluate_line_heap(&self, line: &str, meta: &SessionMatchMetadata) -> Vec<TriggerMatch> {
        // Stage 1: Aho-Corasick prefilter & literal keyword pass
        let mut ac_hits = vec![false; self.slots.len()];
        let mut kw_match_spans: Vec<Option<(usize, usize)>> = vec![None; self.slots.len()];

        if let Some(ref ac) = self.ac_cs {
            for m in ac.find_overlapping_iter(line) {
                if let Some(&slot_idx) = self.ac_cs_slot_map.get(m.pattern().as_usize()) {
                    ac_hits[slot_idx] = true;
                    if kw_match_spans[slot_idx].is_none() {
                        kw_match_spans[slot_idx] = Some((m.start(), m.end()));
                    }
                }
            }
        }
        if let Some(ref ac) = self.ac_ci {
            for m in ac.find_overlapping_iter(line) {
                if let Some(&slot_idx) = self.ac_ci_slot_map.get(m.pattern().as_usize()) {
                    ac_hits[slot_idx] = true;
                    if kw_match_spans[slot_idx].is_none() {
                        kw_match_spans[slot_idx] = Some((m.start(), m.end()));
                    }
                }
            }
        }

        // Check if any regex rule actually needs RegexSet evaluation (passed prefilter & in scope)
        let mut any_regex_candidate = false;
        let mut scope_ok = vec![false; self.slots.len()];
        for (idx, slot) in self.slots.iter().enumerate() {
            if slot.has_prefilter && !ac_hits[idx] {
                continue;
            }
            if !slot.rule.scope.matches_session(meta) {
                continue;
            }
            scope_ok[idx] = true;
            if slot.regex_idx.is_some() {
                any_regex_candidate = true;
            }
        }

        // Stage 2: Single-pass RegexSet scan ONLY when at least one in-scope regex candidate survived Stage 1
        let regex_set_matches = if any_regex_candidate {
            self.regex_set.as_ref().map(|rs| rs.matches(line))
        } else {
            None
        };

        let mut matches = Vec::new();
        for (idx, slot) in self.slots.iter().enumerate() {
            if !scope_ok[idx] {
                continue;
            }
            match slot.regex_idx {
                None => {
                    // Pure Aho-Corasick Keyword match
                    let matched_text = kw_match_spans[idx].map_or_else(
                        || slot.rule.pattern.clone(),
                        |(s, e)| line[s..e].to_string(),
                    );
                    matches.push(TriggerMatch {
                        rule: slot.rule.clone(),
                        matched_text,
                        numbered_groups: Vec::new(),
                        named_groups: BTreeMap::new(),
                    });
                    if slot.rule.stop_on_match {
                        break;
                    }
                }
                Some(re_idx) => {
                    let hit = regex_set_matches
                        .as_ref()
                        .is_some_and(|set| set.matched(re_idx));
                    if !hit {
                        continue;
                    }
                    let re = &self.regexes[re_idx];
                    if let Some(caps) = re.captures(line) {
                        matches.push(build_regex_match(&slot.rule, re, &caps));
                        if slot.rule.stop_on_match {
                            break;
                        }
                    }
                }
            }
        }

        matches
    }
}

fn build_regex_match(rule: &TriggerRule, re: &Regex, caps: &Captures<'_>) -> TriggerMatch {
    let matched_text = caps.get(0).map_or_default(|m| m.as_str().to_string());
    let mut numbered_groups = Vec::with_capacity(caps.len());
    for i in 0..caps.len() {
        numbered_groups.push(caps.get(i).map(|m| m.as_str().to_string()));
    }
    let mut named_groups = BTreeMap::new();
    for name in re.capture_names().flatten() {
        if let Some(m) = caps.name(name) {
            named_groups.insert(name.to_string(), m.as_str().to_string());
        }
    }
    TriggerMatch {
        rule: rule.clone(),
        matched_text,
        numbered_groups,
        named_groups,
    }
}

/// Lock-free hot-swappable engine wrapper holding the active [`CompiledTriggerSet`].
pub struct TriggerMatcherEngine {
    enabled: AtomicBool,
    revision: AtomicU64,
    compiled: ArcSwap<CompiledTriggerSet>,
}

impl Default for TriggerMatcherEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TriggerMatcherEngine {
    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(true),
            revision: AtomicU64::new(1),
            compiled: ArcSwap::new(empty_compiled_set()),
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    /// Rebuilds the active [`CompiledTriggerSet`] and returns the number of compiled enabled rules.
    ///
    /// Reuses process-wide cached snapshots for empty and unmodified built-in default rule sets so
    /// startup and secondary windows skip redundant Aho-Corasick + `RegexSet` compilation.
    pub fn rebuild(&self, rules: &[TriggerRule]) -> usize {
        let next = if rules.is_empty() {
            empty_compiled_set()
        } else {
            let defaults = DEFAULT_BUILTIN_RULES.get_or_init(TriggerRule::builtin_defaults);
            if rules == defaults.as_slice() {
                default_compiled_set()
            } else {
                Arc::new(CompiledTriggerSet::compile(rules))
            }
        };
        let count = next.compiled_rule_count();
        self.compiled.store(next);
        self.revision.fetch_add(1, Ordering::AcqRel);
        count
    }

    pub fn snapshot(&self) -> Arc<CompiledTriggerSet> {
        self.compiled.load_full()
    }

    /// Evaluates `line` lock-freely against the compiled two-stage matcher.
    pub fn evaluate_line(&self, line: &str, meta: &SessionMatchMetadata) -> Vec<TriggerMatch> {
        if !self.is_enabled() {
            return Vec::new();
        }
        self.compiled.load().evaluate_line(line, meta)
    }
}

/// Validates a single rule pattern and returns an optional compilation error message.
pub fn validate_trigger_pattern(
    mode: TriggerMatchMode,
    pattern: &str,
    case_insensitive: bool,
) -> Result<(), String> {
    if pattern.trim().is_empty() {
        return Err("Pattern cannot be empty".to_string());
    }
    if mode == TriggerMatchMode::Regex {
        let effective = if case_insensitive {
            format!("(?i){pattern}")
        } else {
            pattern.to_string()
        };
        RegexBuilder::new(&effective)
            .size_limit(REGEX_SIZE_LIMIT_BYTES)
            .dfa_size_limit(REGEX_DFA_SIZE_LIMIT_BYTES)
            .build()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Automatically extracts a safe, unconditional leading literal prefix (>= 3 chars) from a
/// simple regex pattern for Stage-1 Aho-Corasick prefiltering.
///
/// Conservatively returns `None` if top-level alternation (`|`), optional quantifiers, or
/// lookarounds would make the prefix non-mandatory.
pub fn extract_safe_literal_prefilter(pattern: &str) -> Option<String> {
    // Strip leading inline flags like `(?i)` and start anchor `^`
    let mut rest = pattern;
    while rest.starts_with("(?") {
        let close = rest.find(')')?;
        let flag_body = &rest[2..close];
        if flag_body
            .chars()
            .all(|c| matches!(c, 'i' | 'm' | 's' | 'U' | 'u' | 'x' | '-'))
        {
            rest = &rest[close + 1..];
        } else {
            break;
        }
    }
    rest = rest.strip_prefix('^').unwrap_or(rest);

    // Bail out if there is a top-level alternation `|` anywhere outside parens/brackets
    if has_top_level_alternation(rest) {
        return None;
    }

    let mut literal = String::new();
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            if i + 1 >= chars.len() {
                break;
            }
            let next = chars[i + 1];
            // Escaped regex metacharacter -> literal char! (Skip classes like \d, \s, \w, \b)
            if matches!(
                next,
                '[' | ']'
                    | '('
                    | ')'
                    | '{'
                    | '}'
                    | '.'
                    | '+'
                    | '*'
                    | '?'
                    | '^'
                    | '$'
                    | '|'
                    | '\\'
                    | '/'
                    | ':'
                    | '-'
            ) {
                // If followed by `?` or `*` or `{0`, this char is optional -> drop and stop
                if is_optional_quantifier(&chars, i + 2) {
                    break;
                }
                literal.push(next);
                i += 2;
                continue;
            }
            break;
        }
        if matches!(
            c,
            '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '^' | '$'
        ) {
            break;
        }
        if is_optional_quantifier(&chars, i + 1) {
            break;
        }
        literal.push(c);
        i += 1;
    }

    if literal.len() >= 3 {
        Some(literal)
    } else {
        None
    }
}

fn is_optional_quantifier(chars: &[char], idx: usize) -> bool {
    match chars.get(idx) {
        Some('?' | '*') => true,
        Some('{') => chars.get(idx + 1) == Some(&'0'),
        _ => false,
    }
}

fn has_top_level_alternation(s: &str) -> bool {
    let mut depth_paren = 0usize;
    let mut in_bracket = false;
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if in_bracket {
            if ch == ']' {
                in_bracket = false;
            }
            continue;
        }
        match ch {
            '[' => in_bracket = true,
            '(' => depth_paren += 1,
            ')' => depth_paren = depth_paren.saturating_sub(1),
            '|' if depth_paren == 0 => return true,
            _ => {}
        }
    }
    false
}

/// Case-insensitive glob matching supporting `*` (any sequence) and `?` (single char).
#[inline]
pub fn glob_match_ci(pattern: &str, text: &str) -> bool {
    pawsh_core::glob_match_ci(pattern, text)
}

/// Expands capture references (`$0`, `$1`..`$9`, `${1}`, `${name}`, `$$`) inside `template`.
pub fn expand_capture_template(
    template: &str,
    full_match: &str,
    numbered: &[Option<String>],
    named: &BTreeMap<String, String>,
) -> String {
    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'$' {
                out.push('$');
                i += 2;
                continue;
            }
            if i + 1 < bytes.len()
                && bytes[i + 1] == b'{'
                && let Some(rel_end) = template[i + 2..].find('}')
            {
                let key = &template[i + 2..i + 2 + rel_end];
                if let Ok(idx) = key.parse::<usize>() {
                    if idx == 0 {
                        out.push_str(full_match);
                    } else if let Some(Some(val)) = numbered.get(idx) {
                        out.push_str(val);
                    }
                } else if let Some(val) = named.get(key) {
                    out.push_str(val);
                }
                i = i + 2 + rel_end + 1;
                continue;
            }
            if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                let mut end = i + 1;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                if let Ok(idx) = template[i + 1..end].parse::<usize>() {
                    if idx == 0 {
                        out.push_str(full_match);
                    } else if let Some(Some(val)) = numbered.get(idx) {
                        out.push_str(val);
                    }
                    i = end;
                    continue;
                }
            }
        }
        let ch = template[i..].chars().next().expect("valid utf8");
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Expands Expect-style escape sequences (`\r`, `\n`, `\t`, `\e`, `\\`, `\xHH`, `\u{XXXX}`)
/// into raw PTY input bytes.
pub fn expand_escape_sequences(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'r' => {
                    out.push(b'\r');
                    i += 2;
                    continue;
                }
                b'n' => {
                    out.push(b'\n');
                    i += 2;
                    continue;
                }
                b't' => {
                    out.push(b'\t');
                    i += 2;
                    continue;
                }
                b'e' => {
                    out.push(0x1b);
                    i += 2;
                    continue;
                }
                b'0' => {
                    out.push(0x00);
                    i += 2;
                    continue;
                }
                b'\\' => {
                    out.push(b'\\');
                    i += 2;
                    continue;
                }
                b'x' if i + 3 < bytes.len() => {
                    if let (Some(hi), Some(lo)) =
                        (hex_nibble(bytes[i + 2]), hex_nibble(bytes[i + 3]))
                    {
                        out.push((hi << 4) | lo);
                        i += 4;
                        continue;
                    }
                }
                b'u' if i + 2 < bytes.len() && bytes[i + 2] == b'{' => {
                    if let Some(rel_end) = input[i + 3..].find('}') {
                        let hex_str = &input[i + 3..i + 3 + rel_end];
                        if let Ok(code) = u32::from_str_radix(hex_str, 16)
                            && let Some(ch) = char::from_u32(code)
                        {
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                            i = i + 3 + rel_end + 1;
                            continue;
                        }
                    }
                }
                _ => {}
            }
        }
        let ch = input[i..].chars().next().expect("valid utf8");
        let mut buf = [0u8; 4];
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        i += ch.len_utf8();
    }
    out
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Renders a `SendText` payload: expands captures first, then escape sequences, then optional `\r`.
pub fn render_send_text_bytes(m: &TriggerMatch, template: &str, append_newline: bool) -> Vec<u8> {
    let with_captures = m.expand_captures(template);
    let mut bytes = expand_escape_sequences(&with_captures);
    if append_newline && !bytes.ends_with(b"\r") && !bytes.ends_with(b"\n") {
        bytes.push(b'\r');
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_stage_aho_corasick_and_regex_set_match_with_captures_and_escapes() {
        let rules = vec![
            TriggerRule {
                id: "kw-fatal".to_string(),
                name: "Fatal".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Keyword,
                pattern: "FATAL".to_string(),
                prefilter_keyword: None,
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::HighlightBadge {
                    badge_text: "FATAL".to_string(),
                    color_hex: "#EF4444".to_string(),
                    ttl_ms: 10_000,
                },
                guardrails: TriggerGuardrails::for_passive_action(),
                stop_on_match: false,
            },
            TriggerRule {
                id: "re-token".to_string(),
                name: "OTP Echo".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Regex,
                pattern: r"Enter code (?P<code>\d{4}) for (\w+):".to_string(),
                prefilter_keyword: Some("Enter code".to_string()),
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::SendText {
                    text: "${code}-$2\\r\\x03".to_string(),
                    append_newline: false,
                    mask_in_log: false,
                },
                guardrails: TriggerGuardrails::for_send_text(),
                stop_on_match: false,
            },
        ];

        let engine = TriggerMatcherEngine::new();
        engine.rebuild(&rules);
        assert_eq!(engine.snapshot().errors().len(), 0);

        let meta = SessionMatchMetadata::from_sample_host("app-01");

        // Non-matching line produces empty result
        assert_eq!(engine.evaluate_line("hello world", &meta).len(), 0);

        // Regex rule matches and extracts both named & numbered captures
        let hits = engine.evaluate_line("Enter code 4821 for deploy:", &meta);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rule.id, "re-token");
        assert_eq!(
            hits[0].expand_captures("${code} / $2 / $$"),
            "4821 / deploy / $"
        );
        let bytes = render_send_text_bytes(&hits[0], "${code}-$2\\r\\x03", false);
        assert_eq!(bytes, b"4821-deploy\r\x03");

        // Keyword rule matches via Stage-1 Aho-Corasick
        let fatal_hits = engine.evaluate_line("2026-12-21 FATAL crash", &meta);
        assert_eq!(fatal_hits.len(), 1);
        assert_eq!(fatal_hits[0].rule.id, "kw-fatal");
    }

    #[test]
    fn per_host_and_profile_scope_filtering_uses_case_insensitive_globs() {
        let rule = TriggerRule {
            id: "prod-only".to_string(),
            name: "Prod Alert".to_string(),
            enabled: true,
            match_mode: TriggerMatchMode::Keyword,
            pattern: "ERROR".to_string(),
            prefilter_keyword: None,
            case_insensitive: true,
            scope: TriggerScope::Scoped {
                patterns: vec!["prod-*".to_string(), "*.critical.internal".to_string()],
            },
            action: TriggerAction::OverrideEnvPreset {
                preset_id: "prod".to_string(),
            },
            guardrails: TriggerGuardrails::for_passive_action(),
            stop_on_match: false,
        };
        let engine = TriggerMatcherEngine::new();
        engine.rebuild(&[rule]);

        let dev_meta = SessionMatchMetadata::from_sample_host("dev-web-01");
        let prod_meta = SessionMatchMetadata::from_sample_host("PROD-api-02");
        let internal_meta = SessionMatchMetadata::from_sample_host("db.critical.internal");

        assert_eq!(engine.evaluate_line("error: timeout", &dev_meta).len(), 0);
        assert_eq!(engine.evaluate_line("error: timeout", &prod_meta).len(), 1);
        assert_eq!(
            engine.evaluate_line("error: timeout", &internal_meta).len(),
            1
        );
    }

    #[test]
    fn escape_sequence_expansion_and_stop_on_match_work_accurately() {
        assert_eq!(
            expand_escape_sequences(r"abc\t\r\n\e\x03\\end\u{0041}"),
            b"abc\t\r\n\x1b\x03\\endA"
        );

        let rules = vec![
            TriggerRule {
                id: "first".to_string(),
                name: "First".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Keyword,
                pattern: "ERR".to_string(),
                stop_on_match: true,
                ..TriggerRule::default()
            },
            TriggerRule {
                id: "second".to_string(),
                name: "Second".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Keyword,
                pattern: "ERR".to_string(),
                stop_on_match: false,
                ..TriggerRule::default()
            },
        ];
        let engine = TriggerMatcherEngine::new();
        engine.rebuild(&rules);
        let hits = engine.evaluate_line("ERR happened", &SessionMatchMetadata::default());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rule.id, "first");
    }

    #[test]
    fn auto_prefilter_extraction_handles_escaped_literals_and_skips_alternations() {
        assert_eq!(
            extract_safe_literal_prefilter(r"\[sudo\] password for (\S+):"),
            Some("[sudo] password for ".to_string())
        );
        assert_eq!(
            extract_safe_literal_prefilter(r"(?i)^ERROR: (\d+)"),
            Some("ERROR: ".to_string())
        );
        assert_eq!(extract_safe_literal_prefilter(r"foo|bar"), None);
        assert_eq!(extract_safe_literal_prefilter(r"\d+ errors"), None);
    }
}
