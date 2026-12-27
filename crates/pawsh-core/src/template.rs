//! Shared pure-Rust parameterized command template parser and renderer.
//!
//! Shared by Pawsh's runbooks, snippets, and workflow automation plugins with zero UI or
//! plugin-crate dependencies.
//!
//! Supported placeholder syntaxes:
//! - Built-in context variables (case-insensitive):
//!   `{{host}}`, `{{user}}`, `{{cwd}}`, `{{session}}`, `{{date}}`, `{{time}}`
//! - Interactive prompted variables:
//!   - `{{var_name}}`
//!   - `{{var_name:default_value}}`
//!   - `{{var_name|prompt text}}`
//!   - `{{var_name|prompt text|default_value}}`
//! - Choice / enum variables:
//!   - `{{env|choice:dev,staging,prod}}`
//!   - `{{env|choice:dev,staging,prod|staging}}`
//!   - `{{env|Target environment|choice:dev,staging,prod}}`
//!   - `{{env|Target environment|choice:dev,staging,prod|staging}}`
//! - Literal escaping: `\{{` emits literal `{{`.

use crate::session::SessionTarget;
use crate::time::{civil_from_days, unix_epoch_secs};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Built-in automatically substituted context variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinVar {
    Host,
    User,
    Cwd,
    Session,
    Date,
    Time,
}

impl BuiltinVar {
    /// Parses a variable name into a [`BuiltinVar`] if it matches one of the 6 reserved names.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "host" => Some(Self::Host),
            "user" => Some(Self::User),
            "cwd" => Some(Self::Cwd),
            "session" => Some(Self::Session),
            "date" => Some(Self::Date),
            "time" => Some(Self::Time),
            _ => None,
        }
    }

    #[must_use]
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::User => "user",
            Self::Cwd => "cwd",
            Self::Session => "session",
            Self::Date => "date",
            Self::Time => "time",
        }
    }
}

/// Live terminal/session context values used to resolve built-in template variables.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateContext {
    pub host: String,
    pub user: String,
    pub cwd: String,
    pub session: String,
    pub date: String,
    pub time: String,
}

impl TemplateContext {
    /// Constructs a [`TemplateContext`] populated with current UTC date/time and best-effort
    /// `host`/`user`/`cwd`/`session` extracted from the active terminal session.
    #[must_use]
    pub fn resolve_now(
        target: Option<&SessionTarget>,
        session_title: Option<&str>,
        cwd: Option<&str>,
    ) -> Self {
        let secs = unix_epoch_secs();
        let days = (secs / 86_400).cast_signed();
        let day_secs = secs % 86_400;
        let hour = day_secs / 3600;
        let min = (day_secs % 3600) / 60;
        let sec = day_secs % 60;
        let (year, month, day) = civil_from_days(days);
        let date = format!("{year:04}-{month:02}-{day:02}");
        let time = format!("{hour:02}:{min:02}:{sec:02}");
        Self::resolve_with_clock(target, session_title, cwd, date, time)
    }

    /// Deterministic constructor for callers supplying an explicit clock or unit tests.
    #[must_use]
    pub fn resolve_with_clock(
        target: Option<&SessionTarget>,
        session_title: Option<&str>,
        cwd: Option<&str>,
        date: impl Into<String>,
        time: impl Into<String>,
    ) -> Self {
        let mut user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "user".to_string());
        let mut host = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .unwrap_or_else(|_| "localhost".to_string());
        let mut session = session_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("local")
            .to_string();

