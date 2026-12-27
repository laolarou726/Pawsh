//! Fig / withfig JSON completion spec schema, validation, and normalization.
//!
//! # Security Invariant — Zero Arbitrary Script Execution
//!
//! Real-world `@withfig/autocomplete` specs sometimes include `generators[].script` or
//! `generators[].custom` fields intended to invoke arbitrary shell commands or JavaScript
//! functions. **Pawsh NEVER executes, evaluates, or retains arbitrary `script` / `custom`
//! generator code from untrusted JSON completion specs.**
//!
//! Any `script` / `custom` / `postProcess` / `trigger` field encountered in a JSON spec is
//! strictly ignored and discarded during parsing (with an increment to
//! [`NormalizedFigSpec::ignored_script_generators`] for observability). Only safe, declarative
//! metadata (`subcommands`, `options`, `args`, static `suggestions`, and safe built-in
//! `template` hints `"filepaths"`, `"folders"`, `"history"`, `"help"`) is retained.

use serde::Deserialize;
use std::collections::HashSet;
use thiserror::Error;

/// Strict maximum recursive subcommand nesting depth to prevent stack overflows and DoS.
pub const MAX_SUBCOMMAND_DEPTH: usize = 16;
/// Maximum number of subcommands retained per command/subcommand node.
pub const MAX_SUBCOMMANDS_PER_NODE: usize = 512;
/// Maximum number of options retained per command/subcommand node.
pub const MAX_OPTIONS_PER_NODE: usize = 512;
/// Maximum number of positional args retained per command/subcommand/option node.
pub const MAX_ARGS_PER_NODE: usize = 32;
/// Maximum number of static suggestions retained per argument.
pub const MAX_SUGGESTIONS_PER_ARG: usize = 512;
/// Maximum UTF-8 byte length kept for any single string field (name, description, etc.).
pub const MAX_STRING_BYTES: usize = 2048;

/// Errors produced when parsing or validating a Fig/withfig JSON completion spec.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum FigSpecError {
    #[error("invalid JSON: {0}")]
    InvalidJson(String),
    #[error("spec is missing a valid command name")]
    MissingName,
    #[error("subcommand nesting depth {depth} exceeds safety cap of {max}")]
    MaxDepthExceeded { depth: usize, max: usize },
    #[error("spec file exceeds maximum size limit of {limit} bytes")]
    FileTooLarge { limit: u64 },
    #[error("I/O error: {0}")]
    Io(String),
}

// ---------------------------------------------------------------------------
// Raw Serde Deserialization Types (Faithful to Fig / withfig JSON format)
// ---------------------------------------------------------------------------

/// Fig fields such as `name` accept either a single string (`"git"`) or an array of aliases
/// (`["-f", "--force"]`, `["checkout", "co"]`).
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum NameOrAliases {
    Single(String),
    Multiple(Vec<String>),
}

impl NameOrAliases {
    fn into_clean_names(self) -> Vec<String> {
        let raw = match self {
            Self::Single(s) => vec![s],
            Self::Multiple(v) => v,
        };
        let mut seen = HashSet::with_capacity(raw.len());
        let mut out = Vec::with_capacity(raw.len());
        for item in raw {
            let trimmed = truncate_utf8(item.trim(), MAX_STRING_BYTES);
            if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
                out.push(trimmed);
            }
        }
        out
    }
}

/// Fig `args` accepts either a single `Arg` object or an array of `Arg` objects.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> OneOrMany<T> {
    fn into_vec(self) -> Vec<T> {
        match self {
            Self::One(item) => vec![item],
            Self::Many(items) => items,
        }
    }
}

/// Fig `isRepeatable` accepts either a boolean (`true`/`false`) or a positive integer cap (`3`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
enum RawRepeatable {
    Bool(bool),
    Count(u32),
}

/// Fig `requiresSeparator` accepts either a boolean (`true` -> `"="`) or an explicit separator string.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum RawSeparator {
    Bool(bool),
    Str(String),
}

