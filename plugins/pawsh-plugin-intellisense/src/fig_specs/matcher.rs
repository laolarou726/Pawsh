//! Command-line state resolution and completion collectors for external Fig/withfig specs.
//!
//! # Precedence Invariant
//!
//! Native Rust specs (`crate::specs`) ALWAYS take precedence over loaded Fig JSON specs for
//! the same command, subcommand, or option:
//! - In command position, Fig specs run strictly AFTER native specs and builtins, deduplicating
//!   against `seen` and ranking at `TIER_FIG_COMMAND_SPEC` (500) < native `TIER_COMMAND_SPEC` (520)
//!   and > raw `$PATH` executables (440).
//! - For commands covered by a native Rust spec, native resolution always owns the command
//!   description, signature, subcommands, and flags; Fig specs only fill in missing subcommands
//!   or non-colliding flags without ever overriding native entries.
//! - For commands NOT covered by a native Rust spec, Fig specs provide full recursive
//!   subcommand, option (`isRequired`, `isRepeatable`, `exclusiveOn`, `dependsOn`), static
//!   suggestion, and safe built-in template (`filepaths`, `folders`, `history`, `help`) support.

use crate::engine::FuzzyMatcher;
use crate::fig_specs::loader::LoadedFigCatalog;
use crate::fig_specs::schema::{
    FigArgSpec, FigCommandSpec, FigOptionSpec, FigSubcommandSpec, FigSuggestion,
};
use crate::parser::{ActiveTokenKind, ParsedCommandLine, QuoteState, escape_for_shell};
use crate::specs::ResolvedCommandContext;
use crate::types::{
    ActiveParamHint, CommandSignature, CompletionItem, CompletionKind, SessionEnvSnapshot,
    ShellDialect, strip_windows_exec_ext,
};
use pawsh_core::usize_to_i32_sat;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

/// Command-position tier for external Fig JSON specs (below native 520, above `$PATH` 440).
pub const TIER_FIG_COMMAND_SPEC: i32 = 500;
/// Subcommand tier for standalone Fig JSON commands.
pub const TIER_FIG_SUBCOMMAND: i32 = 595;
/// Subcommand tier when augmenting a native command with a missing Fig subcommand.
pub const TIER_FIG_AUGMENT_SUBCOMMAND: i32 = 575;
/// Option tier when actively typing a flag for a Fig command.
pub const TIER_FIG_ACTIVE_FLAG: i32 = 575;
/// Option tier when augmenting a native command with a missing Fig flag.
pub const TIER_FIG_AUGMENT_FLAG: i32 = 555;
/// Proactive tier for required/high-priority Fig options after a trailing space.
pub const TIER_FIG_PROACTIVE_FLAG: i32 = 455;
/// Secondary option tier surfaced on manual `Ctrl+Space`.
pub const TIER_FIG_MANUAL_FLAG: i32 = 415;
/// Static suggestion value tier for Fig `args.suggestions`.
pub const TIER_FIG_SUGGESTION_VALUE: i32 = 575;

#[inline]
fn scale_fuzzy_score(raw: i32) -> i32 {
    (raw.clamp(0, 400) * 250) / 400
}

#[inline]
fn starts_with_ci(candidate: &str, prefix: &str) -> bool {
    if candidate.is_ascii() && prefix.is_ascii() {
        candidate.len() >= prefix.len()
            && candidate.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    } else {
        let mut c_chars = candidate.chars().flat_map(char::to_lowercase);
        let mut p_chars = prefix.chars().flat_map(char::to_lowercase);
        p_chars.all(|pc| c_chars.next() == Some(pc))
    }
}

#[inline]
fn priority_bonus(priority: Option<i32>) -> i32 {
    priority.map_or(0, |p| (p.clamp(0, 100) - 50) / 2)
}

#[inline]
fn is_short_cluster_candidate(token: &str) -> bool {
    token.len() >= 3
        && token.starts_with('-')
        && !token.starts_with("--")
        && token[1..].bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Exact resolved command-line state against an external [`FigCommandSpec`].
#[derive(Clone, Debug)]
pub struct ResolvedFigContext<'a> {
    pub command: &'a FigCommandSpec,
    pub subcommand_chain: Vec<&'a FigSubcommandSpec>,
    pub active_options: &'a [FigOptionSpec],
    pub active_args: &'a [FigArgSpec],
    pub active_subcommands: &'a [FigSubcommandSpec],
    pub positional_index: usize,
    pub used_option_counts: HashMap<&'a str, u32>,
    pub used_option_tokens: HashSet<&'a str>,
    pub excluded_by_used: HashSet<&'a str>,
    pub pending_option: Option<&'a FigOptionSpec>,
    pub pending_option_arg_index: usize,
    pub after_double_dash: bool,
}

