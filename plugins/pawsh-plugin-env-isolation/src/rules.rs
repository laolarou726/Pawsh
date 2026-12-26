//! Environment matching rules, curated presets, glob/host matcher, and configuration schema
//! for `pawsh.env_isolation`.

use pawsh_core::{EnvironmentVisualStyle, RgbColor, SessionId, SessionTarget};
use pawsh_plugin_api::{CommandExecutionContext, CommandInterceptDecision, GuardSeverity};
use pawsh_ui::components::TextEditState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

const fn default_true() -> bool {
    true
}

fn default_protected_envs() -> Vec<String> {
    vec!["prod".to_string(), "staging".to_string()]
}

#[derive(Clone, Debug)]
struct CompiledCommandNfa {
    case_insensitive: bool,
    prog: Vec<NfaInst>,
}

impl CompiledCommandNfa {
    fn compile(pattern: &str) -> Result<Self, ()> {
        let (case_insensitive, pat_body) = if let Some(rest) = pattern.strip_prefix("(?i)") {
            (true, rest)
        } else {
            (false, pattern)
        };
        let prog = compile_nfa(pat_body, case_insensitive)?;
        Ok(Self {
            case_insensitive,
            prog,
        })
    }

    fn matches_chars(&self, chars: &[char]) -> bool {
        run_nfa(&self.prog, chars, self.case_insensitive)
    }
}

#[derive(Clone, Debug)]
struct CachedCompiledRegex {
    source: String,
    nfa: Option<Arc<CompiledCommandNfa>>,
}

/// Single high-risk command interception rule evaluated before submitting a command in
/// protected environments (`PROD` / `STAGING` by default).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DangerousCommandRule {
    pub id: String,
    pub pattern: String,
    /// When `true`, `pattern` is evaluated with Pawsh's linear-time pure-Rust regex matcher;
    /// when `false`, `pattern` is matched as a case-insensitive command substring (with smart
    /// leading word boundaries for single-token commands).
    #[serde(default)]
    pub is_regex: bool,
    pub description: String,
    #[serde(default)]
    pub severity: GuardSeverity,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(skip)]
    compiled_regex: Option<CachedCompiledRegex>,
}

impl PartialEq for DangerousCommandRule {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.pattern == other.pattern
            && self.is_regex == other.is_regex
            && self.description == other.description
            && self.severity == other.severity
            && self.enabled == other.enabled
            && self.builtin == other.builtin
    }
}

impl Eq for DangerousCommandRule {}

impl Default for DangerousCommandRule {
    fn default() -> Self {
        Self {
            id: "custom-guard-1".to_string(),
            pattern: String::new(),
            is_regex: false,
            description: "Custom rule".to_string(),
            severity: GuardSeverity::High,
            enabled: true,
            builtin: false,
            compiled_regex: None,
        }
    }
}

impl DangerousCommandRule {
    /// Returns the curated default list of 13 high-risk production command patterns.
    pub fn builtin_defaults() -> Vec<Self> {
        let specs: &[(&str, &str, &str, GuardSeverity)] = &[
            (
                "rm_rf",
                "rm -rf",
                "Recursive forced deletion",
                GuardSeverity::Critical,
            ),
            (
                "mkfs",
                "mkfs",
                "Format filesystem / overwrite disk",
                GuardSeverity::Critical,
            ),
            (
                "dd_if",
                "dd if=",
                "Raw block device write",
                GuardSeverity::Critical,
            ),
            (
                "drop_table",
                "DROP TABLE",
                "Irreversible SQL table deletion",
                GuardSeverity::Critical,
            ),
            (
                "drop_database",
                "DROP DATABASE",
                "Irreversible SQL database deletion",
                GuardSeverity::Critical,
            ),
            (
                "truncate_table",
                "TRUNCATE TABLE",
                "Bulk SQL table truncation",
                GuardSeverity::High,
            ),
            (
                "reboot",
                "reboot",
                "Host reboot command",
                GuardSeverity::Critical,
            ),
            (
                "shutdown",
                "shutdown",
                "Host shutdown command",
                GuardSeverity::Critical,
            ),
            (
                "poweroff",
                "poweroff",
                "Host poweroff command",
                GuardSeverity::Critical,
            ),
            (
                "kubectl_delete",
                "kubectl delete",
                "Kubernetes resource deletion",
                GuardSeverity::High,
            ),
            (
                "terraform_destroy",
                "terraform destroy",
                "Infrastructure teardown",
                GuardSeverity::Critical,
            ),
            (
                "chmod_777",
                "chmod -R 777",
                "Recursive world-writable permissions",
                GuardSeverity::High,
            ),
            (
                "fork_bomb",
                ":(){:|:&};:",
                "Shell fork bomb",
                GuardSeverity::Critical,
            ),
        ];

        specs
            .iter()
            .map(|&(id, pattern, description, severity)| Self {
                id: id.to_string(),
                pattern: pattern.to_string(),
                is_regex: false,
                description: description.to_string(),
                severity,
                enabled: true,
                builtin: true,
                compiled_regex: None,
            })
            .collect()
    }

    /// Creates a custom rule and pre-compiles its regex NFA immediately when `is_regex` is set.
    pub fn custom(
        id: String,
        pattern: String,
        is_regex: bool,
        description: String,
        severity: GuardSeverity,
    ) -> Self {
        let mut rule = Self {
            id,
            pattern,
            is_regex,
            description,
            severity,
            enabled: true,
            builtin: false,
            compiled_regex: None,
        };
        rule.precompile_regex();
        rule
    }

    /// Pre-compiles this rule's NFA regex once (on config load or mutation) so Enter-press
    /// command evaluation never recompiles regexes on the hot path.
    pub fn precompile_regex(&mut self) {
        if !self.is_regex {
            self.compiled_regex = None;
            return;
        }
        let pat = self.pattern.trim();
        if pat.is_empty() {
            self.compiled_regex = None;
            return;
        }
        if self
            .compiled_regex
            .as_ref()
            .is_some_and(|cached| cached.source == pat)
        {
            return;
        }
        let nfa = CompiledCommandNfa::compile(pat).ok().map(Arc::new);
        self.compiled_regex = Some(CachedCompiledRegex {
            source: pat.to_string(),
            nfa,
        });
    }

    /// Returns `true` when this regex rule has an up-to-date pre-compiled NFA cached.
    #[inline]
    pub fn has_precompiled_regex(&self) -> bool {
        self.is_regex
            && self
                .compiled_regex
                .as_ref()
                .is_some_and(|c| c.source == self.pattern.trim() && c.nfa.is_some())
    }

    /// Evaluates whether `command` matches this dangerous command rule.
    pub fn matches_command(&self, command: &str) -> bool {
        self.matches_command_with_chars(command, None)
    }

    fn matches_command_with_chars(&self, command: &str, cached_chars: Option<&[char]>) -> bool {
        if !self.enabled {
            return false;
        }
        let pat = self.pattern.trim();
        let cmd = command.trim();
        if pat.is_empty() || cmd.is_empty() {
            return false;
        }
        if self.is_regex {
            if let Some(cached) = &self.compiled_regex
                && cached.source == pat
            {
                return match &cached.nfa {
                    Some(nfa) => {
                        if let Some(chars) = cached_chars {
                            nfa.matches_chars(chars)
                        } else {
                            let owned: Vec<char> = cmd.chars().collect();
                            nfa.matches_chars(&owned)
                        }
                    }
                    None => false,
                };
            }
            match_command_regex(pat, cmd)
        } else {
            match_command_substring(pat, cmd)
        }
    }
}

/// Configurable production/staging dangerous-command interception guard stored inside
/// `[plugins.settings."pawsh.env_isolation".command_guard]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DangerousCommandGuardConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Canonical environment IDs protected by this guard (default: `["prod", "staging"]`).
    #[serde(default = "default_protected_envs")]
    pub protected_envs: Vec<String>,
    #[serde(default = "DangerousCommandRule::builtin_defaults")]
    pub rules: Vec<DangerousCommandRule>,
}

impl Default for DangerousCommandGuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            protected_envs: default_protected_envs(),
            rules: DangerousCommandRule::builtin_defaults(),
        }
    }
}