/// Fig `suggestions` items can be either bare strings (`"json"`) or structured suggestion objects.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum RawSuggestion {
    Plain(String),
    Detailed(RawDetailedSuggestion),
}

#[derive(Clone, Debug, Deserialize)]
struct RawDetailedSuggestion {
    name: NameOrAliases,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    priority: Option<i32>,
    #[serde(rename = "insertValue", default)]
    insert_value: Option<String>,
    #[serde(default)]
    hidden: bool,
}

/// Fig `generators` object.
///
/// SECURITY: `script` and `custom` are deserialized ONLY to detect and discard them so Pawsh
/// NEVER executes shell commands or scripts embedded in untrusted JSON specs.
#[derive(Clone, Debug, Deserialize)]
struct RawGenerator {
    #[serde(default)]
    template: Option<OneOrMany<String>>,
    /// Explicitly ignored for security — NEVER executed.
    #[serde(default)]
    script: Option<serde_json::Value>,
    /// Explicitly ignored for security — NEVER executed.
    #[serde(default)]
    custom: Option<serde_json::Value>,
    /// Optional static suggestions embedded inside a generator object.
    #[serde(default)]
    suggestions: Vec<RawSuggestion>,
}

#[derive(Clone, Debug, Deserialize)]
struct RawArg {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(rename = "isOptional", default)]
    is_optional: bool,
    #[serde(rename = "isVariadic", default)]
    is_variadic: bool,
    #[serde(rename = "isCommand", default)]
    is_command: bool,
    #[serde(default)]
    suggestions: Vec<RawSuggestion>,
    #[serde(default)]
    template: Option<OneOrMany<String>>,
    #[serde(default)]
    generators: Option<OneOrMany<RawGenerator>>,
}

#[derive(Clone, Debug, Deserialize)]
struct RawOption {
    name: NameOrAliases,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    args: Option<OneOrMany<RawArg>>,
    #[serde(rename = "isRequired", default)]
    is_required: bool,
    #[serde(rename = "isRepeatable", default)]
    is_repeatable: Option<RawRepeatable>,
    #[serde(rename = "isPersistent", default)]
    is_persistent: bool,
    #[serde(rename = "exclusiveOn", default)]
    exclusive_on: Vec<String>,
    #[serde(rename = "dependsOn", default)]
    depends_on: Vec<String>,
    #[serde(rename = "requiresSeparator", default)]
    requires_separator: Option<RawSeparator>,
    #[serde(default)]
    priority: Option<i32>,
    #[serde(default)]
    hidden: bool,
}

#[derive(Clone, Debug, Deserialize)]
struct RawSubcommand {
    name: NameOrAliases,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    subcommands: Vec<RawSubcommand>,
    #[serde(default)]
    options: Vec<RawOption>,
    #[serde(default)]
    args: Option<OneOrMany<RawArg>>,
    #[serde(default)]
    priority: Option<i32>,
    #[serde(default)]
    hidden: bool,
}

// ---------------------------------------------------------------------------
// Normalized Safe Runtime Types
// ---------------------------------------------------------------------------

/// Safe built-in template kinds supported by Fig/withfig specs (zero shell execution).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FigTemplate {
    Filepaths,
    Folders,
    History,
    Help,
}

impl FigTemplate {
    fn from_raw(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "filepaths" => Some(Self::Filepaths),
            "folders" => Some(Self::Folders),
            "history" => Some(Self::History),
            "help" => Some(Self::Help),
            _ => None,
        }
    }
}

/// Option repeatability contract (`false` = at most once, `true` = unlimited, `n` = up to `n` times).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FigRepeatPolicy {
    #[default]
    Once,
    Unlimited,
    MaxTimes(u32),
}

impl FigRepeatPolicy {
    /// Returns `true` if an option that has already appeared `used_count` times may be offered again.
    #[inline]
    #[must_use]
    pub const fn allows_more(self, used_count: u32) -> bool {
        match self {
            Self::Once => used_count == 0,
            Self::Unlimited => true,
            Self::MaxTimes(max) => used_count < max,
        }
    }
}