impl<'a> ResolvedFigContext<'a> {
    /// Returns the active [`FigArgSpec`] currently being filled at the cursor (either a pending
    /// option's value argument or the active positional argument).
    #[must_use]
    pub fn active_arg_spec(&self) -> Option<&'a FigArgSpec> {
        if let Some(opt) = self.pending_option {
            if let Some(arg) = opt.args.get(self.pending_option_arg_index) {
                return Some(arg);
            }
            return opt.args.last().filter(|a| a.is_variadic);
        }
        if self.active_args.is_empty() {
            return None;
        }
        if let Some(arg) = self.active_args.get(self.positional_index) {
            Some(arg)
        } else {
            self.active_args.last().filter(|a| a.is_variadic)
        }
    }

    #[must_use]
    pub fn expects_path(&self) -> bool {
        self.active_arg_spec().is_some_and(FigArgSpec::expects_path)
    }

    #[must_use]
    pub fn dirs_only(&self) -> bool {
        self.active_arg_spec().is_some_and(FigArgSpec::dirs_only)
    }

    /// Returns `true` when `opt` MUST NOT be suggested in the current command state:
    /// - Hidden option
    /// - Repeat limit reached (`!opt.repeat.allows_more(used_count)`)
    /// - Any entry in `opt.exclusive_on` is already present (or an already-used option excludes `opt`)
    /// - `opt.depends_on` is non-empty and at least one prerequisite option is NOT yet present
    #[must_use]
    pub fn is_option_excluded(&self, opt: &FigOptionSpec) -> bool {
        if opt.hidden {
            return true;
        }
        let used_count = opt
            .names
            .iter()
            .filter_map(|n| self.used_option_counts.get(n.as_str()).copied())
            .max()
            .unwrap_or(0);
        if !opt.repeat.allows_more(used_count) {
            return true;
        }
        if opt
            .exclusive_on
            .iter()
            .any(|ex| self.used_option_tokens.contains(ex.as_str()))
        {
            return true;
        }
        if opt
            .names
            .iter()
            .any(|n| self.excluded_by_used.contains(n.as_str()))
        {
            return true;
        }
        if !opt.depends_on.is_empty()
            && opt
                .depends_on
                .iter()
                .any(|dep| !self.used_option_tokens.contains(dep.as_str()))
        {
            return true;
        }
        false
    }

    /// Returns all applicable options for the active context: active node options first,
    /// followed by `isPersistent` parent subcommand and root command options (plus root options
    /// when no subcommand was selected).
    #[must_use]
    pub fn all_applicable_options(&self) -> Vec<&'a FigOptionSpec> {
        let mut seen: HashSet<&'a str> = HashSet::new();
        let mut out = Vec::with_capacity(self.active_options.len() + self.command.options.len());

        for opt in self.active_options {
            if seen.insert(opt.primary_token()) {
                out.push(opt);
            }
        }
        for sub in self.subcommand_chain.iter().rev().skip(1) {
            for opt in &sub.options {
                if opt.is_persistent && seen.insert(opt.primary_token()) {
                    out.push(opt);
                }
            }
        }
        if !self.subcommand_chain.is_empty() {
            for opt in &self.command.options {
                if opt.is_persistent && seen.insert(opt.primary_token()) {
                    out.push(opt);
                }
            }
        }
        out
    }

    /// Builds a clean live [`CommandSignature`] and [`ActiveParamHint`] for the popup header.
    #[must_use]
    pub fn build_signature(&self, context_label: Option<String>) -> CommandSignature {
        let mut command_path = self.command.name.clone();
        for sub in &self.subcommand_chain {
            command_path.push(' ');
            command_path.push_str(&sub.name);
        }

        let mut syntax = command_path.clone();
        if !self.active_options.is_empty() || !self.command.options.is_empty() {
            syntax.push_str(" [options]");
        }
        if !self.active_subcommands.is_empty() {
            syntax.push_str(" <subcommand>");
        }
        for arg in self.active_args {
            syntax.push(' ');
            format_fig_arg_placeholder(arg, &mut syntax);
        }

        let active_param = if let Some(opt) = self.pending_option {
            self.active_arg_spec().map(|arg| ActiveParamHint {
                name: arg.name.clone(),
                description: if arg.description.is_empty() {
                    opt.description.clone()
                } else {
                    arg.description.clone()
                },
                required: !arg.is_optional,
                flag_label: Some(
                    opt.format_aliases()
                        .unwrap_or_else(|| opt.primary_token().to_string()),
                ),
            })
        } else {
            self.active_arg_spec().map(|arg| ActiveParamHint {
                name: arg.name.clone(),
                description: arg.description.clone(),
                required: !arg.is_optional,
                flag_label: None,
            })
        };

        CommandSignature {
            command_path,
            syntax,
            active_param,
            context_label,
        }
    }
}

/// Resolves a parsed command line against an external Fig JSON spec catalog.
#[must_use]
pub fn resolve_fig_command_context<'a>(
    catalog: &'a LoadedFigCatalog,
    parsed: &ParsedCommandLine,
    env: &SessionEnvSnapshot,
) -> Option<ResolvedFigContext<'a>> {
    let cmd_name = parsed.command_name.as_deref()?;
    let base = cmd_name.rsplit(['/', '\\']).next().unwrap_or(cmd_name);
    let normalized = strip_windows_exec_ext(base);
    if normalized.is_empty() {
        return None;
    }

    let case_insensitive = env.os.is_case_insensitive_commands() || env.shell.is_windows_shell();
    let command = catalog.lookup(normalized, case_insensitive)?;
    Some(resolve_for_command(command, parsed, case_insensitive))
}