        if let Some(t) = target {
            if !t.label.trim().is_empty() {
                session = t.label.trim().to_string();
            }
            if let Some(obj) = t.payload.as_object() {
                if let Some(h) = obj
                    .get("host")
                    .or_else(|| obj.get("hostname"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    host = h.to_string();
                }
                if let Some(u) = obj
                    .get("username")
                    .or_else(|| obj.get("user"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    user = u.to_string();
                }
            }
            if let Some(sub) = t.subtitle.as_deref()
                && let Some((u_part, h_part)) = sub.split_once('@')
            {
                let u_clean = u_part.trim();
                let h_clean = extract_host_without_port(h_part);
                if !u_clean.is_empty() {
                    user = u_clean.to_string();
                }
                if !h_clean.is_empty() {
                    host = h_clean.to_string();
                }
            }
        }

        let resolved_cwd = cwd
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| ".".to_string());

        Self {
            host,
            user,
            cwd: resolved_cwd,
            session,
            date: date.into(),
            time: time.into(),
        }
    }

    #[must_use]
    pub fn value_for(&self, var: BuiltinVar) -> &str {
        match var {
            BuiltinVar::Host => &self.host,
            BuiltinVar::User => &self.user,
            BuiltinVar::Cwd => &self.cwd,
            BuiltinVar::Session => &self.session,
            BuiltinVar::Date => &self.date,
            BuiltinVar::Time => &self.time,
        }
    }
}

/// Extracts the hostname or IPv6 literal from `host`, `host:port`, `[ipv6]`, or `[ipv6]:port`.
fn extract_host_without_port(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(after_open) = trimmed.strip_prefix('[')
        && let Some((ipv6, _rest)) = after_open.split_once(']')
    {
        return ipv6.trim();
    }
    if trimmed.matches(':').count() == 1 {
        return trimmed.split(':').next().unwrap_or(trimmed).trim();
    }
    trimmed
}

/// Interactive prompted variable extracted from a command template.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateVarSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    /// Non-empty when this variable is a choice/enum parameter (`{{env|choice:dev,staging,prod}}`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

impl TemplateVarSpec {
    /// Human-friendly label preferring the explicit prompt text over the raw variable name.
    #[must_use]
    pub fn display_label(&self) -> &str {
        self.prompt
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or(&self.name)
    }

    /// Returns `true` when this variable offers an enumerated set of choices.
    #[must_use]
    pub fn is_choice(&self) -> bool {
        !self.choices.is_empty()
    }

    /// Returns the effective default value, falling back to the first choice when an enum
    /// parameter omits an explicit default.
    #[must_use]
    pub fn effective_default(&self) -> Option<&str> {
        self.default_value
            .as_deref()
            .or_else(|| self.choices.first().map(String::as_str))
    }
}

/// Single parsed token inside a command template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateToken {
    Literal(String),
    Builtin(BuiltinVar),
    Interactive(TemplateVarSpec),
}

/// Parsed representation of a command template ready for variable inspection and rendering.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedTemplate {
    pub tokens: Vec<TemplateToken>,
}

impl ParsedTemplate {
    /// Returns ordered, deduplicated interactive variables needed from the user,
    /// overlaying persisted `param_defaults` when non-empty.
    #[must_use]
    pub fn interactive_vars(
        &self,
        param_defaults: &BTreeMap<String, String>,
    ) -> Vec<TemplateVarSpec> {
        let mut order: Vec<String> = Vec::new();
        let mut specs: HashMap<String, TemplateVarSpec> = HashMap::new();

        for token in &self.tokens {
            if let TemplateToken::Interactive(spec) = token {
                if let Some(existing) = specs.get_mut(&spec.name) {
                    if existing.prompt.is_none() && spec.prompt.is_some() {
                        existing.prompt.clone_from(&spec.prompt);
                    }
                    if existing.choices.is_empty() && !spec.choices.is_empty() {
                        existing.choices.clone_from(&spec.choices);
                    }
                    if existing.default_value.is_none() && spec.default_value.is_some() {
                        existing.default_value.clone_from(&spec.default_value);
                    }
                } else {
                    order.push(spec.name.clone());
                    let mut merged = spec.clone();
                    if let Some(saved_default) = param_defaults.get(&spec.name)
                        && !saved_default.is_empty()
                    {
                        merged.default_value = Some(saved_default.clone());
                    }
                    specs.insert(spec.name.clone(), merged);
                }
            }
        }

        order
            .into_iter()
            .filter_map(|name| specs.remove(&name))
            .collect()
    }