impl DangerousCommandGuardConfig {
    /// Pre-compiles regex NFAs for all configured regex rules once on config load/change.
    pub fn precompile_rules(&mut self) {
        for rule in &mut self.rules {
            rule.precompile_regex();
        }
    }

    /// Returns `true` when `env_tag` resolves to one of `self.protected_envs`.
    pub fn is_env_protected(&self, env_tag: Option<&str>, env_rules: &[EnvironmentRule]) -> bool {
        let Some(raw) = env_tag.map(str::trim).filter(|s| !s.is_empty()) else {
            return false;
        };
        let canonical = env_rules
            .iter()
            .find(|r| r.matches_explicit_tag(raw))
            .map_or_else(|| normalize_env_slug(raw), |r| r.id.to_ascii_lowercase());

        self.protected_envs.iter().any(|p| {
            let norm_p = normalize_env_slug(p);
            norm_p.eq_ignore_ascii_case(&canonical) || p.trim().eq_ignore_ascii_case(raw)
        })
    }

    /// Evaluates `ctx` against all enabled dangerous-command rules when the session belongs to a
    /// protected environment (`PROD` / `STAGING` by default).
    pub fn evaluate(
        &self,
        ctx: &CommandExecutionContext,
        env_rules: &[EnvironmentRule],
    ) -> CommandInterceptDecision {
        if !self.enabled {
            return CommandInterceptDecision::Allow;
        }
        if !self.is_env_protected(ctx.env_tag.as_deref(), env_rules) {
            return CommandInterceptDecision::Allow;
        }
        let command = ctx.command.trim();
        if command.is_empty() {
            return CommandInterceptDecision::Allow;
        }

        let command_chars: Option<Vec<char>> = self
            .rules
            .iter()
            .any(|r| r.enabled && r.is_regex)
            .then(|| command.chars().collect());

        let mut best_match: Option<&DangerousCommandRule> = None;
        for rule in &self.rules {
            if rule.matches_command_with_chars(command, command_chars.as_deref())
                && best_match.is_none_or(|prev| rule.severity > prev.severity)
            {
                best_match = Some(rule);
            }
        }

        match best_match {
            Some(rule) => CommandInterceptDecision::Confirm {
                rule_id: rule.id.clone(),
                reason: if rule.description.trim().is_empty() {
                    format!("Matched high-risk pattern '{}'", rule.pattern)
                } else {
                    rule.description.clone()
                },
                matched_pattern: Some(rule.pattern.clone()),
                severity: rule.severity,
                require_typed_confirmation: None,
            },
            None => CommandInterceptDecision::Allow,
        }
    }

    /// Allocates the next unique custom dangerous-command rule ID.
    pub fn next_custom_rule_id(&self) -> String {
        let mut n = 1usize;
        while self
            .rules
            .iter()
            .any(|r| r.id == format!("custom_guard_{n}"))
        {
            n += 1;
        }
        format!("custom_guard_{n}")
    }
}

fn normalize_env_slug(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "production" | "prod" | "prd" => "prod".to_string(),
        "staging" | "stage" | "stg" => "staging".to_string(),
        "development" | "dev" => "dev".to_string(),
        "testing" | "test" | "qa" => "testing".to_string(),
        "sandbox" | "sbx" | "lab" => "sandbox".to_string(),
        other => other.to_string(),
    }
}

/// Case-insensitive command substring matcher with smart leading word-boundary guards for
/// single-token commands (e.g. `reboot`, `mkfs`) and whitespace normalization for multi-token
/// patterns (e.g. `rm  -rf` matches `rm -rf` and `rm -fr`).
pub fn match_command_substring(pattern: &str, command: &str) -> bool {
    let pat_lower = pattern.trim().to_ascii_lowercase();
    let cmd_lower = command.trim().to_ascii_lowercase();
    if pat_lower.is_empty() || cmd_lower.is_empty() {
        return false;
    }

    // Special-case `rm -rf` so reversed flags like `rm -fr` or `rm -r -f` also match safely.
    if pat_lower == "rm -rf" {
        let collapsed = collapse_ascii_ws(&cmd_lower);
        if contains_with_boundary(&collapsed, "rm -rf")
            || contains_with_boundary(&collapsed, "rm -fr")
            || contains_with_boundary(&collapsed, "rm -r -f")
            || contains_with_boundary(&collapsed, "rm -f -r")
        {
            return true;
        }
    }

    let pat_has_ws = pat_lower.chars().any(char::is_whitespace);
    let pat_norm = if pat_has_ws {
        collapse_ascii_ws(&pat_lower)
    } else {
        pat_lower
    };
    let cmd_norm = if pat_has_ws {
        collapse_ascii_ws(&cmd_lower)
    } else {
        cmd_lower
    };

    contains_with_boundary(&cmd_norm, &pat_norm)
}

fn collapse_ascii_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws && !out.is_empty() {
                out.push(' ');
            }
            prev_ws = true;
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn contains_with_boundary(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return false;
    }
    let check_start_boundary = is_word_byte(n[0]);
    let check_end_boundary =
        !needle.contains(char::is_whitespace) && n.iter().all(|&b| is_word_byte(b));

    let mut offset = 0usize;
    while let Some(rel) = haystack[offset..].find(needle) {
        let start = offset + rel;
        let end = start + n.len();
        let start_ok = !check_start_boundary || start == 0 || !is_word_byte(h[start - 1]);
        let end_ok = !check_end_boundary || end == h.len() || !is_word_byte(h[end]);
        if start_ok && end_ok {
            return true;
        }
        offset = start + 1;
        while offset < haystack.len() && !haystack.is_char_boundary(offset) {
            offset += 1;
        }
    }
    false
}

/// Pure-Rust, linear-time, ReDoS-safe Thompson NFA regex matcher for user-configured
/// dangerous command interception rules.
///
/// Supports `^`, `$`, `.`, `*`, `+`, `?`, `|`, `(...)`, `[a-z]`, `[^...]`, `\d`, `\w`, `\s`,
/// `\S`, `\b`, `(?i)` inline case-insensitive flag, and backslash escapes.
pub fn match_command_regex(pattern: &str, text: &str) -> bool {
    let Ok(compiled) = CompiledCommandNfa::compile(pattern) else {
        // Invalid regex falls back cleanly to non-matching (never panics or hangs).
        return false;
    };
    let chars: Vec<char> = text.chars().collect();
    compiled.matches_chars(&chars)
}

#[derive(Clone, Debug)]
enum CharMatcher {
    Any,
    Literal(char),
    Digit,
    Word,
    Space,
    NotSpace,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

impl CharMatcher {
    fn matches(&self, ch: char, case_insensitive: bool) -> bool {
        let c = if case_insensitive {
            ch.to_ascii_lowercase()
        } else {
            ch
        };
        match self {
            Self::Any => ch != '\n',
            Self::Literal(target) => {
                let t = if case_insensitive {
                    target.to_ascii_lowercase()
                } else {
                    *target
                };
                c == t
            }
            Self::Digit => c.is_ascii_digit(),
            Self::Word => c.is_ascii_alphanumeric() || c == '_',
            Self::Space => c.is_whitespace(),
            Self::NotSpace => !c.is_whitespace(),
            Self::Class { negated, ranges } => {
                let hit = ranges.iter().any(|&(lo, hi)| {
                    let lo = if case_insensitive {
                        lo.to_ascii_lowercase()
                    } else {
                        lo
                    };
                    let hi = if case_insensitive {
                        hi.to_ascii_lowercase()
                    } else {
                        hi
                    };
                    c >= lo && c <= hi
                });
                if *negated { !hit } else { hit }
            }
        }
    }
}

#[derive(Clone, Debug)]
enum NfaInst {
    Char(CharMatcher),
    StartAnchor,
    EndAnchor,
    WordBoundary,
    Split(usize, usize),
    Jump(usize),
    Match,
}

#[derive(Clone, Debug)]
enum RegexAst {
    Empty,
    Matcher(CharMatcher),
    StartAnchor,
    EndAnchor,
    WordBoundary,
    Concat(Vec<Self>),
    Alt(Vec<Self>),
    Repeat {
        inner: Box<Self>,
        min: usize,
        max: Option<usize>,
    },
}

struct RegexParser {
    chars: Vec<char>,
    pos: usize,
}

impl RegexParser {
    fn parse(pattern: &str) -> Result<RegexAst, ()> {
        let mut parser = Self {
            chars: pattern.chars().collect(),
            pos: 0,
        };
        let ast = parser.parse_alt()?;
        if parser.pos != parser.chars.len() {
            return Err(());
        }
        Ok(ast)
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_alt(&mut self) -> Result<RegexAst, ()> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap_or(RegexAst::Empty))
        } else {
            Ok(RegexAst::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<RegexAst, ()> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            items.push(self.parse_quantified()?);
        }
        if items.is_empty() {
            Ok(RegexAst::Empty)
        } else if items.len() == 1 {
            Ok(items.pop().unwrap_or(RegexAst::Empty))
        } else {
            Ok(RegexAst::Concat(items))
        }
    }