/// Resolves `parsed` against a specific [`FigCommandSpec`].
#[must_use]
pub fn resolve_for_command<'a>(
    command: &'a FigCommandSpec,
    parsed: &ParsedCommandLine,
    case_insensitive: bool,
) -> ResolvedFigContext<'a> {
    let mut subcommand_chain: Vec<&'a FigSubcommandSpec> = Vec::new();
    let mut active_options: &'a [FigOptionSpec] = &command.options;
    let mut active_args: &'a [FigArgSpec] = &command.args;
    let mut active_subcommands: &'a [FigSubcommandSpec] = &command.subcommands;
    let mut positional_index = 0usize;
    let mut used_option_counts: HashMap<&'a str, u32> = HashMap::new();
    let mut used_option_tokens: HashSet<&'a str> = HashSet::new();
    let mut excluded_by_used: HashSet<&'a str> = HashSet::new();
    let mut pending_option: Option<&'a FigOptionSpec> = None;
    let mut pending_option_arg_index = 0usize;
    let mut seen_double_dash = false;

    for raw_arg in &parsed.prev_args {
        let arg = raw_arg.as_str();

        // 1. Consume pending option value first (unless optional & next token is clearly a new flag).
        if let Some(opt) = pending_option {
            let current_arg = opt
                .args
                .get(pending_option_arg_index)
                .or_else(|| opt.args.last().filter(|a| a.is_variadic));
            let is_optional_flag_break =
                current_arg.is_some_and(|a| a.is_optional) && arg.starts_with('-') && arg != "-";
            if !is_optional_flag_break {
                let is_variadic = current_arg.is_some_and(|a| a.is_variadic);
                if !is_variadic {
                    pending_option_arg_index += 1;
                    if pending_option_arg_index >= opt.args.len() {
                        pending_option = None;
                        pending_option_arg_index = 0;
                    }
                }
                continue;
            }
            pending_option = None;
            pending_option_arg_index = 0;
        }

        // 2. End-of-options marker `--`.
        if !seen_double_dash && parsed.after_double_dash && arg == "--" {
            seen_double_dash = true;
            continue;
        }

        // 3. Option tokens before `--`.
        if !seen_double_dash && arg.len() >= 2 && arg.starts_with('-') {
            if let Some((flag_part, _inline_val)) = arg.split_once('=') {
                if let Some(found) =
                    find_option_in_scopes(flag_part, command, &subcommand_chain, case_insensitive)
                {
                    record_used_option(
                        found,
                        &mut used_option_counts,
                        &mut used_option_tokens,
                        &mut excluded_by_used,
                    );
                }
                continue;
            }

            if let Some(found) =
                find_option_in_scopes(arg, command, &subcommand_chain, case_insensitive)
            {
                record_used_option(
                    found,
                    &mut used_option_counts,
                    &mut used_option_tokens,
                    &mut excluded_by_used,
                );
                if found.takes_value() {
                    pending_option = Some(found);
                    pending_option_arg_index = 0;
                }
                continue;
            }

            // Combined POSIX short cluster (e.g. `-fv` or `-fm`).
            if is_short_cluster_candidate(arg)
                && let FigClusterExpansion::Expanded { pending } = expand_fig_short_cluster(
                    arg,
                    command,
                    &subcommand_chain,
                    &mut used_option_counts,
                    &mut used_option_tokens,
                    &mut excluded_by_used,
                )
            {
                pending_option = pending;
                pending_option_arg_index = 0;
                continue;
            }

            // Unknown option token starting with `-`.
            continue;
        }

        // 4. Subcommand descent (before positional arguments and before `--`).
        if !seen_double_dash
            && positional_index == 0
            && !active_subcommands.is_empty()
            && let Some(found_sub) = active_subcommands
                .iter()
                .find(|sub| sub.matches_token(arg, case_insensitive))
        {
            subcommand_chain.push(found_sub);
            active_options = &found_sub.options;
            active_args = &found_sub.args;
            active_subcommands = &found_sub.subcommands;
            positional_index = 0;
            continue;
        }

        // 5. Positional argument.
        if !active_subcommands.is_empty() {
            active_subcommands = &[];
        }
        positional_index += 1;
    }

    // Reconcile `--opt=val` or redirection target at cursor.
    match &parsed.active_kind {
        ActiveTokenKind::FlagValue { flag_token, .. } if !seen_double_dash => {
            if let Some(found) =
                find_option_in_scopes(flag_token, command, &subcommand_chain, case_insensitive)
                && found.takes_value()
            {
                pending_option = Some(found);
                pending_option_arg_index = 0;
            }
        }
        ActiveTokenKind::RedirTarget { .. } => {
            pending_option = None;
            pending_option_arg_index = 0;
        }
        _ => {}
    }

    ResolvedFigContext {
        command,
        subcommand_chain,
        active_options,
        active_args,
        active_subcommands,
        positional_index,
        used_option_counts,
        used_option_tokens,
        excluded_by_used,
        pending_option,
        pending_option_arg_index,
        after_double_dash: seen_double_dash || parsed.after_double_dash,
    }
}

fn find_option_in_scopes<'a>(
    token: &str,
    command: &'a FigCommandSpec,
    subcommand_chain: &[&'a FigSubcommandSpec],
    case_insensitive: bool,
) -> Option<&'a FigOptionSpec> {
    if let Some(leaf) = subcommand_chain.last()
        && let Some(opt) = leaf
            .options
            .iter()
            .find(|o| o.matches_token(token, case_insensitive))
    {
        return Some(opt);
    }
    for sub in subcommand_chain.iter().rev().skip(1) {
        if let Some(opt) = sub
            .options
            .iter()
            .find(|o| o.is_persistent && o.matches_token(token, case_insensitive))
        {
            return Some(opt);
        }
    }
    command.options.iter().find(|o| {
        (subcommand_chain.is_empty() || o.is_persistent) && o.matches_token(token, case_insensitive)
    })
}

