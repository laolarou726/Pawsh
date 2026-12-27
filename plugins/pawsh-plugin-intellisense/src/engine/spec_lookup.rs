//! Command/subcommand/flag spec resolution, Fish hints, and dynamic/env collectors.

use super::CompletionRequest;
use super::IntelliSenseEngine;
use super::paths_history::extract_env_var_name;
use super::paths_history::permissive_env_for_spec;
use super::ranking::TIER_ACTIVE_FLAG;
use super::ranking::TIER_COMMAND_SPEC;
use super::ranking::TIER_LIVE_VALUE;
use super::ranking::TIER_PATH_EXECUTABLE;
use super::ranking::TIER_SUBCOMMAND;
use super::ranking::scale_fuzzy_score;
use super::ranking::starts_with_ci;
use crate::config::IntelliSenseConfig;
use crate::env::is_command_compatible_with_env;
use crate::fig_specs::FigCommandCollectParams;
use crate::fig_specs::collect_fig_command_completions;
use crate::parser::EnvVarStyle;
use crate::parser::ParsedCommandLine;
use crate::parser::QuoteState;
use crate::parser::escape_for_shell;
use crate::paths::complete_env_vars;
use crate::specs::ResolvedCommandContext;
use crate::specs::all_specs;
use crate::specs::lookup_spec;
use crate::specs::resolve_command_context;
use crate::specs::specs_for_env;
use crate::types::CommandSpec;
use crate::types::CompletionItem;
use crate::types::CompletionKind;
use crate::types::DynamicProviderKind;
use crate::types::EnumValue;
use crate::types::FlagSpec;
use crate::types::SessionEnvSnapshot;
use crate::types::ShellDialect;
use crate::types::SubcommandSpec;
use crate::types::ValueSource;
use pawsh_core::usize_to_i32_sat;
use std::collections::HashSet;

impl IntelliSenseEngine {
    // -----------------------------------------------------------------------
    // Internal Collectors
    // -----------------------------------------------------------------------