/// Normalized static suggestion entry from a Fig `args.suggestions` array.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigSuggestion {
    pub name: String,
    pub insert_value: Option<String>,
    pub description: String,
    pub icon: Option<String>,
    pub priority: Option<i32>,
}

/// Normalized argument specification for a Fig command, subcommand, or option.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FigArgSpec {
    pub name: String,
    pub description: String,
    pub is_optional: bool,
    pub is_variadic: bool,
    pub is_command: bool,
    pub suggestions: Vec<FigSuggestion>,
    pub templates: Vec<FigTemplate>,
}

impl FigArgSpec {
    /// Returns `true` when this argument accepts filesystem files or directories.
    #[inline]
    #[must_use]
    pub fn expects_path(&self) -> bool {
        self.templates
            .iter()
            .any(|t| matches!(t, FigTemplate::Filepaths | FigTemplate::Folders))
    }

    /// Returns `true` when this argument expects directories exclusively (`"folders"` without `"filepaths"`).
    #[inline]
    #[must_use]
    pub fn dirs_only(&self) -> bool {
        self.templates.contains(&FigTemplate::Folders)
            && !self.templates.contains(&FigTemplate::Filepaths)
    }

    /// Returns `true` when this argument requests shell history completions.
    #[inline]
    #[must_use]
    pub fn wants_history(&self) -> bool {
        self.templates.contains(&FigTemplate::History)
    }

    /// Returns `true` when this argument requests subcommand/help listings.
    #[inline]
    #[must_use]
    pub fn wants_help(&self) -> bool {
        self.templates.contains(&FigTemplate::Help)
    }

    /// Returns `true` when this argument has neither static suggestions nor template hints.
    #[inline]
    #[must_use]
    pub fn is_freeform(&self) -> bool {
        self.suggestions.is_empty() && self.templates.is_empty()
    }
}

/// Normalized CLI option/flag specification from a Fig spec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigOptionSpec {
    pub names: Vec<String>,
    pub short: Option<String>,
    pub long: Option<String>,
    pub description: String,
    pub args: Vec<FigArgSpec>,
    pub is_required: bool,
    pub repeat: FigRepeatPolicy,
    pub is_persistent: bool,
    pub exclusive_on: Vec<String>,
    pub depends_on: Vec<String>,
    pub requires_separator: Option<String>,
    pub priority: Option<i32>,
    pub hidden: bool,
}

impl FigOptionSpec {
    /// Preferred canonical display token (`--long` when present, otherwise `-s` or first name).
    #[inline]
    #[must_use]
    pub fn primary_token(&self) -> &str {
        self.long
            .as_deref()
            .or(self.short.as_deref())
            .or_else(|| self.names.first().map(String::as_str))
            .unwrap_or("")
    }

    /// Returns `true` when this option expects at least one argument value.
    #[inline]
    #[must_use]
    pub fn takes_value(&self) -> bool {
        !self.args.is_empty()
    }

    /// Returns `true` when any declared name of this option matches `token`.
    #[inline]
    #[must_use]
    pub fn matches_token(&self, token: &str, case_insensitive: bool) -> bool {
        self.names.iter().any(|n| {
            if case_insensitive {
                n.eq_ignore_ascii_case(token)
            } else {
                n == token
            }
        })
    }

    /// Returns `true` if this option declares a single-letter POSIX short flag matching `'-'` + `ch`.
    #[inline]
    #[must_use]
    pub fn matches_short_char(&self, ch: char) -> bool {
        self.names.iter().any(|s| {
            let mut chars = s.chars();
            chars.next() == Some('-') && chars.next() == Some(ch) && chars.next().is_none()
        })
    }