fn find_short_char_in_scopes<'a>(
    ch: char,
    command: &'a FigCommandSpec,
    subcommand_chain: &[&'a FigSubcommandSpec],
) -> Option<&'a FigOptionSpec> {
    if let Some(leaf) = subcommand_chain.last()
        && let Some(opt) = leaf.options.iter().find(|o| o.matches_short_char(ch))
    {
        return Some(opt);
    }
    for sub in subcommand_chain.iter().rev().skip(1) {
        if let Some(opt) = sub
            .options
            .iter()
            .find(|o| o.is_persistent && o.matches_short_char(ch))
        {
            return Some(opt);
        }
    }
    command
        .options
        .iter()
        .find(|o| (subcommand_chain.is_empty() || o.is_persistent) && o.matches_short_char(ch))
}

fn record_used_option<'a>(
    opt: &'a FigOptionSpec,
    counts: &mut HashMap<&'a str, u32>,
    tokens: &mut HashSet<&'a str>,
    excluded_by_used: &mut HashSet<&'a str>,
) {
    for name in &opt.names {
        let entry = counts.entry(name.as_str()).or_insert(0);
        *entry = entry.saturating_add(1);
        tokens.insert(name.as_str());
    }
    for ex in &opt.exclusive_on {
        excluded_by_used.insert(ex.as_str());
    }
}

enum FigClusterExpansion<'a> {
    NotCluster,
    Expanded { pending: Option<&'a FigOptionSpec> },
}

/// Expands a POSIX short cluster (e.g. `-fv`) against known Fig single-char options.
fn expand_fig_short_cluster<'a>(
    token: &str,
    command: &'a FigCommandSpec,
    subcommand_chain: &[&'a FigSubcommandSpec],
    counts: &mut HashMap<&'a str, u32>,
    tokens: &mut HashSet<&'a str>,
    excluded_by_used: &mut HashSet<&'a str>,
) -> FigClusterExpansion<'a> {
    let chars: Vec<char> = token[1..].chars().collect();
    let Some(&first_ch) = chars.first() else {
        return FigClusterExpansion::NotCluster;
    };
    let Some(first) = find_short_char_in_scopes(first_ch, command, subcommand_chain) else {
        return FigClusterExpansion::NotCluster;
    };
    record_used_option(first, counts, tokens, excluded_by_used);
    if first.takes_value() {
        return FigClusterExpansion::Expanded { pending: None };
    }

    let last_idx = chars.len() - 1;
    for (idx, &ch) in chars.iter().enumerate().skip(1) {
        let Some(opt) = find_short_char_in_scopes(ch, command, subcommand_chain) else {
            break;
        };
        record_used_option(opt, counts, tokens, excluded_by_used);
        if opt.takes_value() {
            return FigClusterExpansion::Expanded {
                pending: (idx == last_idx).then_some(opt),
            };
        }
    }
    FigClusterExpansion::Expanded { pending: None }
}

fn format_fig_arg_placeholder(arg: &FigArgSpec, out: &mut String) {
    if arg.is_optional {
        out.push_str("[<");
        out.push_str(&arg.name);
        out.push('>');
        if arg.is_variadic {
            out.push_str("...");
        }
        out.push(']');
    } else {
        out.push('<');
        out.push_str(&arg.name);
        out.push('>');
        if arg.is_variadic {
            out.push_str("...");
        }
    }
}

// ---------------------------------------------------------------------------
// Completion Candidate Collectors
// ---------------------------------------------------------------------------

/// Input options for collecting Fig completions in command position.
pub struct FigCommandCollectParams<'a> {
    pub query: &'a str,
    pub env: &'a SessionEnvSnapshot,
    pub filter_by_environment: bool,
    pub manual_trigger: bool,
    pub prefix_only: bool,
    pub matcher: FuzzyMatcher,
}

/// Collects command-position completions from external Fig specs.
///
/// MUST be invoked AFTER native Rust specs and builtins so `seen` enforces the strict
/// precedence invariant (native Rust specs always win for the same command name).
pub fn collect_fig_command_completions<S: BuildHasher>(
    catalog: &LoadedFigCatalog,
    params: &FigCommandCollectParams<'_>,
    seen: &mut HashSet<String, S>,
    out: &mut Vec<CompletionItem>,
) {
    if catalog.specs.is_empty() {
        return;
    }
    let query = params.query;
    let query_lower = query.to_ascii_lowercase();
    let q_bytes = query_lower.as_bytes();
    let case_insensitive =
        params.env.os.is_case_insensitive_commands() || params.env.shell.is_windows_shell();

    for spec in catalog.all_specs() {
        if !params.manual_trigger && spec.name.eq_ignore_ascii_case(query) {
            continue;
        }
        if params.prefix_only && !starts_with_ci(&spec.name, query) {
            continue;
        }
        if params.filter_by_environment
            && params.env.has_probed_path
            && !params.env.is_command_available(&spec.name)
            && !spec
                .aliases
                .iter()
                .any(|a| params.env.is_command_available(a))
        {
            continue;
        }
        let Some(raw_score) = params.matcher.score_fast(q_bytes, query, &spec.name) else {
            continue;
        };
        let dedup_key = if case_insensitive {
            spec.name.to_ascii_lowercase()
        } else {
            spec.name.clone()
        };
        // Native Rust specs & builtins already claimed their keys in `seen`.
        if !seen.insert(dedup_key) {
            continue;
        }

        let prefix_bonus = if starts_with_ci(&spec.name, query) {
            20
        } else {
            0
        };
        let chains_next = !spec.subcommands.is_empty()
            || !spec.args.is_empty()
            || spec.options.iter().any(|o| o.is_required);

        out.push(
            CompletionItem::new(&spec.name, &spec.name, CompletionKind::Command)
                .with_description(&spec.description)
                .with_score(TIER_FIG_COMMAND_SPEC + scale_fuzzy_score(raw_score) + prefix_bonus)
                .with_source_tag("Fig")
                .with_append_space(true)
                .with_chains_next(chains_next),
        );
    }
}