    fn parse_quantified(&mut self) -> Result<RegexAst, ()> {
        let mut atom = self.parse_atom()?;
        while let Some(q) = self.peek() {
            let (min, max) = match q {
                '*' => {
                    self.pos += 1;
                    (0, None)
                }
                '+' => {
                    self.pos += 1;
                    (1, None)
                }
                '?' => {
                    self.pos += 1;
                    (0, Some(1))
                }
                _ => break,
            };
            // Optional lazy `?` suffix (semantics identical for boolean existence match)
            if self.peek() == Some('?') {
                self.pos += 1;
            }
            atom = RegexAst::Repeat {
                inner: Box::new(atom),
                min,
                max,
            };
        }
        Ok(atom)
    }

    fn parse_atom(&mut self) -> Result<RegexAst, ()> {
        let ch = self.next().ok_or(())?;
        match ch {
            '^' => Ok(RegexAst::StartAnchor),
            '$' => Ok(RegexAst::EndAnchor),
            '.' => Ok(RegexAst::Matcher(CharMatcher::Any)),
            '(' => {
                // Support non-capturing `(?:...)` cleanly
                if self.peek() == Some('?') && self.chars.get(self.pos + 1) == Some(&':') {
                    self.pos += 2;
                }
                let inner = self.parse_alt()?;
                if self.next() != Some(')') {
                    return Err(());
                }
                Ok(inner)
            }
            '[' => self.parse_char_class(),
            '\\' => {
                let esc = self.next().ok_or(())?;
                Ok(match esc {
                    'd' => RegexAst::Matcher(CharMatcher::Digit),
                    'w' => RegexAst::Matcher(CharMatcher::Word),
                    's' => RegexAst::Matcher(CharMatcher::Space),
                    'S' => RegexAst::Matcher(CharMatcher::NotSpace),
                    'b' => RegexAst::WordBoundary,
                    other => RegexAst::Matcher(CharMatcher::Literal(other)),
                })
            }
            '*' | '+' | '?' | ')' | '|' => Err(()),
            lit => Ok(RegexAst::Matcher(CharMatcher::Literal(lit))),
        }
    }

    fn parse_char_class(&mut self) -> Result<RegexAst, ()> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut ranges = Vec::new();
        while let Some(ch) = self.next() {
            if ch == ']' && !ranges.is_empty() {
                return Ok(RegexAst::Matcher(CharMatcher::Class { negated, ranges }));
            }
            let start = if ch == '\\' {
                self.next().ok_or(())?
            } else {
                ch
            };
            if self.peek() == Some('-') && self.chars.get(self.pos + 1) != Some(&']') {
                self.pos += 1;
                let end_raw = self.next().ok_or(())?;
                let end = if end_raw == '\\' {
                    self.next().ok_or(())?
                } else {
                    end_raw
                };
                if start <= end {
                    ranges.push((start, end));
                } else {
                    ranges.push((end, start));
                }
            } else {
                ranges.push((start, start));
            }
        }
        Err(())
    }
}

fn compile_nfa(pattern: &str, _case_insensitive: bool) -> Result<Vec<NfaInst>, ()> {
    let ast = RegexParser::parse(pattern)?;
    let mut insts = Vec::new();
    emit_ast(&ast, &mut insts);
    insts.push(NfaInst::Match);
    Ok(insts)
}

fn emit_ast(ast: &RegexAst, out: &mut Vec<NfaInst>) {
    match ast {
        RegexAst::Empty => {}
        RegexAst::Matcher(m) => out.push(NfaInst::Char(m.clone())),
        RegexAst::StartAnchor => out.push(NfaInst::StartAnchor),
        RegexAst::EndAnchor => out.push(NfaInst::EndAnchor),
        RegexAst::WordBoundary => out.push(NfaInst::WordBoundary),
        RegexAst::Concat(items) => {
            for item in items {
                emit_ast(item, out);
            }
        }
        RegexAst::Alt(branches) => {
            if branches.is_empty() {
                return;
            }
            let mut jump_ends = Vec::new();
            for (idx, branch) in branches.iter().enumerate() {
                let is_last = idx + 1 == branches.len();
                if is_last {
                    emit_ast(branch, out);
                } else {
                    let split_pc = out.len();
                    out.push(NfaInst::Split(0, 0));
                    let left_pc = out.len();
                    emit_ast(branch, out);
                    let jmp_pc = out.len();
                    out.push(NfaInst::Jump(0));
                    let right_pc = out.len();
                    out[split_pc] = NfaInst::Split(left_pc, right_pc);
                    jump_ends.push(jmp_pc);
                }
            }
            let end_pc = out.len();
            for jmp_pc in jump_ends {
                out[jmp_pc] = NfaInst::Jump(end_pc);
            }
        }
        RegexAst::Repeat { inner, min, max } => match (*min, *max) {
            (0, Some(1)) => {
                let split_pc = out.len();
                out.push(NfaInst::Split(0, 0));
                let body_pc = out.len();
                emit_ast(inner, out);
                let after_pc = out.len();
                out[split_pc] = NfaInst::Split(body_pc, after_pc);
            }
            (0, None) => {
                let split_pc = out.len();
                out.push(NfaInst::Split(0, 0));
                let body_pc = out.len();
                emit_ast(inner, out);
                out.push(NfaInst::Jump(split_pc));
                let after_pc = out.len();
                out[split_pc] = NfaInst::Split(body_pc, after_pc);
            }
            (1, None) => {
                let body_pc = out.len();
                emit_ast(inner, out);
                let split_pc = out.len();
                out.push(NfaInst::Split(body_pc, split_pc + 1));
            }
            _ => emit_ast(inner, out),
        },
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn add_nfa_state(
    prog: &[NfaInst],
    pc: usize,
    pos: usize,
    chars: &[char],
    visited: &mut [bool],
    list: &mut Vec<usize>,
) {
    if pc >= prog.len() || visited[pc] {
        return;
    }
    visited[pc] = true;
    match &prog[pc] {
        NfaInst::Split(a, b) => {
            add_nfa_state(prog, *a, pos, chars, visited, list);
            add_nfa_state(prog, *b, pos, chars, visited, list);
        }
        NfaInst::Jump(target) => {
            add_nfa_state(prog, *target, pos, chars, visited, list);
        }
        NfaInst::StartAnchor => {
            if pos == 0 {
                add_nfa_state(prog, pc + 1, pos, chars, visited, list);
            }
        }
        NfaInst::EndAnchor => {
            if pos == chars.len() {
                add_nfa_state(prog, pc + 1, pos, chars, visited, list);
            }
        }
        NfaInst::WordBoundary => {
            let prev_word = pos > 0 && is_word_char(chars[pos - 1]);
            let next_word = pos < chars.len() && is_word_char(chars[pos]);
            if prev_word != next_word {
                add_nfa_state(prog, pc + 1, pos, chars, visited, list);
            }
        }
        NfaInst::Char(_) | NfaInst::Match => list.push(pc),
    }
}

fn run_nfa(prog: &[NfaInst], chars: &[char], case_insensitive: bool) -> bool {
    let n_states = prog.len();
    let mut cur = Vec::with_capacity(n_states);
    let mut next = Vec::with_capacity(n_states);
    let mut visited = vec![false; n_states];

    for start in 0..=chars.len() {
        cur.clear();
        visited.fill(false);
        add_nfa_state(prog, 0, start, chars, &mut visited, &mut cur);
        if cur.iter().any(|&pc| matches!(prog[pc], NfaInst::Match)) {
            return true;
        }
        for (idx, &ch) in chars.iter().enumerate().skip(start) {
            next.clear();
            visited.fill(false);
            for &pc in &cur {
                if let NfaInst::Char(matcher) = &prog[pc]
                    && matcher.matches(ch, case_insensitive)
                {
                    add_nfa_state(prog, pc + 1, idx + 1, chars, &mut visited, &mut next);
                }
            }
            if next.is_empty() {
                break;
            }
            if next.iter().any(|&pc| matches!(prog[pc], NfaInst::Match)) {
                return true;
            }
            std::mem::swap(&mut cur, &mut next);
        }
    }
    false
}

const fn default_opacity_scale() -> f32 {
    1.0
}

/// Curated accent color swatches offered in the Environment Isolation settings editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnvColorSwatch {
    pub id: &'static str,
    pub label: &'static str,
    pub titlebar_tint: RgbColor,
    pub border_color: RgbColor,
    pub tab_accent: RgbColor,
}

pub const COLOR_SWATCHES: &[EnvColorSwatch] = &[
    EnvColorSwatch {
        id: "crimson",
        label: "Crimson",
        titlebar_tint: RgbColor::from_u32(0xDC2626),
        border_color: RgbColor::from_u32(0xEF4444),
        tab_accent: RgbColor::from_u32(0xF87171),
    },
    EnvColorSwatch {
        id: "amber",
        label: "Amber",
        titlebar_tint: RgbColor::from_u32(0xD97706),
        border_color: RgbColor::from_u32(0xF59E0B),
        tab_accent: RgbColor::from_u32(0xFBBF24),
    },
    EnvColorSwatch {
        id: "emerald",
        label: "Emerald",
        titlebar_tint: RgbColor::from_u32(0x059669),
        border_color: RgbColor::from_u32(0x10B981),
        tab_accent: RgbColor::from_u32(0x34D399),
    },
    EnvColorSwatch {
        id: "sky",
        label: "Sky",
        titlebar_tint: RgbColor::from_u32(0x0284C7),
        border_color: RgbColor::from_u32(0x38BDF8),
        tab_accent: RgbColor::from_u32(0x7DD3FC),
    },
    EnvColorSwatch {
        id: "violet",
        label: "Violet",
        titlebar_tint: RgbColor::from_u32(0x7C3AED),
        border_color: RgbColor::from_u32(0x8B5CF6),
        tab_accent: RgbColor::from_u32(0xA78BFA),
    },
    EnvColorSwatch {
        id: "rose",
        label: "Rose",
        titlebar_tint: RgbColor::from_u32(0xE11D48),
        border_color: RgbColor::from_u32(0xF43F5E),
        tab_accent: RgbColor::from_u32(0xFB7185),
    },
    EnvColorSwatch {
        id: "cyan",
        label: "Cyan",
        titlebar_tint: RgbColor::from_u32(0x0891B2),
        border_color: RgbColor::from_u32(0x06B6D4),
        tab_accent: RgbColor::from_u32(0x22D3EE),
    },
];

/// Single ordered environment isolation rule combining tag aliases, host glob patterns, and visual style.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvironmentRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub builtin: bool,
    /// Explicit `SessionTarget.env_tag` values matched first (exact case-insensitive).
    pub tag_aliases: Vec<String>,
    /// Case-insensitive glob (`*`, `?`) or hostname/label patterns matched when `env_tag` is absent.
    pub host_patterns: Vec<String>,
    pub style: EnvironmentVisualStyle,
}