    /// Formats short + long forms for docs strips (e.g. `"-f, --force"`).
    #[must_use]
    pub fn format_aliases(&self) -> Option<String> {
        match (self.short.as_deref(), self.long.as_deref()) {
            (Some(s), Some(l)) => Some(format!("{s}, {l}")),
            _ => None,
        }
    }
}

/// Normalized recursive subcommand specification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigSubcommandSpec {
    pub name: String,
    pub aliases: Vec<String>,
    pub description: String,
    pub subcommands: Vec<FigSubcommandSpec>,
    pub options: Vec<FigOptionSpec>,
    pub args: Vec<FigArgSpec>,
    pub priority: Option<i32>,
    pub hidden: bool,
}

impl FigSubcommandSpec {
    #[inline]
    #[must_use]
    pub fn matches_token(&self, token: &str, case_insensitive: bool) -> bool {
        let eq = |a: &str, b: &str| {
            if case_insensitive {
                a.eq_ignore_ascii_case(b)
            } else {
                a == b
            }
        };
        eq(&self.name, token) || self.aliases.iter().any(|a| eq(a, token))
    }
}

/// Normalized top-level Fig/withfig command completion specification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigCommandSpec {
    pub name: String,
    pub aliases: Vec<String>,
    pub description: String,
    pub subcommands: Vec<FigSubcommandSpec>,
    pub options: Vec<FigOptionSpec>,
    pub args: Vec<FigArgSpec>,
    /// File name (or relative path inside `completions/`) this spec was loaded from.
    pub source_file: String,
    /// `true` when loaded from `<config>/completions/community/`, `false` for user specs.
    pub is_community: bool,
}

/// Result of parsing and normalizing a single Fig JSON completion spec file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedFigSpec {
    pub spec: FigCommandSpec,
    /// Count of untrusted `generators[].script` or `generators[].custom` fields safely ignored.
    pub ignored_script_generators: usize,
}

/// Parses and normalizes raw Fig/withfig JSON bytes with strict depth and security enforcement.
pub fn parse_fig_spec_bytes(
    bytes: &[u8],
    source_file: impl Into<String>,
    is_community: bool,
) -> Result<NormalizedFigSpec, FigSpecError> {
    // Reject overly nested JSON payloads upfront before recursive normalization.
    let raw_val: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|err| FigSpecError::InvalidJson(err.to_string()))?;
    validate_subcommand_depth_iterative(&raw_val, MAX_SUBCOMMAND_DEPTH)?;

    let raw: RawSubcommand = serde_json::from_value(raw_val)
        .map_err(|err| FigSpecError::InvalidJson(err.to_string()))?;

    let mut ignored_script_generators = 0usize;
    let normalized = normalize_subcommand(raw, 0, &mut ignored_script_generators)?;

    if ignored_script_generators > 0 {
        tracing::debug!(
            command = %normalized.name,
            ignored_script_generators,
            "ignored untrusted script/custom generators in Fig completion spec"
        );
    }

    Ok(NormalizedFigSpec {
        spec: FigCommandSpec {
            name: normalized.name,
            aliases: normalized.aliases,
            description: normalized.description,
            subcommands: normalized.subcommands,
            options: normalized.options,
            args: normalized.args,
            source_file: source_file.into(),
            is_community,
        },
        ignored_script_generators,
    })
}

/// Convenience wrapper for parsing UTF-8 JSON strings.
pub fn parse_fig_spec_str(
    json: &str,
    source_file: impl Into<String>,
    is_community: bool,
) -> Result<NormalizedFigSpec, FigSpecError> {
    parse_fig_spec_bytes(json.as_bytes(), source_file, is_community)
}