/// Parameters for collecting Fig subcommands.
pub struct FigSubcommandCollectParams<'a> {
    pub query: &'a str,
    pub base_tier: i32,
    pub manual_trigger: bool,
    pub matcher: FuzzyMatcher,
}

/// Collects subcommands from a Fig slice, deduplicating against `seen` and any optional
/// native subcommand skip set (so native subcommands are NEVER overridden).
pub fn collect_fig_subcommands<S1: BuildHasher, S2: BuildHasher>(
    subcommands: &[FigSubcommandSpec],
    params: &FigSubcommandCollectParams<'_>,
    native_skip: Option<&HashSet<String, S1>>,
    seen: &mut HashSet<String, S2>,
    out: &mut Vec<CompletionItem>,
) {
    if subcommands.is_empty() {
        return;
    }
    let query = params.query;
    let query_lower = query.to_ascii_lowercase();
    let q_bytes = query_lower.as_bytes();
    let prefix_only = !params.manual_trigger
        && ((!query.is_empty() && query.chars().count() <= 2)
            || subcommands.iter().any(|s| {
                s.name.eq_ignore_ascii_case(query)
                    || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(query))
            }));

    for (order_idx, sub) in subcommands.iter().enumerate() {
        if sub.hidden {
            continue;
        }
        if !params.manual_trigger && sub.name.eq_ignore_ascii_case(query) {
            continue;
        }
        if prefix_only && !starts_with_ci(&sub.name, query) {
            continue;
        }
        if let Some(skip) = native_skip
            && (skip.contains(&sub.name.to_ascii_lowercase())
                || sub
                    .aliases
                    .iter()
                    .any(|a| skip.contains(&a.to_ascii_lowercase())))
        {
            continue;
        }
        let Some(raw_score) = params.matcher.score_fast(q_bytes, query, &sub.name) else {
            continue;
        };
        if !seen.insert(format!("sub:{}", sub.name)) {
            continue;
        }
        let order_bonus = if query.is_empty() {
            usize_to_i32_sat(subcommands.len().saturating_sub(order_idx).min(32))
        } else {
            0
        };
        let chains_next = !sub.subcommands.is_empty()
            || !sub.args.is_empty()
            || sub.options.iter().any(|o| o.is_required);

        out.push(
            CompletionItem::new(&sub.name, &sub.name, CompletionKind::Subcommand)
                .with_description(&sub.description)
                .with_score(
                    params.base_tier
                        + scale_fuzzy_score(raw_score)
                        + order_bonus
                        + priority_bonus(sub.priority),
                )
                .with_source_tag("Fig")
                .with_append_space(true)
                .with_chains_next(chains_next),
        );
    }
}

/// Parameters for collecting Fig options/flags.
pub struct FigOptionCollectParams<'a> {
    pub query: &'a str,
    pub base_tier: i32,
    pub manual_trigger: bool,
    pub proactive_only: bool,
    pub matcher: FuzzyMatcher,
}