    pub(super) fn resolve_spec(
        parsed: &ParsedCommandLine,
        env: &SessionEnvSnapshot,
        config: &IntelliSenseConfig,
    ) -> Option<ResolvedCommandContext<'static>> {
        if !config.enable_specs {
            return None;
        }
        if config.filter_by_environment {
            resolve_command_context(parsed, env)
        } else {
            // Unfiltered fallback: resolve against current env first, else synthesize a permissive
            // snapshot so disabled env-filtering still provides specs for any catalog command.
            resolve_command_context(parsed, env).or_else(|| {
                let cmd_name = parsed.command_name.as_deref()?;
                let matched = all_specs().iter().find(|s| s.matches_token(cmd_name))?;
                let synthetic = permissive_env_for_spec(matched, env);
                resolve_command_context(parsed, &synthetic)
            })
        }
    }

    pub(super) fn collect_command_position(
        &self,
        query: &str,
        env: &SessionEnvSnapshot,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let case_insensitive =
            env.os.is_case_insensitive_commands() || env.shell.is_windows_shell();

        let exact_known = !manual_trigger
            && (env.is_builtin(query)
                || (config.enable_specs && lookup_spec(query, env).is_some())
                || (env.has_probed_path && env.is_command_available(query)));
        let prefix_only = !manual_trigger && (query.chars().count() <= 2 || exact_known);

        // 1. Platform- and PATH-filtered CLI specs & builtins (Tier 520).
        if config.enable_specs {
            let specs_iter: Vec<&'static CommandSpec> = if config.filter_by_environment {
                specs_for_env(env).collect()
            } else {
                all_specs().iter().collect()
            };

            for spec in specs_iter {
                if !manual_trigger && spec.name.eq_ignore_ascii_case(query) {
                    continue;
                }
                if prefix_only && !starts_with_ci(spec.name, query) {
                    continue;
                }
                let Some(raw_score) = self.matcher.score_fast(q_bytes, query, spec.name) else {
                    continue;
                };
                let dedup_key = if case_insensitive {
                    spec.name.to_ascii_lowercase()
                } else {
                    spec.name.to_string()
                };
                if !seen.insert(dedup_key) {
                    continue;
                }
                let kind = if spec.is_builtin {
                    CompletionKind::Builtin
                } else {
                    CompletionKind::Command
                };
                let prefix_bonus = if starts_with_ci(spec.name, query) {
                    20
                } else {
                    0
                };
                let chains_next = !spec.subcommands.is_empty()
                    || !spec.args.is_empty()
                    || spec.flags.iter().any(|f| f.common);
                out.push(
                    CompletionItem::new(spec.name, spec.name, kind)
                        .with_description(spec.description)
                        .with_score(TIER_COMMAND_SPEC + scale_fuzzy_score(raw_score) + prefix_bonus)
                        .with_source_tag(if spec.is_builtin { "Builtin" } else { "Spec" })
                        .with_append_space(true)
                        .with_chains_next(chains_next),
                );
            }
        }

        // 2. Shell builtins not already emitted from specs (Tier 515).
        for &builtin in env.builtins {
            if !manual_trigger && builtin.eq_ignore_ascii_case(query) {
                continue;
            }
            if prefix_only && !starts_with_ci(builtin, query) {
                continue;
            }
            let Some(raw_score) = self.matcher.score_fast(q_bytes, query, builtin) else {
                continue;
            };
            let dedup_key = if case_insensitive {
                builtin.to_ascii_lowercase()
            } else {
                builtin.to_string()
            };
            if !seen.insert(dedup_key) {
                continue;
            }
            out.push(
                CompletionItem::new(builtin, builtin, CompletionKind::Builtin)
                    .with_description("Shell builtin")
                    .with_score(TIER_COMMAND_SPEC - 5 + scale_fuzzy_score(raw_score))
                    .with_source_tag("Builtin")
                    .with_append_space(true)
                    .with_chains_next(false),
            );
        }

        // 2b. External Fig/withfig JSON specs (Tier 500 — strictly behind native specs & builtins).
        if config.enable_specs && config.enable_fig_specs {
            let catalog = self.fig_specs.catalog();
            collect_fig_command_completions(
                &catalog,
                &FigCommandCollectParams {
                    query,
                    env,
                    filter_by_environment: config.filter_by_environment,
                    manual_trigger,
                    prefix_only,
                    matcher: self.matcher,
                },
                seen,
                out,
            );
        }

        // 3. Installed `$PATH` executables not covered by static specs (Tier 440).
        if config.enable_live_context {
            for exec in env.executables.iter() {
                let name = exec.name.as_ref();
                if !manual_trigger && name.eq_ignore_ascii_case(query) {
                    continue;
                }
                if prefix_only && !starts_with_ci(name, query) {
                    continue;
                }
                if config.filter_by_environment && !is_command_compatible_with_env(name, env) {
                    continue;
                }
                let Some(raw_score) = self.matcher.score_fast(q_bytes, query, name) else {
                    continue;
                };
                let dedup_key = if case_insensitive {
                    name.to_ascii_lowercase()
                } else {
                    name.to_string()
                };
                if !seen.insert(dedup_key) {
                    continue;
                }
                let desc = exec.full_path.as_deref().unwrap_or("Installed executable");
                out.push(
                    CompletionItem::new(name, name, CompletionKind::Command)
                        .with_description(desc)
                        .with_score(TIER_PATH_EXECUTABLE + scale_fuzzy_score(raw_score))
                        .with_source_tag("PATH")
                        .with_append_space(true)
                        .with_chains_next(false),
                );
            }
        }
    }

    pub(super) fn collect_subcommands(
        &self,
        subcommands: &[SubcommandSpec],
        query: &str,
        manual_trigger: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let prefix_only = !manual_trigger
            && ((!query.is_empty() && query.chars().count() <= 2)
                || subcommands.iter().any(|s| {
                    s.name.eq_ignore_ascii_case(query)
                        || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(query))
                }));

        for (order_idx, sub) in subcommands.iter().enumerate() {
            if !manual_trigger && sub.name.eq_ignore_ascii_case(query) {
                continue;
            }
            if prefix_only && !starts_with_ci(sub.name, query) {
                continue;
            }
            let Some(raw_score) = self.matcher.score_fast(q_bytes, query, sub.name) else {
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
                || sub.flags.iter().any(|f| f.common);
            out.push(
                CompletionItem::new(sub.name, sub.name, CompletionKind::Subcommand)
                    .with_description(sub.description)
                    .with_score(TIER_SUBCOMMAND + scale_fuzzy_score(raw_score) + order_bonus)
                    .with_source_tag("Spec")
                    .with_append_space(true)
                    .with_chains_next(chains_next),
            );
        }
    }

    /// Collects non-excluded spec flags; returns any exact-matched value-taking flag so the caller
    /// can enrich the signature strip with its active parameter hint.
    #[allow(
        clippy::too_many_arguments,
        reason = "internal flag collector threads resolved context, scoring knobs, and mutable dedup/output buffers"
    )]
    pub(super) fn collect_spec_flags<'a>(
        &self,
        resolved: &ResolvedCommandContext<'a>,
        query: &str,
        base_tier: i32,
        manual_trigger: bool,
        common_only: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> Option<&'a FlagSpec> {
        let flags = resolved.all_applicable_flags();
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let mut exact_value_flag: Option<&'a FlagSpec> = None;

        let exact_exists = !manual_trigger
            && !query.is_empty()
            && flags
                .iter()
                .any(|f| f.short == Some(query) || f.long == Some(query));

        for (order_idx, flag) in flags.iter().enumerate() {
            if common_only && !flag.common {
                continue;
            }
            if resolved.is_flag_excluded(flag) {
                continue;
            }

            let is_exact =
                !query.is_empty() && (flag.short == Some(query) || flag.long == Some(query));
            if is_exact && flag.takes_value() {
                exact_value_flag = Some(flag);
            }
            if !manual_trigger && is_exact && !flag.takes_value() {
                continue;
            }
            if exact_exists
                && !is_exact
                && !flag.long.is_some_and(|l| starts_with_ci(l, query))
                && !flag.short.is_some_and(|s| starts_with_ci(s, query))
            {
                continue;
            }

            let best_score = if query.is_empty() {
                Some(0)
            } else {
                let s_long = flag
                    .long
                    .and_then(|l| self.matcher.score_fast(q_bytes, query, l));
                let s_short = flag
                    .short
                    .and_then(|s| self.matcher.score_fast(q_bytes, query, s));
                match (s_long, s_short) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (Some(a), None) | (None, Some(a)) => Some(a),
                    (None, None) => None,
                }
            };
            let Some(raw_score) = best_score else {
                continue;
            };

            let label = match (flag.short, flag.long) {
                (Some(s), Some(l)) => format!("{l}, {s}"),
                (None, Some(l)) => l.to_string(),
                (Some(s), None) => s.to_string(),
                (None, None) => continue,
            };
            if !seen.insert(format!("flag:{label}")) {
                continue;
            }

            let insert_text = if query.starts_with('-')
                && !query.starts_with("--")
                && let Some(s) = flag.short
                && starts_with_ci(s, query)
            {
                s.to_string()
            } else {
                flag.primary_token().to_string()
            };

            let detail = flag.value.as_ref().map(|arg| format!("<{}>", arg.name));
            let common_bonus = if flag.common { 20 } else { 0 };
            let order_bonus = if query.is_empty() {
                usize_to_i32_sat(flags.len().saturating_sub(order_idx).min(16))
            } else {
                0
            };

            let mut item = CompletionItem::new(label, insert_text, CompletionKind::Flag)
                .with_optional_detail(detail)
                .with_description(flag.description)
                .with_score(base_tier + common_bonus + order_bonus + scale_fuzzy_score(raw_score))
                .with_source_tag("Spec")
                .with_append_space(true)
                .with_common(flag.common)
                .with_chains_next(flag.takes_value());
            if let Some(aliases) = ResolvedCommandContext::format_flag_aliases(flag) {
                item = item.with_flag_aliases(aliases);
            }
            out.push(item);
        }

        exact_value_flag
    }

    pub(super) fn collect_external_fish_flags(
        &self,
        cmd_name: &str,
        query: &str,
        manual_trigger: bool,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let hints = self.dynamic.lock().lookup_external_flags(cmd_name);
        if hints.is_empty() {
            return;
        }
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();

        for hint in hints.iter() {
            let short = hint.short.as_deref();
            let long = hint.long.as_deref();
            if !manual_trigger && (short == Some(query) || long == Some(query)) {
                continue;
            }
            let score = match (
                long.and_then(|l| self.matcher.score_fast(q_bytes, query, l)),
                short.and_then(|s| self.matcher.score_fast(q_bytes, query, s)),
            ) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            };
            let Some(raw_score) = score else {
                continue;
            };
            let label = match (short, long) {
                (Some(s), Some(l)) => format!("{l}, {s}"),
                (None, Some(l)) => l.to_string(),
                (Some(s), None) => s.to_string(),
                (None, None) => continue,
            };
            if !seen.insert(format!("flag:{label}")) {
                continue;
            }
            let insert_text = if query.starts_with('-')
                && !query.starts_with("--")
                && let Some(s) = short
                && starts_with_ci(s, query)
            {
                s.to_string()
            } else {
                long.or(short).unwrap_or("").to_string()
            };
            let mut item = CompletionItem::new(label, insert_text, CompletionKind::Flag)
                .with_description(&hint.description)
                .with_score(TIER_ACTIVE_FLAG - 20 + scale_fuzzy_score(raw_score))
                .with_source_tag("fish")
                .with_append_space(true)
                .with_chains_next(hint.takes_value);
            if let (Some(s), Some(l)) = (short, long) {
                item = item.with_flag_aliases(format!("{s}, {l}"));
            }
            out.push(item);
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal value-source dispatcher passes request context, slice range, limit, and mutable buffers"
    )]
    pub(super) fn collect_value_source(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        source: ValueSource,
        query: &str,
        replace_start_byte: Option<usize>,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> bool {
        match source {
            ValueSource::Freeform => false,
            ValueSource::Enum(values) => {
                self.collect_enum_values(
                    values,
                    query,
                    req.env.shell,
                    parsed.quote_state,
                    replace_start_byte,
                    seen,
                    out,
                );
                false
            }
            ValueSource::Path {
                dirs_only,
                extensions,
            } => self.collect_paths_for_env(
                req,
                parsed,
                query,
                true,
                dirs_only,
                extensions,
                replace_start_byte,
                limit,
                seen,
                out,
            ),
            ValueSource::Dynamic(kind) => {
                if !req.config.enable_live_context {
                    return false;
                }
                self.collect_dynamic_provider(
                    req,
                    parsed,
                    kind,
                    query,
                    replace_start_byte,
                    seen,
                    out,
                )
            }
            ValueSource::AnyOf(sources) => {
                let mut any_loading = false;
                for &sub_src in sources {
                    any_loading |= self.collect_value_source(
                        req,
                        parsed,
                        sub_src,
                        query,
                        replace_start_byte,
                        limit,
                        seen,
                        out,
                    );
                }
                any_loading
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal enum value collector passes dialect, quote state, replace offset, and mutable buffers"
    )]
    pub(super) fn collect_enum_values(
        &self,
        values: &[EnumValue],
        query: &str,
        dialect: ShellDialect,
        quote_state: QuoteState,
        replace_start_byte: Option<usize>,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();

        for (order_idx, ev) in values.iter().enumerate() {
            let Some(raw_score) = self.matcher.score_fast(q_bytes, query, ev.value) else {
                continue;
            };
            if !seen.insert(format!("val:{}", ev.value)) {
                continue;
            }
            let order_bonus = if query.is_empty() {
                usize_to_i32_sat(values.len().saturating_sub(order_idx).min(24))
            } else {
                0
            };
            let append_space = !ev.value.ends_with('=');
            let insert_text = if quote_state == QuoteState::None {
                ev.value.to_string()
            } else {
                escape_for_shell(ev.value, dialect, quote_state, false)
            };
            out.push(
                CompletionItem::new(ev.value, insert_text, CompletionKind::ArgValue)
                    .with_description(ev.description)
                    .with_score(TIER_LIVE_VALUE + scale_fuzzy_score(raw_score) + order_bonus)
                    .with_source_tag("Spec")
                    .with_append_space(append_space)
                    .with_replace_start_byte(replace_start_byte)
                    .with_chains_next(false),
            );
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal dynamic provider collector threads request, parsed state, provider kind, and output buffers"
    )]
    pub(super) fn collect_dynamic_provider(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        kind: DynamicProviderKind,
        query: &str,
        replace_start_byte: Option<usize>,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> bool {
        let query_lower = query.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let is_local_fs = req.env.is_local && !req.env.is_remote_or_wsl;

        // Remote SSH Git branch/tag probe via `RemoteCommandRunner`.
        if !is_local_fs
            && matches!(
                kind,
                DynamicProviderKind::GitBranches
                    | DynamicProviderKind::GitTags
                    | DynamicProviderKind::GitRefs
            )
            && let Some(sid) = req.session_id
        {
            let (refs, loading) = self.remote.lookup_remote_git_refs(
                sid,
                req.cwd,
                req.allow_remote_bg_fetch,
                req.bg_ready_notify,
            );
            for (idx, r) in refs.iter().enumerate() {
                let wanted = match kind {
                    DynamicProviderKind::GitBranches => !r.is_tag,
                    DynamicProviderKind::GitTags => r.is_tag,
                    DynamicProviderKind::GitRefs => true,
                    _ => false,
                };
                if !wanted {
                    continue;
                }
                let Some(raw_score) = self.matcher.score_fast(q_bytes, query, &r.name) else {
                    continue;
                };
                if !seen.insert(format!("git:{}", r.name)) {
                    continue;
                }
                let primary_bonus = if r.is_head { 20 } else { 0 };
                let order_bonus = if query.is_empty() {
                    usize_to_i32_sat(refs.len().saturating_sub(idx).min(16))
                } else {
                    0
                };
                let desc = if r.is_tag {
                    "Remote git tag"
                } else if r.is_head {
                    "Current remote branch"
                } else {
                    "Remote git branch"
                };
                let mut item = CompletionItem::new(&r.name, &r.name, CompletionKind::GitRef)
                    .with_description(desc)
                    .with_score(
                        TIER_LIVE_VALUE
                            + primary_bonus
                            + order_bonus
                            + scale_fuzzy_score(raw_score),
                    )
                    .with_source_tag("SSH • git")
                    .with_append_space(true)
                    .with_replace_start_byte(replace_start_byte)
                    .with_common(r.is_head);
                if r.is_head {
                    item = item.with_detail("HEAD");
                }
                out.push(item);
            }
            return loading;
        }

        let dyn_res = self.dynamic.lock().query(
            kind,
            req.cwd,
            req.env,
            req.allow_sync_fs || req.allow_fast_sync_fallback,
            req.bg_ready_notify,
        );

        for (idx, cand) in dyn_res.candidates.iter().enumerate() {
            let Some(raw_score) = self.matcher.score_fast(q_bytes, query, &cand.label) else {
                continue;
            };
            let insert_text = if cand.kind.is_path() || parsed.quote_state != QuoteState::None {
                escape_for_shell(
                    &cand.insert_text,
                    req.env.shell,
                    parsed.quote_state,
                    cand.kind == CompletionKind::Directory,
                )
            } else {
                cand.insert_text.clone()
            };
            let dedup_key = if cand.kind.is_path() {
                format!("path:{insert_text}")
            } else {
                format!("dyn:{:?}:{insert_text}", cand.kind)
            };
            if !seen.insert(dedup_key) {
                continue;
            }
            let primary_bonus = if cand.is_primary { 20 } else { 0 };
            let order_bonus = if query.is_empty() {
                usize_to_i32_sat(dyn_res.candidates.len().saturating_sub(idx).min(16))
            } else {
                0
            };
            let score =
                TIER_LIVE_VALUE + primary_bonus + order_bonus + scale_fuzzy_score(raw_score);
            let mut item = cand
                .clone()
                .into_completion_item(score)
                .with_replace_start_byte(replace_start_byte);
            item.insert_text = insert_text;
            out.push(item);
        }

        dyn_res.loading
    }

    pub(super) fn collect_env_var_completions(
        &self,
        env: &SessionEnvSnapshot,
        style: EnvVarStyle,
        prefix: &str,
        sigil_start_byte: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        let candidates = complete_env_vars(env, style);
        let prefix_lower = prefix.to_ascii_lowercase();
        let p_bytes = prefix_lower.as_bytes();

        for (idx, cand) in candidates.into_iter().enumerate() {
            let raw_name = extract_env_var_name(&cand.label, style);
            let Some(raw_score) = self.matcher.score_fast(p_bytes, prefix, raw_name) else {
                continue;
            };
            if !seen.insert(format!("env:{}", cand.insert_text)) {
                continue;
            }
            let order_bonus = if prefix.is_empty() {
                16i32.saturating_sub(usize_to_i32_sat(idx.min(16)))
            } else {
                0
            };
            let score = TIER_LIVE_VALUE + order_bonus + scale_fuzzy_score(raw_score);
            out.push(
                cand.into_completion_item(score)
                    .with_replace_start_byte(Some(sigil_start_byte))
                    .with_append_space(false),
            );
        }
    }
}
