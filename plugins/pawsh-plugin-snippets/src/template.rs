//! Parameterized snippet template parser and renderer for `pawsh.snippets`.
//!
//! Supports:
//! - Built-in context variables (case-insensitive):
//!   `{{host}}`, `{{user}}`, `{{cwd}}`, `{{session}}`, `{{date}}`, `{{time}}`
//! - Interactive prompted variables:
//!   - `{{var_name}}`
//!   - `{{var_name:default_value}}`
//!   - `{{var_name|prompt text|default_value}}` (and `{{var_name|prompt text}}`)
//!   - Choice / enum variables:
//!     - `{{env|choice:dev,staging,prod}}`
//!     - `{{env|choice:dev,staging,prod|staging}}`
//!     - `{{env|Target environment|choice:dev,staging,prod}}`
//!     - `{{env|Target environment|choice:dev,staging,prod|prod}}`
//! - Literal escaping: `\{{` emits literal `{{`.

use jiff::ZonedDateTime;
use pawsh_core::SessionTarget;
use std::collections::{BTreeMap, HashMap};

/// Built-in automatically substituted context variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TemplateContext {
    pub host: String,
    pub user: String,
    pub cwd: String,
    pub session: String,
    pub date: String,
    pub time: String,
}

impl TemplateContext {
    /// Constructs a [`TemplateContext`] populated with current local date/time via `jiff`
    /// and best-effort host/user/cwd/session extracted from the active terminal session.
    pub fn resolve_now(
        target: Option<&SessionTarget>,
        session_title: Option<&str>,
        cwd: Option<&str>,
    ) -> Self {
        let now = ZonedDateTime::now();
        let date = now.strftime("%Y-%m-%d").to_string();
        let time = now.strftime("%H:%M:%S").to_string();
        Self::resolve_with_clock(target, session_title, cwd, date, time)
    }

    /// Deterministic constructor for unit testing without wall-clock dependence.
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
            // Extract `user@host` or payload `{ user, host }` when available (e.g. SSH target)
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
                let h_clean = h_part.split(':').next().unwrap_or(h_part).trim();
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

/// Interactive prompted variable extracted from a snippet command template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateVarSpec {
    pub name: String,
    pub prompt: Option<String>,
    pub default_value: Option<String>,
    /// Non-empty when this placeholder declares an enumerated choice list
    /// (`{{env|choice:dev,staging,prod}}`).
    pub choices: Vec<String>,
}

impl TemplateVarSpec {
    /// Human-friendly label preferring the explicit prompt text over the raw variable name.
    pub fn display_label(&self) -> &str {
        self.prompt
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or(&self.name)
    }

    /// Returns `true` when this placeholder presents a fixed list of enum choices.
    #[inline]
    pub fn is_choice(&self) -> bool {
        !self.choices.is_empty()
    }

    /// Returns the index in [`Self::choices`] matching `value`, defaulting to `0`.
    pub fn selected_choice_index(&self, value: &str) -> usize {
        self.choices
            .iter()
            .position(|c| c == value)
            .or_else(|| {
                self.default_value
                    .as_deref()
                    .and_then(|d| self.choices.iter().position(|c| c == d))
            })
            .unwrap_or(0)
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
    /// overlaying persisted `param_defaults` when an inline default is omitted (or preferring
    /// persisted user defaults when non-empty).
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
                        && (merged.choices.is_empty() || merged.choices.contains(saved_default))
                    {
                        merged.default_value = Some(saved_default.clone());
                    }
                    specs.insert(spec.name.clone(), merged);
                }
            }
        }

        // Ensure choice variables always have a valid default chosen from `choices`.
        for spec in specs.values_mut() {
            if !spec.choices.is_empty() {
                let valid = spec
                    .default_value
                    .as_ref()
                    .is_some_and(|d| spec.choices.contains(d));
                if !valid {
                    spec.default_value = spec.choices.first().cloned();
                }
            }
        }

        order
            .into_iter()
            .filter_map(|name| specs.remove(&name))
            .collect()
    }

    /// Returns `true` if this template contains at least one interactive placeholder.
    pub fn has_interactive_vars(&self) -> bool {
        self.tokens
            .iter()
            .any(|t| matches!(t, TemplateToken::Interactive(_)))
    }

    /// Renders the template substituting built-in context variables and interactive values.
    ///
    /// For interactive variables, resolution priority is:
    /// 1. Explicit `values` provided by the prompt modal / caller
    /// 2. Persisted `param_defaults` on the snippet
    /// 3. Inline `default_value` inside the placeholder
    /// 4. Empty string
    pub fn render(
        &self,
        ctx: &TemplateContext,
        values: &BTreeMap<String, String>,
        param_defaults: &BTreeMap<String, String>,
    ) -> String {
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
                    } else if let Some(inline_def) = &spec.default_value {
                        out.push_str(inline_def);
                    }
                }
            }
        }
        out
    }
}