/// Collects non-excluded options from `resolved`, respecting `isRequired`, `isRepeatable`,
/// `exclusiveOn`, `dependsOn`, and an optional set of native option tokens to skip.
pub fn collect_fig_options<'a, S1: BuildHasher, S2: BuildHasher>(
    resolved: &ResolvedFigContext<'a>,
    params: &FigOptionCollectParams<'_>,
    native_flag_tokens: Option<&HashSet<String, S1>>,
    seen: &mut HashSet<String, S2>,
    out: &mut Vec<CompletionItem>,
) -> Option<&'a FigOptionSpec> {
    let options = resolved.all_applicable_options();
    if options.is_empty() {
        return None;
    }

    let query = params.query;
    let query_lower = query.to_ascii_lowercase();
    let q_bytes = query_lower.as_bytes();
    let mut exact_value_opt: Option<&'a FigOptionSpec> = None;

    let exact_exists = !params.manual_trigger
        && !query.is_empty()
        && options.iter().any(|o| o.matches_token(query, false));

    for (order_idx, opt) in options.iter().enumerate() {
        if resolved.is_option_excluded(opt) {
            continue;
        }
        if params.proactive_only && !opt.is_required && opt.priority.unwrap_or(50) < 60 {
            continue;
        }
        // Strict precedence: skip any Fig option whose short or long form collides with a native flag.
        if let Some(native_tokens) = native_flag_tokens
            && opt
                .names
                .iter()
                .any(|n| native_tokens.contains(&n.to_ascii_lowercase()))
        {
            continue;
        }

        let is_exact = !query.is_empty() && opt.matches_token(query, false);
        if is_exact && opt.takes_value() {
            exact_value_opt = Some(opt);
        }
        if !params.manual_trigger && is_exact && !opt.takes_value() {
            continue;
        }
        if exact_exists && !is_exact && !opt.names.iter().any(|n| starts_with_ci(n, query)) {
            continue;
        }

        let best_score = if query.is_empty() {
            Some(0)
        } else {
            opt.names
                .iter()
                .filter_map(|n| params.matcher.score_fast(q_bytes, query, n))
                .max()
        };
        let Some(raw_score) = best_score else {
            continue;
        };

        let label = match (opt.short.as_deref(), opt.long.as_deref()) {
            (Some(s), Some(l)) => format!("{l}, {s}"),
            (None, Some(l)) => l.to_string(),
            (Some(s), None) => s.to_string(),
            (None, None) => {
                let first = opt.primary_token();
                if first.is_empty() {
                    continue;
                }
                first.to_string()
            }
        };
        if !seen.insert(format!("flag:{label}")) {
            continue;
        }

        let base_insert = if query.starts_with('-')
            && !query.starts_with("--")
            && let Some(s) = opt.short.as_deref()
            && starts_with_ci(s, query)
        {
            s.to_string()
        } else {
            opt.primary_token().to_string()
        };

        let (insert_text, append_space) = if let Some(sep) = opt.requires_separator.as_deref() {
            (format!("{base_insert}{sep}"), false)
        } else {
            (base_insert, true)
        };

        let detail = opt.args.first().map(|a| format!("<{}>", a.name));
        let req_bonus = if opt.is_required { 22 } else { 0 };
        let order_bonus = if query.is_empty() {
            usize_to_i32_sat(options.len().saturating_sub(order_idx).min(16))
        } else {
            0
        };

        let mut item = CompletionItem::new(label, insert_text, CompletionKind::Flag)
            .with_optional_detail(detail)
            .with_description(&opt.description)
            .with_score(
                params.base_tier
                    + req_bonus
                    + order_bonus
                    + priority_bonus(opt.priority)
                    + scale_fuzzy_score(raw_score),
            )
            .with_source_tag("Fig")
            .with_append_space(append_space)
            .with_common(opt.is_required)
            .with_chains_next(opt.takes_value());
        if let Some(aliases) = opt.format_aliases() {
            item = item.with_flag_aliases(aliases);
        }
        out.push(item);
    }

    exact_value_opt
}

/// Parameters for collecting static `args.suggestions` from a Fig arg.
pub struct FigSuggestionCollectParams<'a> {
    pub query: &'a str,
    pub dialect: ShellDialect,
    pub quote_state: QuoteState,
    pub replace_start_byte: Option<usize>,
    pub matcher: FuzzyMatcher,
}

/// Collects static argument value suggestions from a [`FigArgSpec`].
pub fn collect_fig_arg_suggestions<S: BuildHasher>(
    suggestions: &[FigSuggestion],
    params: &FigSuggestionCollectParams<'_>,
    seen: &mut HashSet<String, S>,
    out: &mut Vec<CompletionItem>,
) {
    if suggestions.is_empty() {
        return;
    }
    let query = params.query;
    let query_lower = query.to_ascii_lowercase();
    let q_bytes = query_lower.as_bytes();

    for (order_idx, sug) in suggestions.iter().enumerate() {
        let Some(raw_score) = params.matcher.score_fast(q_bytes, query, &sug.name) else {
            continue;
        };
        if !seen.insert(format!("val:{}", sug.name)) {
            continue;
        }
        let order_bonus = if query.is_empty() {
            usize_to_i32_sat(suggestions.len().saturating_sub(order_idx).min(24))
        } else {
            0
        };
        let raw_insert = sug.insert_value.as_deref().unwrap_or(&sug.name);
        let append_space = !raw_insert.ends_with('=');
        let insert_text = if params.quote_state == QuoteState::None {
            raw_insert.to_string()
        } else {
            escape_for_shell(raw_insert, params.dialect, params.quote_state, false)
        };
        let mut item = CompletionItem::new(&sug.name, insert_text, CompletionKind::ArgValue)
            .with_description(&sug.description)
            .with_score(
                TIER_FIG_SUGGESTION_VALUE
                    + scale_fuzzy_score(raw_score)
                    + order_bonus
                    + priority_bonus(sug.priority),
            )
            .with_source_tag("Fig")
            .with_append_space(append_space)
            .with_replace_start_byte(params.replace_start_byte)
            .with_chains_next(false);
        if let Some(icon) = sug.icon.as_deref()
            && !icon.is_empty()
            && icon.chars().count() <= 8
        {
            item = item.with_detail(icon);
        }
        out.push(item);
    }
}

/// Builds a lowercase lookup set of all subcommand names & aliases already defined by a native
/// [`ResolvedCommandContext`] so Fig augmentation NEVER overrides native subcommands.
#[must_use]
pub fn native_subcommand_skip_set(native: &ResolvedCommandContext<'_>) -> HashSet<String> {
    let mut skip = HashSet::with_capacity(native.active_subcommands.len() * 2);
    for sub in native.active_subcommands {
        skip.insert(sub.name.to_ascii_lowercase());
        for alias in sub.aliases {
            skip.insert(alias.to_ascii_lowercase());
        }
    }
    skip
}