impl Default for EnvironmentRule {
    fn default() -> Self {
        Self::custom(1)
    }
}

impl EnvironmentRule {
    /// Creates a new editable custom environment rule.
    pub fn custom(seq: usize) -> Self {
        let swatch = COLOR_SWATCHES[seq % COLOR_SWATCHES.len()];
        let id = format!("custom-{seq}");
        let label = format!("ENV-{seq}");
        Self {
            id: id.clone(),
            name: format!("Custom Env {seq}"),
            enabled: true,
            builtin: false,
            tag_aliases: vec![id.clone()],
            host_patterns: vec![format!("*{id}*")],
            style: EnvironmentVisualStyle {
                id,
                label: label.clone(),
                titlebar_tint: Some(swatch.titlebar_tint),
                titlebar_tint_alpha: 0.18,
                border_color: Some(swatch.border_color),
                border_width_px: 1.5,
                watermark_text: Some(label),
                watermark_opacity: 0.04,
                tab_accent: Some(swatch.tab_accent),
                require_broadcast_confirm: false,
                terminal_theme_id: None,
                terminal_bg_tint: Some(swatch.titlebar_tint),
                terminal_bg_tint_alpha: 0.05,
            },
        }
    }

    /// Returns the 5 curated built-in rules (`Prod`, `Staging`, `Dev`, `Testing`, `Sandbox`).
    pub fn builtin_defaults() -> Vec<Self> {
        let testing_style = EnvironmentVisualStyle {
            id: "testing".to_string(),
            label: "TESTING".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0x0284C7)),
            titlebar_tint_alpha: 0.16,
            border_color: Some(RgbColor::from_u32(0x38BDF8)),
            border_width_px: 1.25,
            watermark_text: Some("TESTING".to_string()),
            watermark_opacity: 0.04,
            tab_accent: Some(RgbColor::from_u32(0x7DD3FC)),
            require_broadcast_confirm: false,
            terminal_theme_id: None,
            terminal_bg_tint: Some(RgbColor::from_u32(0x0284C7)),
            terminal_bg_tint_alpha: 0.04,
        };
        let sandbox_style = EnvironmentVisualStyle {
            id: "sandbox".to_string(),
            label: "SANDBOX".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0x7C3AED)),
            titlebar_tint_alpha: 0.16,
            border_color: Some(RgbColor::from_u32(0x8B5CF6)),
            border_width_px: 1.25,
            watermark_text: Some("SANDBOX".to_string()),
            watermark_opacity: 0.04,
            tab_accent: Some(RgbColor::from_u32(0xA78BFA)),
            require_broadcast_confirm: false,
            terminal_theme_id: None,
            terminal_bg_tint: Some(RgbColor::from_u32(0x7C3AED)),
            terminal_bg_tint_alpha: 0.04,
        };

        vec![
            Self {
                id: "prod".to_string(),
                name: "Production".to_string(),
                enabled: true,
                builtin: true,
                tag_aliases: vec![
                    "prod".to_string(),
                    "production".to_string(),
                    "prd".to_string(),
                ],
                host_patterns: vec![
                    "*.prod.*".to_string(),
                    "*.prod".to_string(),
                    "prod-*".to_string(),
                    "*-prod".to_string(),
                    "*-prod-*".to_string(),
                    "*.production.*".to_string(),
                    "*.production".to_string(),
                    "production-*".to_string(),
                    "*-production".to_string(),
                    "*-production-*".to_string(),
                    "production".to_string(),
                    "prod".to_string(),
                ],
                style: EnvironmentVisualStyle::prod(),
            },
            Self {
                id: "staging".to_string(),
                name: "Staging".to_string(),
                enabled: true,
                builtin: true,
                tag_aliases: vec![
                    "staging".to_string(),
                    "stage".to_string(),
                    "stg".to_string(),
                ],
                host_patterns: vec![
                    "*.staging.*".to_string(),
                    "*.stg.*".to_string(),
                    "staging-*".to_string(),
                    "stg-*".to_string(),
                    "*-staging".to_string(),
                    "*-stg".to_string(),
                    "pre-prod*".to_string(),
                    "*-pre-prod*".to_string(),
                    "*.preprod.*".to_string(),
                    "preprod-*".to_string(),
                    "*-preprod".to_string(),
                ],
                style: EnvironmentVisualStyle::staging(),
            },
            Self {
                id: "dev".to_string(),
                name: "Development".to_string(),
                enabled: true,
                builtin: true,
                tag_aliases: vec!["dev".to_string(), "development".to_string()],
                host_patterns: vec![
                    "*.dev.*".to_string(),
                    "dev-*".to_string(),
                    "*-dev".to_string(),
                    "*-dev-*".to_string(),
                ],
                style: EnvironmentVisualStyle::dev(),
            },
            Self {
                id: "testing".to_string(),
                name: "Testing / QA".to_string(),
                enabled: true,
                builtin: true,
                tag_aliases: vec!["testing".to_string(), "test".to_string(), "qa".to_string()],
                host_patterns: vec![
                    "*.qa.*".to_string(),
                    "*.test.*".to_string(),
                    "qa-*".to_string(),
                    "test-*".to_string(),
                    "*-qa".to_string(),
                    "*-test".to_string(),
                ],
                style: testing_style,
            },
            Self {
                id: "sandbox".to_string(),
                name: "Sandbox".to_string(),
                enabled: true,
                builtin: true,
                tag_aliases: vec!["sandbox".to_string(), "sbx".to_string(), "lab".to_string()],
                host_patterns: vec![
                    "*.sandbox.*".to_string(),
                    "*.sbx.*".to_string(),
                    "sandbox-*".to_string(),
                    "sbx-*".to_string(),
                    "lab-*".to_string(),
                ],
                style: sandbox_style,
            },
        ]
    }

    /// Applies a curated [`EnvColorSwatch`] onto this rule's style.
    pub fn apply_swatch(&mut self, swatch: EnvColorSwatch) {
        self.style.titlebar_tint = Some(swatch.titlebar_tint);
        self.style.border_color = Some(swatch.border_color);
        self.style.tab_accent = Some(swatch.tab_accent);
        self.style.terminal_bg_tint = Some(swatch.titlebar_tint);
        if self.style.terminal_bg_tint_alpha <= 0.001 {
            self.style.terminal_bg_tint_alpha = 0.06;
        }
    }

    pub fn matches_explicit_tag(&self, tag: &str) -> bool {
        let needle = tag.trim();
        if needle.is_empty() {
            return false;
        }
        self.id.eq_ignore_ascii_case(needle)
            || self
                .tag_aliases
                .iter()
                .any(|alias| alias.trim().eq_ignore_ascii_case(needle))
    }

    pub fn matches_candidates(&self, candidates: &[String]) -> bool {
        let guard_negated_prod = self.builtin && self.id == "prod";
        for pattern in &self.host_patterns {
            let pat = pattern.trim();
            if pat.is_empty() {
                continue;
            }
            for cand in candidates {
                if guard_negated_prod && is_negated_prod_candidate(cand) {
                    continue;
                }
                if match_pattern(pat, cand) {
                    return true;
                }
            }
        }
        false
    }
}