/// Iteratively verifies that `subcommands` nesting never exceeds `max_depth` without risking
/// call-stack overflow on hostile JSON payloads.
fn validate_subcommand_depth_iterative(
    root: &serde_json::Value,
    max_depth: usize,
) -> Result<(), FigSpecError> {
    let mut stack: Vec<(&serde_json::Value, usize)> = vec![(root, 0)];
    while let Some((node, depth)) = stack.pop() {
        if depth > max_depth {
            return Err(FigSpecError::MaxDepthExceeded {
                depth,
                max: max_depth,
            });
        }
        if let Some(subs) = node
            .get("subcommands")
            .and_then(serde_json::Value::as_array)
        {
            for sub in subs {
                stack.push((sub, depth + 1));
            }
        }
    }
    Ok(())
}

fn normalize_subcommand(
    raw: RawSubcommand,
    depth: usize,
    ignored_scripts: &mut usize,
) -> Result<FigSubcommandSpec, FigSpecError> {
    if depth > MAX_SUBCOMMAND_DEPTH {
        return Err(FigSpecError::MaxDepthExceeded {
            depth,
            max: MAX_SUBCOMMAND_DEPTH,
        });
    }

    let mut names = raw.name.into_clean_names();
    if names.is_empty() {
        return Err(FigSpecError::MissingName);
    }
    let name = names.remove(0);
    let aliases = names;

    let mut subcommands = Vec::with_capacity(raw.subcommands.len().min(MAX_SUBCOMMANDS_PER_NODE));
    for sub in raw.subcommands.into_iter().take(MAX_SUBCOMMANDS_PER_NODE) {
        if let Ok(norm) = normalize_subcommand(sub, depth + 1, ignored_scripts) {
            subcommands.push(norm);
        }
    }

    let mut options = Vec::with_capacity(raw.options.len().min(MAX_OPTIONS_PER_NODE));
    for opt in raw.options.into_iter().take(MAX_OPTIONS_PER_NODE) {
        if let Some(norm) = normalize_option(opt, ignored_scripts) {
            options.push(norm);
        }
    }

    let args = raw.args.map_or_default(|a| {
        a.into_vec()
            .into_iter()
            .take(MAX_ARGS_PER_NODE)
            .map(|arg| normalize_arg(arg, ignored_scripts))
            .collect()
    });

    Ok(FigSubcommandSpec {
        name,
        aliases,
        description: clean_description(raw.description),
        subcommands,
        options,
        args,
        priority: raw.priority.map(|p| p.clamp(0, 100)),
        hidden: raw.hidden,
    })
}

fn normalize_option(raw: RawOption, ignored_scripts: &mut usize) -> Option<FigOptionSpec> {
    let names = raw.name.into_clean_names();
    if names.is_empty() {
        return None;
    }

    let mut short: Option<String> = None;
    let mut long: Option<String> = None;
    for n in &names {
        if n.starts_with("--") {
            if long.is_none() {
                long = Some(n.clone());
            }
        } else if n.starts_with('-') && n.len() == 2 {
            if short.is_none() {
                short = Some(n.clone());
            }
        } else if long.is_none() && short.is_some() {
            long = Some(n.clone());
        } else if short.is_none() {
            short = Some(n.clone());
        }
    }

    let repeat = match raw.is_repeatable {
        None | Some(RawRepeatable::Bool(false) | RawRepeatable::Count(0 | 1)) => {
            FigRepeatPolicy::Once
        }
        Some(RawRepeatable::Bool(true)) => FigRepeatPolicy::Unlimited,
        Some(RawRepeatable::Count(n)) => FigRepeatPolicy::MaxTimes(n),
    };

    let requires_separator = match raw.requires_separator {
        None | Some(RawSeparator::Bool(false)) => None,
        Some(RawSeparator::Bool(true)) => Some("=".to_string()),
        Some(RawSeparator::Str(s)) => {
            let trimmed = truncate_utf8(s.trim(), 16);
            (!trimmed.is_empty()).then_some(trimmed)
        }
    };

    let exclusive_on = clean_string_list(raw.exclusive_on, 64);
    let depends_on = clean_string_list(raw.depends_on, 64);

    let args = raw.args.map_or_default(|a| {
        a.into_vec()
            .into_iter()
            .take(MAX_ARGS_PER_NODE)
            .map(|arg| normalize_arg(arg, ignored_scripts))
            .collect()
    });

    Some(FigOptionSpec {
        names,
        short,
        long,
        description: clean_description(raw.description),
        args,
        is_required: raw.is_required,
        repeat,
        is_persistent: raw.is_persistent,
        exclusive_on,
        depends_on,
        requires_separator,
        priority: raw.priority.map(|p| p.clamp(0, 100)),
        hidden: raw.hidden,
    })
}