    /// Returns `true` if this template contains at least one interactive placeholder.
    #[must_use]
    pub fn has_interactive_vars(&self) -> bool {
        self.tokens
            .iter()
            .any(|t| matches!(t, TemplateToken::Interactive(_)))
    }

    /// Renders the template substituting built-in context variables and interactive values.
    ///
    /// For interactive variables, resolution priority is:
    /// 1. Explicit `values` provided by the caller / UI
    /// 2. Persisted `param_defaults`
    /// 3. Inline `default_value` (or first choice option for enum placeholders)
    /// 4. Empty string
    #[must_use]
    pub fn render(
        &self,
        ctx: &TemplateContext,
        values: &BTreeMap<String, String>,
        param_defaults: &BTreeMap<String, String>,
    ) -> String {
        let mut merged_inline_defaults: BTreeMap<&str, &str> = BTreeMap::new();
        for token in &self.tokens {
            if let TemplateToken::Interactive(spec) = token
                && let Some(def) = spec.effective_default()
            {
                merged_inline_defaults
                    .entry(spec.name.as_str())
                    .or_insert(def);
            }
        }

        let mut out = String::new();
        for token in &self.tokens {
            match token {
                TemplateToken::Literal(lit) => out.push_str(lit),
                TemplateToken::Builtin(var) => out.push_str(ctx.value_for(*var)),
                TemplateToken::Interactive(spec) => {
                    if let Some(val) = values.get(&spec.name) {
                        out.push_str(val);
                    } else if let Some(saved) = param_defaults.get(&spec.name) {
                        out.push_str(saved);
                    } else if let Some(inline_def) = spec
                        .effective_default()
                        .or_else(|| merged_inline_defaults.get(spec.name.as_str()).copied())
                    {
                        out.push_str(inline_def);
                    }
                }
            }
        }
        out
    }
}