/// Returns `true` when `candidate` mentions `prod`/`production` only in a negated or non-prod
/// compound form (e.g. `non-prod-01`, `pre-prod-api`, `reproduction-lab`, `dev-prod-mirror`).
pub fn is_negated_prod_candidate(candidate: &str) -> bool {
    const PROD_TOKENS: &[&str] = &["prod", "production", "prd"];
    const COMPOUND_NEGATED: &[&str] = &[
        "nonprod",
        "preprod",
        "reproduction",
        "nonproduction",
        "preproduction",
        "unproductive",
        "antiprod",
    ];
    const NEGATION_PREFIXES: &[&str] = &[
        "non", "not", "no", "pre", "anti", "pseudo", "mock", "fake", "local", "dev", "test",
        "testing", "qa", "stage", "staging", "stg", "sandbox", "sbx",
    ];

    let tokens: Vec<String> = candidate
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if tokens.is_empty() {
        return false;
    }

    let mut saw_prod = false;
    let mut saw_unnegated_prod = false;
    for (idx, tok) in tokens.iter().enumerate() {
        if PROD_TOKENS.contains(&tok.as_str()) {
            saw_prod = true;
            let negated = idx > 0
                && tokens
                    .get(idx - 1)
                    .is_some_and(|prev| NEGATION_PREFIXES.contains(&prev.as_str()));
            if !negated {
                saw_unnegated_prod = true;
            }
        }
    }

    if saw_prod {
        return !saw_unnegated_prod;
    }
    tokens
        .iter()
        .any(|tok| COMPOUND_NEGATED.contains(&tok.as_str()))
}

/// Returns `true` when `target.payload["environment"]["enabled"]` explicitly opts out (`false`).
pub fn target_explicitly_disabled(target: &SessionTarget) -> bool {
    target
        .payload
        .get("environment")
        .and_then(|v| v.as_object())
        .and_then(|env_obj| env_obj.get("enabled"))
        .and_then(serde_json::Value::as_bool)
        == Some(false)
}

/// Persisted configuration stored under `[plugins.settings."pawsh.env_isolation"]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvIsolationConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub enable_titlebar_tint: bool,
    #[serde(default = "default_true")]
    pub enable_border_highlight: bool,
    #[serde(default = "default_true")]
    pub enable_watermark: bool,
    #[serde(default = "default_opacity_scale")]
    pub watermark_opacity_scale: f32,
    #[serde(default = "default_true")]
    pub enable_tab_accent: bool,
    #[serde(default = "default_true")]
    pub enable_pane_badge: bool,
    #[serde(default = "default_true")]
    pub detect_nested_remote_sessions: bool,
    /// Opt-in subtle terminal canvas background color tint per environment tier (suppressed under High Contrast).
    #[serde(default)]
    pub enable_terminal_bg_tint: bool,
    /// Intensity multiplier for each environment tier's `terminal_bg_tint_alpha` (`0.25..=2.0`, default `1.0`).
    #[serde(default = "default_opacity_scale")]
    pub bg_tint_intensity: f32,
    /// Opt-in automatic per-environment terminal theme switching (suppressed under High Contrast).
    #[serde(default)]
    pub enable_auto_theme: bool,
    #[serde(default = "EnvironmentRule::builtin_defaults")]
    pub rules: Vec<EnvironmentRule>,
    #[serde(default)]
    pub command_guard: DangerousCommandGuardConfig,
}

impl Default for EnvIsolationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            enable_titlebar_tint: true,
            enable_border_highlight: true,
            enable_watermark: true,
            watermark_opacity_scale: 1.0,
            enable_tab_accent: true,
            enable_pane_badge: true,
            detect_nested_remote_sessions: true,
            enable_terminal_bg_tint: false,
            bg_tint_intensity: 1.0,
            enable_auto_theme: false,
            rules: EnvironmentRule::builtin_defaults(),
            command_guard: DangerousCommandGuardConfig::default(),
        }
    }
}

impl EnvIsolationConfig {
    pub const MIN_WATERMARK_SCALE: f32 = 0.25;
    pub const MAX_WATERMARK_SCALE: f32 = 2.0;
    pub const MIN_BG_TINT_INTENSITY: f32 = 0.25;
    pub const MAX_BG_TINT_INTENSITY: f32 = 2.0;