fn normalize_arg(raw: RawArg, ignored_scripts: &mut usize) -> FigArgSpec {
    let mut templates = Vec::new();
    let mut push_template = |raw_t: &str| {
        if let Some(t) = FigTemplate::from_raw(raw_t)
            && !templates.contains(&t)
        {
            templates.push(t);
        }
    };

    if let Some(tpl) = raw.template {
        for item in tpl.into_vec() {
            push_template(&item);
        }
    }

    let mut suggestions = Vec::new();
    collect_suggestions(raw.suggestions, &mut suggestions);

    if let Some(gens) = raw.generators {
        for gen_item in gens.into_vec() {
            // SECURITY: strictly ignore & count any `script` or `custom` field — NEVER execute!
            if gen_item.script.is_some() || gen_item.custom.is_some() {
                *ignored_scripts = ignored_scripts.saturating_add(1);
            }
            if let Some(tpl) = gen_item.template {
                for item in tpl.into_vec() {
                    push_template(&item);
                }
            }
            collect_suggestions(gen_item.suggestions, &mut suggestions);
        }
    }

    let name = raw
        .name
        .map(|n| truncate_utf8(n.trim(), 128))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "arg".to_string());

    FigArgSpec {
        name,
        description: clean_description(raw.description),
        is_optional: raw.is_optional,
        is_variadic: raw.is_variadic,
        is_command: raw.is_command,
        suggestions,
        templates,
    }
}

fn collect_suggestions(raw_items: Vec<RawSuggestion>, out: &mut Vec<FigSuggestion>) {
    for raw in raw_items {
        if out.len() >= MAX_SUGGESTIONS_PER_ARG {
            break;
        }
        match raw {
            RawSuggestion::Plain(text) => {
                let name = truncate_utf8(text.trim(), MAX_STRING_BYTES);
                if !name.is_empty() {
                    out.push(FigSuggestion {
                        name,
                        insert_value: None,
                        description: String::new(),
                        icon: None,
                        priority: None,
                    });
                }
            }
            RawSuggestion::Detailed(det) => {
                if det.hidden {
                    continue;
                }
                let names = det.name.into_clean_names();
                let desc = clean_description(det.description);
                let icon = det
                    .icon
                    .map(|s| truncate_utf8(s.trim(), 64))
                    .filter(|s| !s.is_empty());
                let insert_value = det
                    .insert_value
                    .map(|s| truncate_utf8(s.trim(), MAX_STRING_BYTES))
                    .filter(|s| !s.is_empty());
                let priority = det.priority.map(|p| p.clamp(0, 100));
                for name in names {
                    if out.len() >= MAX_SUGGESTIONS_PER_ARG {
                        break;
                    }
                    out.push(FigSuggestion {
                        name,
                        insert_value: insert_value.clone(),
                        description: desc.clone(),
                        icon: icon.clone(),
                        priority,
                    });
                }
            }
        }
    }
}

fn clean_description(desc: Option<String>) -> String {
    let Some(raw) = desc else {
        return String::new();
    };
    let single_line = raw.replace(['\r', '\n'], " ");
    truncate_utf8(single_line.trim(), MAX_STRING_BYTES)
}

fn clean_string_list(items: Vec<String>, max_len: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        if out.len() >= max_len {
            break;
        }
        let cleaned = truncate_utf8(item.trim(), 128);
        if !cleaned.is_empty() && seen.insert(cleaned.clone()) {
            out.push(cleaned);
        }
    }
    out
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}