/// Parses `input` into a [`ParsedTemplate`] recognizing built-in context variables,
/// interactive prompted placeholders, choice/enum placeholders, and `\{{` escapes.
#[must_use]
pub fn parse_template(input: &str) -> ParsedTemplate {
    let mut tokens = Vec::new();
    let mut literal_buf = String::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Handle escaped `\{{` -> literal `{{`
        if bytes[i] == b'\\' && i + 2 < bytes.len() && &bytes[i + 1..i + 3] == b"{{" {
            literal_buf.push_str("{{");
            i += 3;
            continue;
        }

        if i + 1 < bytes.len()
            && &bytes[i..i + 2] == b"{{"
            && let Some(rel_end) = input[i + 2..].find("}}")
            && let Some(tok) = parse_placeholder_inner(&input[i + 2..i + 2 + rel_end])
        {
            if !literal_buf.is_empty() {
                tokens.push(TemplateToken::Literal(std::mem::take(&mut literal_buf)));
            }
            tokens.push(tok);
            i = i + 2 + rel_end + 2;
            continue;
        }

        if let Some(ch) = input[i..].chars().next() {
            literal_buf.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    if !literal_buf.is_empty() {
        tokens.push(TemplateToken::Literal(literal_buf));
    }

    ParsedTemplate { tokens }
}

fn parse_choice_segment(segment: &str) -> Option<Vec<String>> {
    let trimmed = segment.trim();
    let prefix = trimmed.get(..7)?;
    if !prefix.eq_ignore_ascii_case("choice:") {
        return None;
    }
    let rest = trimmed.get(7..)?;
    let mut choices = Vec::new();
    for raw_opt in rest.split(',') {
        let opt = raw_opt.trim();
        if !opt.is_empty() && !choices.iter().any(|existing| existing == opt) {
            choices.push(opt.to_string());
        }
    }
    if choices.is_empty() {
        None
    } else {
        Some(choices)
    }
}

fn parse_placeholder_inner(raw: &str) -> Option<TemplateToken> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Pipe-separated syntax:
    // - `{{var|choice:opt1,opt2}}`
    // - `{{var|choice:opt1,opt2|default}}`
    // - `{{var|prompt text|choice:opt1,opt2}}`
    // - `{{var|prompt text|choice:opt1,opt2|default}}`
    // - `{{var|prompt text}}`
    // - `{{var|prompt text|default}}`
    if trimmed.contains('|') {
        let mut parts = trimmed.splitn(4, '|');
        let name = parts.next()?.trim();
        if !is_valid_var_name(name) {
            return None;
        }
        let seg1 = parts.next().unwrap_or("");
        let seg2 = parts.next();
        let seg3 = parts.next();

        // Case A: `{{var|choice:...}}` or `{{var|choice:...|default}}`
        if let Some(choices) = parse_choice_segment(seg1) {
            let explicit_default = seg2
                .map(|s| match seg3 {
                    Some(tail) => format!("{s}|{tail}"),
                    None => s.to_string(),
                })
                .filter(|s| !s.is_empty());
            let default_value = explicit_default.or_else(|| choices.first().cloned());
            return Some(TemplateToken::Interactive(TemplateVarSpec {
                name: name.to_string(),
                prompt: None,
                default_value,
                choices,
            }));
        }

        // Case B: `{{var|prompt|choice:...}}` or `{{var|prompt|choice:...|default}}`
        if let Some(s2) = seg2
            && let Some(choices) = parse_choice_segment(s2)
        {
            let prompt = {
                let p = seg1.trim();
                (!p.is_empty()).then(|| p.to_string())
            };
            let default_value = seg3
                .map(ToString::to_string)
                .filter(|s| !s.is_empty())
                .or_else(|| choices.first().cloned());
            return Some(TemplateToken::Interactive(TemplateVarSpec {
                name: name.to_string(),
                prompt,
                default_value,
                choices,
            }));
        }

        // Case C: standard `{{var|prompt}}` or `{{var|prompt|default}}` (preserving any `|` in default)
        let prompt_part = {
            let p = seg1.trim();
            (!p.is_empty()).then(|| p.to_string())
        };
        let default_part = seg2.map(|s2| match seg3 {
            Some(s3) => format!("{s2}|{s3}"),
            None => s2.to_string(),
        });
        return Some(TemplateToken::Interactive(TemplateVarSpec {
            name: name.to_string(),
            prompt: prompt_part,
            default_value: default_part,
            choices: Vec::new(),
        }));
    }

    // Syntax 2: `{{var_name:default_value}}` (first `:` splits name from default so URLs/ports work)
    if let Some((raw_name, raw_default)) = trimmed.split_once(':') {
        let name = raw_name.trim();
        if !is_valid_var_name(name) {
            return None;
        }
        return Some(TemplateToken::Interactive(TemplateVarSpec {
            name: name.to_string(),
            prompt: None,
            default_value: Some(raw_default.to_string()),
            choices: Vec::new(),
        }));
    }

    // Syntax 3: Built-in variable (`{{host}}`, `{{user}}`, `{{cwd}}`, `{{session}}`, `{{date}}`, `{{time}}`)
    if let Some(builtin) = BuiltinVar::parse(trimmed) {
        return Some(TemplateToken::Builtin(builtin));
    }

    // Syntax 4: Bare interactive variable (`{{var_name}}`)
    if is_valid_var_name(trimmed) {
        return Some(TemplateToken::Interactive(TemplateVarSpec {
            name: trimmed.to_string(),
            prompt: None,
            default_value: None,
            choices: Vec::new(),
        }));
    }

    None
}

fn is_valid_var_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Extracts ordered, deduplicated interactive variables from `input`.
#[must_use]
pub fn extract_interactive_vars(
    input: &str,
    param_defaults: &BTreeMap<String, String>,
) -> Vec<TemplateVarSpec> {
    parse_template(input).interactive_vars(param_defaults)
}