    pub fn clamped(&self) -> Self {
        let mut next = self.clone();
        next.watermark_opacity_scale = if self.watermark_opacity_scale.is_finite() {
            self.watermark_opacity_scale
                .clamp(Self::MIN_WATERMARK_SCALE, Self::MAX_WATERMARK_SCALE)
        } else {
            1.0
        };
        next.bg_tint_intensity = if self.bg_tint_intensity.is_finite() {
            self.bg_tint_intensity
                .clamp(Self::MIN_BG_TINT_INTENSITY, Self::MAX_BG_TINT_INTENSITY)
        } else {
            1.0
        };
        for rule in &mut next.rules {
            rule.style = rule.style.clamped();
        }
        next.command_guard.precompile_rules();
        next
    }

    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self.clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }

    /// Resolves the effective [`EnvironmentVisualStyle`] for `target`, honoring:
    /// 1. Explicit per-host JSON metadata in `target.payload["environment"]` (including custom
    ///    SSH environments and per-host top-bar / border / watermark overrides).
    /// 2. Explicit `target.env_tag` matched against configured rules (respecting disabled rules!).
    /// 3. Ordered `host_patterns` matched ONLY for non-local targets against primary host/label
    ///    fields first, then secondary (`jump_host`) fields.
    /// 4. Master layer toggles (`enable_titlebar_tint`, `enable_border_highlight`,
    ///    `enable_watermark`, `watermark_opacity_scale`, `enable_tab_accent`).
    pub fn resolve_target(&self, target: &SessionTarget) -> Option<EnvironmentVisualStyle> {
        if !self.enabled {
            return None;
        }
        if let Some(style) = self.resolve_explicit_target(target) {
            return Some(style);
        }
        if target_explicitly_disabled(target) || target.payload.get("environment").is_some() {
            return None;
        }
        if let Some(tag) = target
            .env_tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && self.rules.iter().any(|r| r.matches_explicit_tag(tag))
        {
            // Explicit matching rule was disabled by the user; do not fall through to host patterns.
            return None;
        }
        if target.is_local() {
            return None;
        }
        let (primary, secondary) = extract_target_candidates_tiered(target);
        self.resolve_candidates(&primary, &secondary)
    }

    fn resolve_explicit_target(&self, target: &SessionTarget) -> Option<EnvironmentVisualStyle> {
        // Pass 1: per-host `target.payload["environment"]` metadata (e.g. `SshProfile.environment`).
        if let Some(env_obj) = target
            .payload
            .get("environment")
            .and_then(|v| v.as_object())
        {
            if env_obj.get("enabled").and_then(serde_json::Value::as_bool) == Some(false) {
                return None;
            }
            if let Some(style) =
                self.resolve_payload_environment(env_obj, target.env_tag.as_deref())
            {
                return Some(self.apply_layer_toggles(&style));
            }
            return None;
        }

        // Pass 2: explicit `target.env_tag`
        if let Some(tag) = target
            .env_tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(rule) = self.rules.iter().find(|r| r.matches_explicit_tag(tag)) {
                return rule.enabled.then(|| self.apply_layer_toggles(&rule.style));
            }
            if let Some(preset) = EnvironmentVisualStyle::preset(tag) {
                return Some(self.apply_layer_toggles(&preset));
            }
        }
        None
    }

    /// Resolves the first matching enabled rule against `primary` candidates, falling back to
    /// `secondary` candidates (e.g. SSH jump host) only when no primary candidate matches.
    pub fn resolve_candidates(
        &self,
        primary: &[String],
        secondary: &[String],
    ) -> Option<EnvironmentVisualStyle> {
        if !self.enabled {
            return None;
        }
        if !primary.is_empty() {
            for rule in &self.rules {
                if rule.enabled && rule.matches_candidates(primary) {
                    return Some(self.apply_layer_toggles(&rule.style));
                }
            }
        }
        if !secondary.is_empty() {
            for rule in &self.rules {
                if rule.enabled && rule.matches_candidates(secondary) {
                    return Some(self.apply_layer_toggles(&rule.style));
                }
            }
        }
        None
    }

    /// Resolves a trigger-requested `preset_id` through this configuration's master toggle,
    /// per-host opt-out, rule enable switches, and visual layer toggles.
    pub fn resolve_override_preset(
        &self,
        preset_id: &str,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        if !self.enabled || target_explicitly_disabled(target) {
            return None;
        }
        let clean = preset_id.trim();
        if clean.is_empty() {
            return None;
        }
        if let Some(rule) = self.rules.iter().find(|r| r.matches_explicit_tag(clean)) {
            return rule.enabled.then(|| self.apply_layer_toggles(&rule.style));
        }
        if let Some(preset) = EnvironmentVisualStyle::preset(clean) {
            return Some(self.apply_layer_toggles(&preset));
        }
        let label = clean.to_ascii_uppercase();
        let custom = EnvironmentVisualStyle {
            id: clean.to_ascii_lowercase(),
            label: label.clone(),
            titlebar_tint: Some(RgbColor::from_u32(0x2563EB)),
            titlebar_tint_alpha: 0.18,
            border_color: Some(RgbColor::from_u32(0x3B82F6)),
            border_width_px: 1.5,
            watermark_text: Some(label),
            watermark_opacity: 0.045,
            tab_accent: Some(RgbColor::from_u32(0x60A5FA)),
            require_broadcast_confirm: false,
            terminal_theme_id: None,
            terminal_bg_tint: Some(RgbColor::from_u32(0x2563EB)),
            terminal_bg_tint_alpha: 0.05,
        };
        Some(self.apply_layer_toggles(&custom))
    }

    fn resolve_payload_environment(
        &self,
        env_obj: &serde_json::Map<String, serde_json::Value>,
        fallback_tag: Option<&str>,
    ) -> Option<EnvironmentVisualStyle> {
        let preset_slug = parse_payload_preset_slug(env_obj.get("preset")).or_else(|| {
            fallback_tag
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })?;

        // Check if a configured rule matches this environment tag/preset slug.
        let mut style = if let Some(rule) = self
            .rules
            .iter()
            .find(|r| r.matches_explicit_tag(&preset_slug))
        {
            if !rule.enabled {
                return None;
            }
            rule.style.clone()
        } else if let Some(preset) = EnvironmentVisualStyle::preset(&preset_slug) {
            preset
        } else {
            let label = env_obj
                .get("label")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&preset_slug)
                .to_ascii_uppercase();
            EnvironmentVisualStyle {
                id: preset_slug.to_ascii_lowercase(),
                label: label.clone(),
                watermark_text: Some(label),
                ..EnvironmentVisualStyle::dev()
            }
        };

        // Apply per-host explicit overrides from SSH Host Editor (`SshEnvironmentTag`).
        if let Some(label) = env_obj
            .get("label")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            style.label = label.to_string();
        }

        let explicit_top = env_obj
            .get("top_bar_color")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|hex| pawsh_core::parse_hex_color(hex).ok());
        if let Some(rgb) = explicit_top {
            style.titlebar_tint = Some(rgb);
            style.tab_accent = Some(rgb);
        }

        let explicit_border = env_obj
            .get("border_accent_color")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|hex| pawsh_core::parse_hex_color(hex).ok());
        if let Some(rgb) = explicit_border {
            style.border_color = Some(rgb);
        } else if let Some(rgb) = explicit_top {
            style.border_color = Some(rgb);
        }

        if let Some(wm_val) = env_obj.get("watermark_text") {
            match wm_val.as_str() {
                Some(s) => {
                    let trimmed = s.trim();
                    style.watermark_text = (!trimmed.is_empty()).then(|| trimmed.to_string());
                }
                None if wm_val.is_null() => {
                    style.watermark_text = None;
                }
                _ => {}
            }
        }

        if let Some(pct) = env_obj
            .get("watermark_opacity_pct")
            .and_then(serde_json::Value::as_u64)
        {
            style.watermark_opacity = (pct.min(35) as f32) / 100.0;
        }

        Some(style.clamped())
    }

    fn apply_layer_toggles(&self, raw: &EnvironmentVisualStyle) -> EnvironmentVisualStyle {
        let mut style = raw.clamped();
        if !self.enable_titlebar_tint {
            style.titlebar_tint = None;
            style.titlebar_tint_alpha = 0.0;
        }
        if !self.enable_border_highlight {
            style.border_color = None;
            style.border_width_px = 0.0;
        }
        if self.enable_watermark {
            style.watermark_opacity *= self.watermark_opacity_scale;
        } else {
            style.watermark_text = None;
            style.watermark_opacity = 0.0;
        }
        if !self.enable_tab_accent {
            style.tab_accent = None;
        }
        if self.enable_terminal_bg_tint {
            if style.terminal_bg_tint.is_none() {
                style.terminal_bg_tint = raw.titlebar_tint.or(raw.border_color);
            }
            if style.terminal_bg_tint.is_some() {
                let base_alpha = if style.terminal_bg_tint_alpha > 0.001 {
                    style.terminal_bg_tint_alpha
                } else {
                    0.06
                };
                style.terminal_bg_tint_alpha = base_alpha * self.bg_tint_intensity;
            }
        } else {
            style.terminal_bg_tint = None;
            style.terminal_bg_tint_alpha = 0.0;
        }
        if !self.enable_auto_theme {
            style.terminal_theme_id = None;
        }
        style.clamped()
    }
}