/// Builds a lowercase lookup set of all short & long flag tokens already defined by a native
/// [`ResolvedCommandContext`] so Fig augmentation NEVER overrides native flags.
#[must_use]
pub fn native_flag_skip_set(native: &ResolvedCommandContext<'_>) -> HashSet<String> {
    let flags = native.all_applicable_flags();
    let mut skip = HashSet::with_capacity(flags.len() * 2);
    for flag in flags {
        if let Some(s) = flag.short {
            skip.insert(s.to_ascii_lowercase());
        }
        if let Some(l) = flag.long {
            skip.insert(l.to_ascii_lowercase());
        }
    }
    skip
}

/// Returns `true` when the native command did NOT descend into a subcommand yet a matching Fig
/// spec DID descend into a Fig-only subcommand (e.g. a third-party `git` plugin subcommand not
/// present in native `git` specs).
#[must_use]
pub fn fig_descended_into_missing_subcommand(
    native: &ResolvedCommandContext<'_>,
    fig: &ResolvedFigContext<'_>,
) -> bool {
    fig.subcommand_chain.len() > native.subcommand_chain.len()
        && native.subcommand_chain.is_empty()
        && !native.command.subcommands.iter().any(|s| {
            fig.subcommand_chain.first().is_some_and(|fs| {
                s.name.eq_ignore_ascii_case(&fs.name)
                    || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(&fs.name))
            })
        })
}

/// Optional filesystem path completion follow-up requested by [`evaluate_fig_context`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigPathRequest {
    pub query: String,
    pub expect_path: bool,
    pub dirs_only: bool,
    pub replace_start_byte: Option<usize>,
}

/// Pure evaluation plan returned by [`evaluate_fig_context`] for `engine.rs` to finalize.
#[derive(Clone, Debug)]
pub struct FigEvalPlan {
    pub highlight_query: String,
    pub signature: Option<CommandSignature>,
    pub keep_signature_when_empty: bool,
    pub path_request: Option<FigPathRequest>,
    pub history_limit: Option<usize>,
}

/// Inputs for [`evaluate_fig_context`].
pub struct FigEvalContextParams<'a> {
    pub parsed: &'a ParsedCommandLine,
    pub dialect: ShellDialect,
    pub explicit_path: bool,
    pub manual_trigger: bool,
    pub show_parameter_hints: bool,
    pub context_label: Option<String>,
    pub limit: usize,
    pub max_secondary_history: usize,
    pub matcher: FuzzyMatcher,
}