/// Parses and renders `input` in one call.
#[must_use]
pub fn render_template(
    input: &str,
    ctx: &TemplateContext,
    values: &BTreeMap<String, String>,
    param_defaults: &BTreeMap<String, String>,
) -> String {
    parse_template(input).render(ctx, values, param_defaults)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ctx() -> TemplateContext {
        TemplateContext {
            host: "prod-api-01".to_string(),
            user: "deploy".to_string(),
            cwd: "/srv/app".to_string(),
            session: "Production API".to_string(),
            date: "2026-12-27".to_string(),
            time: "09:30:45".to_string(),
        }
    }

    #[test]
    fn substitutes_all_builtin_context_variables_and_escaped_braces() {
        let tpl = r#"echo "{{host}} {{USER}} {{cwd}} {{session}} {{date}} {{time}} \{{literal}}""#;
        let parsed = parse_template(tpl);
        assert!(!parsed.has_interactive_vars());
        let rendered = parsed.render(&sample_ctx(), &BTreeMap::new(), &BTreeMap::new());
        assert_eq!(
            rendered,
            r#"echo "prod-api-01 deploy /srv/app Production API 2026-12-27 09:30:45 {{literal}}""#
        );
    }

    #[test]
    fn extracts_and_renders_all_interactive_variable_syntaxes() {
        let tpl = "curl -s {{endpoint:http://localhost:8080/health}} -H 'X-Token: {{token}}' --max-time {{timeout|Timeout (sec)|5}} # repeat {{token}}";
        let mut saved_defaults = BTreeMap::new();
        saved_defaults.insert("token".to_string(), "saved-tok".to_string());

        let vars = extract_interactive_vars(tpl, &saved_defaults);
        assert_eq!(vars.len(), 3);
        assert_eq!(vars[0].name, "endpoint");
        assert_eq!(vars[0].prompt, None);
        assert_eq!(
            vars[0].default_value.as_deref(),
            Some("http://localhost:8080/health")
        );
        assert!(!vars[0].is_choice());
        assert_eq!(vars[1].name, "token");
        assert_eq!(vars[1].default_value.as_deref(), Some("saved-tok"));
        assert_eq!(vars[2].name, "timeout");
        assert_eq!(vars[2].prompt.as_deref(), Some("Timeout (sec)"));
        assert_eq!(vars[2].default_value.as_deref(), Some("5"));
        assert_eq!(vars[2].display_label(), "Timeout (sec)");

        let mut user_vals = BTreeMap::new();
        user_vals.insert("token".to_string(), "live-999".to_string());
        user_vals.insert("timeout".to_string(), "12".to_string());
        let rendered = render_template(tpl, &sample_ctx(), &user_vals, &saved_defaults);
        assert_eq!(
            rendered,
            "curl -s http://localhost:8080/health -H 'X-Token: live-999' --max-time 12 # repeat live-999"
        );
    }

    #[test]
    fn parses_and_renders_choice_enum_variables_with_and_without_defaults_and_prompts() {
        let tpl = "kubectl --context {{env|choice:dev,staging,prod}} -n {{ns|Namespace|choice:core,payments,edge|payments}} rollout status deploy/{{svc|Service|api}} --tag={{date}}";
        let vars = extract_interactive_vars(tpl, &BTreeMap::new());
        assert_eq!(vars.len(), 3);

        assert_eq!(vars[0].name, "env");
        assert_eq!(vars[0].prompt, None);
        assert!(vars[0].is_choice());
        assert_eq!(vars[0].choices, vec!["dev", "staging", "prod"]);
        assert_eq!(vars[0].default_value.as_deref(), Some("dev"));

        assert_eq!(vars[1].name, "ns");
        assert_eq!(vars[1].prompt.as_deref(), Some("Namespace"));
        assert!(vars[1].is_choice());
        assert_eq!(vars[1].choices, vec!["core", "payments", "edge"]);
        assert_eq!(vars[1].default_value.as_deref(), Some("payments"));

        assert_eq!(vars[2].name, "svc");
        assert!(!vars[2].is_choice());
        assert_eq!(vars[2].default_value.as_deref(), Some("api"));

        // Rendering with empty user values uses choice defaults + built-in {{date}}.
        let default_rendered =
            render_template(tpl, &sample_ctx(), &BTreeMap::new(), &BTreeMap::new());
        assert_eq!(
            default_rendered,
            "kubectl --context dev -n payments rollout status deploy/api --tag=2026-12-27"
        );

        // Rendering with explicit choice overrides substitutes live selections.
        let mut vals = BTreeMap::new();
        vals.insert("env".to_string(), "prod".to_string());
        vals.insert("ns".to_string(), "edge".to_string());
        let live_rendered = render_template(tpl, &sample_ctx(), &vals, &BTreeMap::new());
        assert_eq!(
            live_rendered,
            "kubectl --context prod -n edge rollout status deploy/api --tag=2026-12-27"
        );
    }

    #[test]
    fn merges_repeated_placeholder_metadata_and_handles_choice_with_explicit_default() {
        let tpl = "echo {{tier|choice:dev,staging,prod|staging}} && deploy --tier={{tier}}";
        let vars = extract_interactive_vars(tpl, &BTreeMap::new());
        assert_eq!(vars.len(), 1);
        assert_eq!(vars[0].choices, vec!["dev", "staging", "prod"]);
        assert_eq!(vars[0].default_value.as_deref(), Some("staging"));

        let out = render_template(tpl, &sample_ctx(), &BTreeMap::new(), &BTreeMap::new());
        assert_eq!(out, "echo staging && deploy --tier=staging");
    }

    #[test]
    fn preserves_pipe_characters_inside_standard_default_values() {
        let tpl = "grep -E '{{pat|Regex pattern|foo|bar}}'";
        let vars = extract_interactive_vars(tpl, &BTreeMap::new());
        assert_eq!(vars.len(), 1);
        assert_eq!(vars[0].prompt.as_deref(), Some("Regex pattern"));
        assert_eq!(vars[0].default_value.as_deref(), Some("foo|bar"));
        let out = render_template(tpl, &sample_ctx(), &BTreeMap::new(), &BTreeMap::new());
        assert_eq!(out, "grep -E 'foo|bar'");
    }

    #[test]
    fn resolves_ssh_target_user_and_host_for_context() {
        let mut target = SessionTarget::custom(
            "ssh",
            "web-01",
            &serde_json::json!({ "host": "10.0.2.15", "username": "ubuntu" }),
        )
        .expect("custom session target");
        target.subtitle = Some("ops@web-01.internal:2222".to_string());
        let ctx = TemplateContext::resolve_with_clock(
            Some(&target),
            Some("web-01"),
            Some("/var/www"),
            "2026-12-27",
            "10:00:00",
        );
        assert_eq!(ctx.user, "ops");
        assert_eq!(ctx.host, "web-01.internal");
        assert_eq!(ctx.cwd, "/var/www");
        assert_eq!(ctx.session, "web-01");
    }

    #[test]
    fn resolves_bracketed_and_bare_ipv6_ssh_subtitles_without_truncation() {
        for (subtitle, expected_user, expected_host) in [
            ("ops@[2001:db8::1]:2222", "ops", "2001:db8::1"),
            ("root@[::1]", "root", "::1"),
            (
                "admin@2001:db8:85a3::8a2e:370:7334",
                "admin",
                "2001:db8:85a3::8a2e:370:7334",
            ),
            ("deploy@prod-01.internal:22", "deploy", "prod-01.internal"),
        ] {
            let mut target = SessionTarget::custom("ssh", "ipv6-box", &serde_json::json!({}))
                .expect("custom session target");
            target.subtitle = Some(subtitle.to_string());
            let ctx = TemplateContext::resolve_with_clock(
                Some(&target),
                Some("ipv6-box"),
                Some("/srv"),
                "2026-12-27",
                "10:00:00",
            );
            assert_eq!(ctx.user, expected_user, "subtitle={subtitle}");
            assert_eq!(ctx.host, expected_host, "subtitle={subtitle}");
        }
    }
}