/// Parses `SshEnvironmentTag.preset` serialized as either a snake_case string
/// (`"production"`, `"staging"`, `"development"`, `"testing"`, `"sandbox"`) or an
/// externally-tagged custom variant (`{ "custom": "Canary" }`).
fn parse_payload_preset_slug(val: Option<&serde_json::Value>) -> Option<String> {
    let v = val?;
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        return Some(match trimmed.to_ascii_lowercase().as_str() {
            "production" | "prod" | "prd" => "prod".to_string(),
            "staging" | "stage" | "stg" => "staging".to_string(),
            "development" | "dev" => "dev".to_string(),
            "testing" | "test" | "qa" => "testing".to_string(),
            "sandbox" | "sbx" | "lab" => "sandbox".to_string(),
            other => other.to_string(),
        });
    }
    if let Some(obj) = v.as_object()
        && let Some(custom) = obj.get("custom").and_then(|c| c.as_str())
    {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// Extracts searchable strings partitioned into `(primary, secondary)` tiers.
///
/// `primary` holds the target's `label`, `subtitle` (plus host part of `user@host[:port]`), and
/// direct host/URI/name fields from `payload`. `secondary` holds fallback bastion/jump hosts
/// (`jump_host`) so a `dev-*` host reached through a `prod-bastion` resolves to `DEV`, not `PROD`.
pub fn extract_target_candidates_tiered(target: &SessionTarget) -> (Vec<String>, Vec<String>) {
    let mut primary = Vec::with_capacity(8);
    let mut secondary = Vec::with_capacity(2);
    if !target.label.trim().is_empty() {
        primary.push(target.label.trim().to_string());
    }
    if let Some(sub) = target
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        primary.push(sub.to_string());
        // Also expose the hostname portion of `user@host[:port]` subtitles cleanly
        if let Some((_, host_part)) = sub.split_once('@') {
            let host = host_part.split(':').next().unwrap_or(host_part).trim();
            if !host.is_empty() {
                primary.push(host.to_string());
            }
        }
    }
    collect_payload_strings_tiered(&target.payload, &mut primary, &mut secondary);
    (primary, secondary)
}

/// Extracts searchable strings (`label`, `subtitle`, and host/URI fields in `payload`) from a
/// [`SessionTarget`].
pub fn extract_target_candidates(target: &SessionTarget) -> Vec<String> {
    let (mut primary, secondary) = extract_target_candidates_tiered(target);
    primary.extend(secondary);
    primary
}

fn collect_payload_strings_tiered(
    value: &serde_json::Value,
    primary: &mut Vec<String>,
    secondary: &mut Vec<String>,
) {
    let Some(obj) = value.as_object() else {
        return;
    };
    for key in ["host", "hostname", "address", "uri", "name", "env_tag"] {
        if let Some(val) = obj.get(key).and_then(|v| v.as_str()) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                primary.push(trimmed.to_string());
            }
        }
    }
    if let Some(val) = obj.get("jump_host").and_then(|v| v.as_str()) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            secondary.push(trimmed.to_string());
        }
    }
    if let Some(nested) = obj.get("profile").or_else(|| obj.get("target")) {
        collect_payload_strings_tiered(nested, primary, secondary);
    }
}

/// Case-insensitive wildcard glob matcher (`*` matches 0+ chars, `?` matches 1 char).
///
/// Patterns without `*` or `?` match either the full string or a separator-delimited token
/// cleanly. Delegates wildcard matching to [`pawsh_core::glob_match_ci`].
pub fn match_pattern(pattern: &str, text: &str) -> bool {
    let pat = pattern.trim();
    let txt = text.trim();
    if pat.is_empty() || txt.is_empty() {
        return false;
    }
    if !pat.contains('*') && !pat.contains('?') {
        return txt.eq_ignore_ascii_case(pat)
            || txt
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| tok.eq_ignore_ascii_case(pat));
    }
    pawsh_core::glob_match_ci(pat, txt)
}

/// Parses a comma-separated list of aliases or patterns into trimmed non-empty strings.
pub fn parse_csv_list(raw: &str) -> Vec<String> {
    raw.split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// Editable text field focus target inside the Environment Isolation settings tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditField {
    Name,
    BadgeLabel,
    TagAliases,
    HostPatterns,
}

/// Active inline rule editor state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleEditorState {
    pub rule_id: String,
    pub focused_field: EditField,
    pub name_edit: TextEditState,
    pub badge_edit: TextEditState,
    pub tags_edit: TextEditState,
    pub patterns_edit: TextEditState,
}

impl RuleEditorState {
    pub fn from_rule(rule: &EnvironmentRule) -> Self {
        Self {
            rule_id: rule.id.clone(),
            focused_field: EditField::Name,
            name_edit: TextEditState::new(rule.name.clone()),
            badge_edit: TextEditState::new(rule.style.label.clone()),
            tags_edit: TextEditState::new(rule.tag_aliases.join(", ")),
            patterns_edit: TextEditState::new(rule.host_patterns.join(", ")),
        }
    }

    pub fn edit_for(&self, field: EditField) -> &TextEditState {
        match field {
            EditField::Name => &self.name_edit,
            EditField::BadgeLabel => &self.badge_edit,
            EditField::TagAliases => &self.tags_edit,
            EditField::HostPatterns => &self.patterns_edit,
        }
    }

    pub fn edit_for_mut(&mut self, field: EditField) -> &mut TextEditState {
        match field {
            EditField::Name => &mut self.name_edit,
            EditField::BadgeLabel => &mut self.badge_edit,
            EditField::TagAliases => &mut self.tags_edit,
            EditField::HostPatterns => &mut self.patterns_edit,
        }
    }

    pub fn active_edit(&self) -> &TextEditState {
        self.edit_for(self.focused_field)
    }

    pub fn active_edit_mut(&mut self) -> &mut TextEditState {
        self.edit_for_mut(self.focused_field)
    }

    pub fn apply_to_rule(&self, rule: &mut EnvironmentRule) {
        let trimmed_name = self.name_edit.text().trim();
        if !trimmed_name.is_empty() {
            rule.name = trimmed_name.to_string();
        }
        let trimmed_badge = self.badge_edit.text().trim();
        if !trimmed_badge.is_empty() {
            let upper = trimmed_badge.to_ascii_uppercase();
            rule.style.label.clone_from(&upper);
            rule.style.watermark_text = Some(upper);
        }
        rule.tag_aliases = parse_csv_list(self.tags_edit.text());
        rule.host_patterns = parse_csv_list(self.patterns_edit.text());
    }
}

/// Plugin-private UI messages routed through [`pawsh_plugin_api::HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq)]
pub enum EnvIsolationMessage {
    SetEnabled(bool),
    SetTitlebarTint(bool),
    SetBorderHighlight(bool),
    SetWatermark(bool),
    SetWatermarkScale(f32),
    SetTabAccent(bool),
    SetPaneBadge(bool),
    SetDetectNestedRemote(bool),
    SetTerminalBgTint(bool),
    SetBgTintIntensity(f32),
    SetAutoTheme(bool),
    SetRuleThemeId {
        rule_id: String,
        theme_id: Option<String>,
    },
    ToggleRuleEnabled(String),
    ToggleRuleBroadcastGuard(String),
    ApplyRuleSwatch {
        rule_id: String,
        swatch_id: &'static str,
    },
    StartEditRule(String),
    FocusEditField(EditField),
    SetFieldSelection {
        field: EditField,
        anchor: Option<usize>,
        cursor: usize,
    },
    FinishEditRule,
    AddCustomRule,
    DeleteRule(String),
    ResetPresets,
    // Dangerous-command guard settings messages
    SetCommandGuardEnabled(bool),
    ToggleProtectedEnv(String),
    ToggleGuardRuleEnabled(String),
    DeleteGuardRule(String),
    FocusGuardPatternInput,
    SetGuardPatternSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ToggleGuardNewIsRegex,
    AddCustomGuardRule,
    ResetGuardRules,
}

/// Per-session dynamic environment state tracked from active remote commands and OSC 7 hostnames.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionEnvTracker {
    pub is_local: bool,
    pub local_machine_hostname: Option<String>,
    pub in_remote_command: bool,
    pub remote_primary: Vec<String>,
    pub remote_secondary: Vec<String>,
    pub remote_osc7_hostname: Option<String>,
    pub last_dynamic_env_id: Option<String>,
}

/// Shared state between `EnvIsolationPlugin` and `EnvIsolationUiPlugin`.
#[derive(Clone, Debug, Default)]
pub struct EnvIsolationState {
    pub active: bool,
    pub config: EnvIsolationConfig,
    pub editor: Option<RuleEditorState>,
    pub guard_pattern_input: TextEditState,
    pub guard_pattern_focused: bool,
    pub guard_new_is_regex: bool,
    pub sessions: HashMap<SessionId, SessionEnvTracker>,
}