/// Evaluates Cases A (pending option value), B (active option), and C (subcommand / positional
/// arg / proactive options) against a [`ResolvedFigContext`] without coupling to engine internals.
pub fn evaluate_fig_context<S: BuildHasher>(
    fig: &ResolvedFigContext<'_>,
    params: &FigEvalContextParams<'_>,
    seen: &mut HashSet<String, S>,
    items: &mut Vec<CompletionItem>,
) -> FigEvalPlan {
    let parsed = params.parsed;
    let token_query = parsed.token_unquoted.as_str();
    let mut highlight_query = token_query.to_string();
    let mut keep_signature_when_empty = false;
    let mut signature = params
        .show_parameter_hints
        .then(|| fig.build_signature(params.context_label.clone()));

    // Case A: Filling a value-taking Fig option (`--output `, `--format=js`, `-f `).
    if fig.pending_option.is_some()
        && let Some(arg_spec) = fig.active_arg_spec()
    {
        let (val_query, val_replace_start) = match &parsed.active_kind {
            ActiveTokenKind::FlagValue {
                value_prefix,
                value_start_byte,
                ..
            } => (value_prefix.as_str(), Some(*value_start_byte)),
            _ => (token_query, Some(parsed.replace_start_byte)),
        };
        highlight_query = val_query.to_string();

        if arg_spec.is_freeform() {
            return FigEvalPlan {
                highlight_query,
                signature,
                keep_signature_when_empty: true,
                path_request: None,
                history_limit: None,
            };
        }

        collect_fig_arg_suggestions(
            &arg_spec.suggestions,
            &FigSuggestionCollectParams {
                query: val_query,
                dialect: params.dialect,
                quote_state: parsed.quote_state,
                replace_start_byte: val_replace_start,
                matcher: params.matcher,
            },
            seen,
            items,
        );
        if arg_spec.wants_help() {
            collect_fig_subcommands::<std::hash::RandomState, _>(
                &fig.command.subcommands,
                &FigSubcommandCollectParams {
                    query: val_query,
                    base_tier: TIER_FIG_SUBCOMMAND,
                    manual_trigger: params.manual_trigger,
                    matcher: params.matcher,
                },
                None,
                seen,
                items,
            );
        }
        let path_request = arg_spec.expects_path().then(|| FigPathRequest {
            query: val_query.to_string(),
            expect_path: true,
            dirs_only: arg_spec.dirs_only(),
            replace_start_byte: val_replace_start,
        });
        let history_limit = arg_spec.wants_history().then_some(params.limit);
        return FigEvalPlan {
            highlight_query,
            signature,
            keep_signature_when_empty: items.is_empty(),
            path_request,
            history_limit,
        };
    }

    // Case B: Actively typing an option (`-...`).
    if parsed.is_flag_position() && !fig.after_double_dash {
        let exact_value_opt = collect_fig_options::<std::hash::RandomState, _>(
            fig,
            &FigOptionCollectParams {
                query: token_query,
                base_tier: TIER_FIG_ACTIVE_FLAG,
                manual_trigger: params.manual_trigger,
                proactive_only: false,
                matcher: params.matcher,
            },
            None,
            seen,
            items,
        );
        if let Some(opt) = exact_value_opt
            && params.show_parameter_hints
            && let Some(arg) = opt.args.first()
            && let Some(ref mut sig) = signature
        {
            sig.active_param = Some(ActiveParamHint {
                name: arg.name.clone(),
                description: if arg.description.is_empty() {
                    opt.description.clone()
                } else {
                    arg.description.clone()
                },
                required: !arg.is_optional,
                flag_label: Some(
                    opt.format_aliases()
                        .unwrap_or_else(|| opt.primary_token().to_string()),
                ),
            });
            keep_signature_when_empty = true;
        }
        let history_limit = items.is_empty().then_some(params.limit);
        return FigEvalPlan {
            highlight_query,
            signature,
            keep_signature_when_empty,
            path_request: None,
            history_limit,
        };
    }

    // Case C: Open quote early path handling.
    if !params.manual_trigger && parsed.in_open_quote {
        let path_request = (fig.expects_path() || params.explicit_path).then(|| FigPathRequest {
            query: token_query.to_string(),
            expect_path: fig.expects_path(),
            dirs_only: fig.dirs_only(),
            replace_start_byte: None,
        });
        return FigEvalPlan {
            highlight_query,
            signature,
            keep_signature_when_empty: false,
            path_request,
            history_limit: None,
        };
    }

    // Case C: Subcommands, positional args, paths, proactive options, and secondary history.
    if !fig.after_double_dash && !fig.active_subcommands.is_empty() {
        collect_fig_subcommands::<std::hash::RandomState, _>(
            fig.active_subcommands,
            &FigSubcommandCollectParams {
                query: token_query,
                base_tier: TIER_FIG_SUBCOMMAND,
                manual_trigger: params.manual_trigger,
                matcher: params.matcher,
            },
            None,
            seen,
            items,
        );
    }

    let mut path_request: Option<FigPathRequest> = None;
    let mut wants_history_arg = false;

    if let Some(arg_spec) = fig.active_arg_spec() {
        wants_history_arg = arg_spec.wants_history();
        if arg_spec.is_freeform() {
            if params.explicit_path {
                path_request = Some(FigPathRequest {
                    query: token_query.to_string(),
                    expect_path: false,
                    dirs_only: false,
                    replace_start_byte: None,
                });
            }
            if parsed.trailing_space && !arg_spec.is_optional {
                keep_signature_when_empty = true;
            }
        } else {
            collect_fig_arg_suggestions(
                &arg_spec.suggestions,
                &FigSuggestionCollectParams {
                    query: token_query,
                    dialect: params.dialect,
                    quote_state: parsed.quote_state,
                    replace_start_byte: None,
                    matcher: params.matcher,
                },
                seen,
                items,
            );
            if arg_spec.expects_path() {
                path_request = Some(FigPathRequest {
                    query: token_query.to_string(),
                    expect_path: true,
                    dirs_only: arg_spec.dirs_only(),
                    replace_start_byte: None,
                });
            }
            if arg_spec.wants_help() {
                collect_fig_subcommands::<std::hash::RandomState, _>(
                    &fig.command.subcommands,
                    &FigSubcommandCollectParams {
                        query: token_query,
                        base_tier: TIER_FIG_SUBCOMMAND,
                        manual_trigger: params.manual_trigger,
                        matcher: params.matcher,
                    },
                    None,
                    seen,
                    items,
                );
            }
        }
    } else if params.explicit_path {
        path_request = Some(FigPathRequest {
            query: token_query.to_string(),
            expect_path: false,
            dirs_only: false,
            replace_start_byte: None,
        });
    }

    if params.explicit_path && path_request.is_none() {
        path_request = Some(FigPathRequest {
            query: token_query.to_string(),
            expect_path: false,
            dirs_only: false,
            replace_start_byte: None,
        });
    }

    if !fig.after_double_dash
        && fig.active_subcommands.is_empty()
        && (parsed.trailing_space || params.manual_trigger)
    {
        let proactive_only = !params.manual_trigger;
        let base_tier = if proactive_only {
            TIER_FIG_PROACTIVE_FLAG
        } else {
            TIER_FIG_MANUAL_FLAG
        };
        let _ = collect_fig_options::<std::hash::RandomState, _>(
            fig,
            &FigOptionCollectParams {
                query: if parsed.trailing_space {
                    ""
                } else {
                    token_query
                },
                base_tier,
                manual_trigger: params.manual_trigger,
                proactive_only,
                matcher: params.matcher,
            },
            None,
            seen,
            items,
        );
    }

    let history_limit = Some(if items.is_empty() || wants_history_arg {
        params.limit
    } else {
        params.max_secondary_history
    });

    FigEvalPlan {
        highlight_query,
        signature,
        keep_signature_when_empty,
        path_request,
        history_limit,
    }
}