/// Parses `input` into a [`ParsedTemplate`] recognizing built-in context variables and
/// interactive prompted placeholders.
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

        if i + 1 < bytes.len() && &bytes[i..i + 2] == b"{{" {
            // Find matching `}}`
            if let Some(rel_end) = input[i + 2..].find("}}") {
                let inner = &input[i + 2..i + 2 + rel_end];
                if let Some(tok) = parse_placeholder_inner(inner) {
                    if !literal_buf.is_empty() {
                        tokens.push(TemplateToken::Literal(std::mem::take(&mut literal_buf)));
                    }
                    tokens.push(tok);
                    i = i + 2 + rel_end + 2;
                    continue;
                }
            }
        }

        let ch = input[i..].chars().next().expect("valid utf8 boundary");
        literal_buf.push(ch);
        i += ch.len_utf8();
    }

    if !literal_buf.is_empty() {
        tokens.push(TemplateToken::Literal(literal_buf));
    }

    ParsedTemplate { tokens }
}

fn parse_placeholder_inner(raw: &str) -> Option<TemplateToken> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Syntax 1: Pipe-delimited interactive & choice forms:
    //   - `{{env|choice:dev,staging,prod}}`
    //   - `{{env|choice:dev,staging,prod|staging}}`
    //   - `{{env|Target environment|choice:dev,staging,prod}}`
    //   - `{{env|Target environment|choice:dev,staging,prod|prod}}`
    //   - `{{var_name|prompt text|default}}` or `{{var_name|prompt text}}`
    if trimmed.contains('|') {
        let parts: Vec<&str> = trimmed.splitn(4, '|').collect();
        let name = parts.first()?.trim();
        if !is_valid_var_name(name) {
            return None;
        }
        let seg1 = parts.get(1).copied().map_or("", str::trim);
        let seg2 = parts.get(2).copied();
        let seg3 = parts.get(3).copied();

        // Form 1a: `{{var|choice:a,b,c}}` or `{{var|choice:a,b,c|default}}`
        if let Some(choices) = parse_choice_segment(seg1) {
            let explicit_default = seg2
                .map(str::trim)
                .filter(|d| !d.is_empty() && choices.iter().any(|c| c == d))
                .map(ToString::to_string)
                .or_else(|| choices.first().cloned());
            return Some(TemplateToken::Interactive(TemplateVarSpec {
                name: name.to_string(),
                prompt: None,
                default_value: explicit_default,
                choices,
            }));
        }

        // Form 1b: `{{var|Prompt|choice:a,b,c}}` or `{{var|Prompt|choice:a,b,c|default}}`
        if let Some(s2) = seg2
            && let Some(choices) = parse_choice_segment(s2.trim())
        {
            let prompt_part = (!seg1.is_empty()).then(|| seg1.to_string());
            let explicit_default = seg3
                .map(str::trim)
                .filter(|d| !d.is_empty() && choices.iter().any(|c| c == d))
                .map(ToString::to_string)
                .or_else(|| choices.first().cloned());
            return Some(TemplateToken::Interactive(TemplateVarSpec {
                name: name.to_string(),
                prompt: prompt_part,
                default_value: explicit_default,
                choices,
            }));
        }

        // Legacy Form 1c: `{{var_name|prompt text|default}}` (preserving any `|` inside default)
        let mut legacy_parts = trimmed.splitn(3, '|');
        let _ = legacy_parts.next()?;
        let prompt_part = legacy_parts.next().map(str::trim).filter(|s| !s.is_empty());
        let default_part = legacy_parts.next().map(ToString::to_string);
        return Some(TemplateToken::Interactive(TemplateVarSpec {
            name: name.to_string(),
            prompt: prompt_part.map(ToString::to_string),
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

fn parse_choice_segment(segment: &str) -> Option<Vec<String>> {
    let prefix = segment.get(..7)?;
    if !prefix.eq_ignore_ascii_case("choice:") {
        return None;
    }
    let body = &segment[7..];
    let mut choices = Vec::new();
    for item in body.split(',') {
        let clean = item.trim();
        if !clean.is_empty() && !choices.iter().any(|c: &String| c == clean) {
            choices.push(clean.to_string());
        }
    }
    if choices.is_empty() {
        None
    } else {
        Some(choices)
    }
}

fn is_valid_var_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Extracts ordered, deduplicated interactive variables from `input`.
pub fn extract_interactive_vars(
    input: &str,
    param_defaults: &BTreeMap<String, String>,
) -> Vec<TemplateVarSpec> {
    parse_template(input).interactive_vars(param_defaults)
}

/// Parses and renders `input` in one call.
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
            date: "2026-12-21".to_string(),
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
            r#"echo "prod-api-01 deploy /srv/app Production API 2026-12-21 09:30:45 {{literal}}""#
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
    fn resolves_ssh_target_user_and_host_for_context() {
        let mut target = SessionTarget::custom(
            "ssh",
            "web-01",
            &serde_json::json!({ "host": "10.0.2.15", "username": "ubuntu" }),
        )
        .unwrap();
        target.subtitle = Some("ops@web-01.internal:2222".to_string());
        let ctx = TemplateContext::resolve_with_clock(
            Some(&target),
            Some("web-01"),
            Some("/var/www"),
            "2026-12-21",
            "10:00:00",
        );
        assert_eq!(ctx.user, "ops");
        assert_eq!(ctx.host, "web-01.internal");
        assert_eq!(ctx.cwd, "/var/www");
        assert_eq!(ctx.session, "web-01");
    }

    #[test]
    fn parses_and_renders_choice_enum_variables_with_optional_prompt_and_default() {
        let tpl = "deploy --env {{env|choice:dev,staging,prod}} --region {{region|Target Region|choice:us-east,eu-west,ap-south|eu-west}} --mode {{mode|choice:fast,safe|safe}} --echo {{env}}";
        let vars = extract_interactive_vars(tpl, &BTreeMap::new());
        assert_eq!(vars.len(), 3);

        assert_eq!(vars[0].name, "env");
        assert!(vars[0].is_choice());
        assert_eq!(vars[0].prompt, None);
        assert_eq!(vars[0].choices, vec!["dev", "staging", "prod"]);
        assert_eq!(vars[0].default_value.as_deref(), Some("dev"));

        assert_eq!(vars[1].name, "region");
        assert!(vars[1].is_choice());
        assert_eq!(vars[1].prompt.as_deref(), Some("Target Region"));
        assert_eq!(vars[1].choices, vec!["us-east", "eu-west", "ap-south"]);
        assert_eq!(vars[1].default_value.as_deref(), Some("eu-west"));
        assert_eq!(vars[1].selected_choice_index("eu-west"), 1);

        assert_eq!(vars[2].name, "mode");
        assert_eq!(vars[2].choices, vec!["fast", "safe"]);
        assert_eq!(vars[2].default_value.as_deref(), Some("safe"));

        // Saved default only overrides when it is a valid choice
        let mut saved = BTreeMap::new();
        saved.insert("env".to_string(), "prod".to_string());
        saved.insert("mode".to_string(), "invalid_choice".to_string());
        let vars_saved = extract_interactive_vars(tpl, &saved);
        assert_eq!(vars_saved[0].default_value.as_deref(), Some("prod"));
        assert_eq!(vars_saved[2].default_value.as_deref(), Some("safe"));

        // Rendering with explicit selection substitutes all occurrences cleanly
        let mut vals = BTreeMap::new();
        vals.insert("env".to_string(), "staging".to_string());
        vals.insert("region".to_string(), "ap-south".to_string());
        let rendered = render_template(tpl, &sample_ctx(), &vals, &BTreeMap::new());
        assert_eq!(
            rendered,
            "deploy --env staging --region ap-south --mode safe --echo staging"
        );
    }

    #[test]
    fn preserves_backward_compat_for_pipe_defaults_and_ignores_empty_choice() {
        let tpl = "cmd {{arg|Choose a|default|with|pipe}} {{bad|choice: , }}";
        let vars = extract_interactive_vars(tpl, &BTreeMap::new());
        assert_eq!(vars.len(), 2);
        assert!(!vars[0].is_choice());
        assert_eq!(vars[0].prompt.as_deref(), Some("Choose a"));
        assert_eq!(vars[0].default_value.as_deref(), Some("default|with|pipe"));
        // Empty choice list degrades gracefully to normal prompt rather than panicking
        assert!(!vars[1].is_choice());
    }
}