impl EnvIsolationState {
    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>) {
        self.config = EnvIsolationConfig::from_toml(raw_config);
        self.active = true;
    }

    pub fn deactivate(&mut self) {
        self.active = false;
        self.editor = None;
        self.guard_pattern_focused = false;
        self.sessions.clear();
    }

    pub fn on_session_opened(&mut self, session_id: SessionId, target: &SessionTarget) {
        self.sessions.insert(
            session_id,
            SessionEnvTracker {
                is_local: target.is_local(),
                ..SessionEnvTracker::default()
            },
        );
    }

    pub fn on_session_closed(&mut self, session_id: SessionId) {
        self.sessions.remove(&session_id);
    }

    fn compute_dynamic_env_id(&self, tracker: &SessionEnvTracker) -> Option<String> {
        if !self.config.enabled || !self.config.detect_nested_remote_sessions {
            return None;
        }
        if tracker.in_remote_command {
            if let Some(style) = self.config.resolve_candidates(&tracker.remote_primary, &[]) {
                return Some(style.id);
            }
            if let Some(host) = tracker.remote_osc7_hostname.as_deref()
                && let Some(style) = self.config.resolve_candidates(&[host.to_string()], &[])
            {
                return Some(style.id);
            }
            return self
                .config
                .resolve_candidates(&[], &tracker.remote_secondary)
                .map(|s| s.id);
        }
        if !tracker.is_local
            && let Some(host) = tracker.remote_osc7_hostname.as_deref()
        {
            return self
                .config
                .resolve_candidates(&[host.to_string()], &[])
                .map(|s| s.id);
        }
        None
    }

    /// Updates nested remote command tracking for `session_id` and returns `true` only when the
    /// resolved dynamic environment ID actually changed.
    pub fn on_running_command_changed(
        &mut self,
        session_id: SessionId,
        command: Option<&str>,
    ) -> bool {
        let Some(mut tracker) = self.sessions.get(&session_id).cloned() else {
            return false;
        };
        if let Some(cmd) = command
            && let Some(ctx) = pawsh_core::parse_interactive_remote_command(cmd)
        {
            tracker.in_remote_command = true;
            tracker.remote_primary = ctx.target_candidates;
            tracker.remote_secondary = ctx.secondary_candidates;
        } else {
            tracker.in_remote_command = false;
            tracker.remote_primary.clear();
            tracker.remote_secondary.clear();
            if tracker.is_local {
                tracker.remote_osc7_hostname = None;
            }
        }
        let next_id = self.compute_dynamic_env_id(&tracker);
        let changed = next_id != tracker.last_dynamic_env_id;
        tracker.last_dynamic_env_id = next_id;
        self.sessions.insert(session_id, tracker);
        changed
    }

    /// Updates OSC 7 hostname tracking for `session_id` and returns `true` only when the
    /// resolved dynamic environment ID actually changed.
    ///
    /// Idle local shells record their machine hostname without EVER triggering isolation on it.
    pub fn on_cwd_updated(&mut self, session_id: SessionId, hostname: Option<&str>) -> bool {
        let clean = hostname.map(str::trim).filter(|s| !s.is_empty());
        let Some(mut tracker) = self.sessions.get(&session_id).cloned() else {
            return false;
        };
        if tracker.is_local && !tracker.in_remote_command {
            if let Some(host) = clean {
                tracker.local_machine_hostname = Some(host.to_string());
            }
            self.sessions.insert(session_id, tracker);
            return false;
        }
        let is_local_host = clean.is_some_and(|h| {
            h.eq_ignore_ascii_case("localhost")
                || tracker
                    .local_machine_hostname
                    .as_deref()
                    .is_some_and(|local| local.eq_ignore_ascii_case(h))
        });
        tracker.remote_osc7_hostname = if is_local_host {
            None
        } else {
            clean.map(ToString::to_string)
        };
        let next_id = self.compute_dynamic_env_id(&tracker);
        let changed = next_id != tracker.last_dynamic_env_id;
        tracker.last_dynamic_env_id = next_id;
        self.sessions.insert(session_id, tracker);
        changed
    }

    /// Resolves the effective [`EnvironmentVisualStyle`] for `(session_id, target)`.
    pub fn resolve_session(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        if !self.active || !self.config.enabled || target_explicitly_disabled(target) {
            return None;
        }

        let tracker = self.sessions.get(&session_id);
        if self.config.detect_nested_remote_sessions
            && let Some(tr) = tracker
            && tr.in_remote_command
        {
            if let Some(style) = self.config.resolve_candidates(&tr.remote_primary, &[]) {
                return Some(style);
            }
            if let Some(host) = tr.remote_osc7_hostname.as_deref()
                && let Some(style) = self.config.resolve_candidates(&[host.to_string()], &[])
            {
                return Some(style);
            }
            if let Some(style) = self.config.resolve_candidates(&[], &tr.remote_secondary) {
                return Some(style);
            }
        }

        // Explicit static Pass 1 (`payload["environment"]`) and Pass 2 (`target.env_tag`).
        if let Some(style) = self.config.resolve_explicit_target(target) {
            return Some(style);
        }
        if target.payload.get("environment").is_some() {
            return None;
        }
        if let Some(tag) = target
            .env_tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && self
                .config
                .rules
                .iter()
                .any(|r| r.matches_explicit_tag(tag))
        {
            return None;
        }

        // Static remote Pass 3 (`!target.is_local()`): primary -> remote OSC 7 -> secondary (`jump_host`).
        if target.is_local() {
            return None;
        }
        let (primary, secondary) = extract_target_candidates_tiered(target);
        if let Some(style) = self.config.resolve_candidates(&primary, &[]) {
            return Some(style);
        }
        if self.config.detect_nested_remote_sessions
            && let Some(host) = tracker.and_then(|tr| tr.remote_osc7_hostname.as_deref())
            && let Some(style) = self.config.resolve_candidates(&[host.to_string()], &[])
        {
            return Some(style);
        }
        self.config.resolve_candidates(&[], &secondary)
    }

    pub fn next_custom_seq(&self) -> usize {
        let mut n = 1usize;
        while self
            .config
            .rules
            .iter()
            .any(|r| r.id == format!("custom-{n}"))
        {
            n += 1;
        }
        n
    }
}

#[cfg(test)]
mod payload_and_disable_tests {
    use super::*;
    use pawsh_core::RgbColor;

    #[test]
    fn disabling_builtin_rule_suppresses_matching_env_tag() {
        let mut cfg = EnvIsolationConfig::default();
        if let Some(prod) = cfg.rules.iter_mut().find(|r| r.id == "prod") {
            prod.enabled = false;
        }
        let mut target = SessionTarget::local_default();
        target.env_tag = Some("prod".to_string());
        assert!(cfg.resolve_target(&target).is_none());
    }

    #[test]
    fn payload_environment_resolves_custom_ssh_env_and_per_host_overrides() {
        let cfg = EnvIsolationConfig::default();
        let mut target = SessionTarget::local_default();
        target.env_tag = Some("Canary".to_string());
        target.payload = serde_json::json!({
            "host": "canary-eu.example.com",
            "environment": {
                "preset": { "custom": "Canary" },
                "label": "CANARY EU",
                "top_bar_color": "#0EA5E9",
                "border_accent_color": "#38BDF8",
                "watermark_text": "CANARY-EU",
                "watermark_opacity_pct": 8,
                "enabled": true
            }
        });

        let style = cfg.resolve_target(&target).expect("custom SSH payload env");
        assert_eq!(style.id, "canary");
        assert_eq!(style.label, "CANARY EU");
        assert_eq!(style.titlebar_tint, Some(RgbColor::new(0x0E, 0xA5, 0xE9)));
        assert_eq!(style.border_color, Some(RgbColor::new(0x38, 0xBD, 0xF8)));
        assert_eq!(style.watermark_text.as_deref(), Some("CANARY-EU"));
        assert!((style.watermark_opacity - 0.08).abs() < 1e-4);

        // Per-host `enabled: false` disables isolation for that host cleanly.
        target.payload["environment"]["enabled"] = serde_json::Value::Bool(false);
        assert!(cfg.resolve_target(&target).is_none());

        // Master toggle disables even payload-tagged hosts.
        target.payload["environment"]["enabled"] = serde_json::Value::Bool(true);
        let off_cfg = EnvIsolationConfig {
            enabled: false,
            ..Default::default()
        };
        assert!(off_cfg.resolve_target(&target).is_none());
    }
}
