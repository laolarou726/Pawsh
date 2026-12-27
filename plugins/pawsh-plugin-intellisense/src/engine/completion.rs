//! Primary completion evaluation pipeline, Fig spec integration, and result finalization.

use super::CompletionRequest;
use super::IntelliSenseEngine;
use super::paths_history::format_context_label;
use super::paths_history::kind_tiebreak_rank;
use super::ranking::MAX_SECONDARY_HISTORY_ITEMS;
use super::ranking::TIER_ACTIVE_FLAG;
use super::ranking::TIER_MANUAL_FLAG;
use super::ranking::TIER_PROACTIVE_FLAG;
use super::ranking::collect_flag_match_indices;
use super::ranking::collect_history_match_indices;
use super::ranking::starts_with_ci;
use crate::config::IntelliSenseConfig;
use crate::fig_specs::FigEvalContextParams;
use crate::fig_specs::FigOptionCollectParams;
use crate::fig_specs::FigSubcommandCollectParams;
use crate::fig_specs::ResolvedFigContext;
use crate::fig_specs::TIER_FIG_AUGMENT_FLAG;
use crate::fig_specs::TIER_FIG_AUGMENT_SUBCOMMAND;
use crate::fig_specs::collect_fig_options;
use crate::fig_specs::collect_fig_subcommands;
use crate::fig_specs::evaluate_fig_context;
use crate::fig_specs::fig_descended_into_missing_subcommand;
use crate::fig_specs::native_flag_skip_set;
use crate::fig_specs::native_subcommand_skip_set;
use crate::fig_specs::resolve_fig_command_context;
use crate::parser::ActiveTokenKind;
use crate::parser::ParsedCommandLine;
use crate::parser::parse_command_line;
use crate::paths::PathProvider;
use crate::remote::should_suggest_remote_paths_in_context;
use crate::specs::ResolvedCommandContext;
use crate::types::ActiveParamHint;
use crate::types::CommandSignature;
use crate::types::CompletionItem;
use crate::types::CompletionKind;
use crate::types::CompletionResult;
use crate::types::SessionEnvSnapshot;
use pawsh_core::SessionId;
use std::collections::HashSet;
use std::sync::Arc;

impl IntelliSenseEngine {
    #[allow(
        clippy::too_many_arguments,
        reason = "public ergonomic interactive completion wrapper unpacking CompletionRequest fields for GPUI callers"
    )]
    pub fn complete_interactive_v2(
        &self,
        line_before_cursor: &str,
        session_id: Option<SessionId>,
        cwd: Option<&str>,
        env: &SessionEnvSnapshot,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
        bg_ready_notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> CompletionResult {
        self.complete_result(&CompletionRequest {
            line_before_cursor,
            session_id,
            cwd,
            transport_id: None,
            env,
            config,
            manual_trigger,
            allow_sync_fs: false,
            allow_fast_sync_fallback: true,
            allow_remote_bg_fetch: true,
            bg_ready_notify,
        })
    }

    /// Synchronous deterministic v2 completion entry point (ideal for unit tests & benchmarks).
    pub fn complete_sync_v2(
        &self,
        line_before_cursor: &str,
        session_id: Option<SessionId>,
        cwd: Option<&str>,
        env: &SessionEnvSnapshot,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
    ) -> CompletionResult {
        self.complete_result(&CompletionRequest {
            line_before_cursor,
            session_id,
            cwd,
            transport_id: None,
            env,
            config,
            manual_trigger,
            allow_sync_fs: true,
            allow_fast_sync_fallback: true,
            allow_remote_bg_fetch: false,
            bg_ready_notify: None,
        })
    }

    /// Convenience helper returning ranked items for a local session using the registry's default
    /// local environment snapshot.
    pub fn complete(
        &self,
        line_before_cursor: &str,
        cwd: Option<&str>,
        config: &IntelliSenseConfig,
        manual_trigger: bool,
    ) -> Vec<CompletionItem> {
        let env = self
            .env
            .snapshot_for_session(None, true, false, "local", None);
        self.complete_sync_v2(line_before_cursor, None, cwd, &env, config, manual_trigger)
            .items
    }

    /// Primary unified completion pipeline returning ranked items, command signature / active
    /// parameter hint, and background loading status.
    pub fn complete_result(&self, req: &CompletionRequest<'_>) -> CompletionResult {
        let config = req.config;
        if !config.enabled || req.line_before_cursor.trim().is_empty() {
            return CompletionResult::default();
        }
        if !req.manual_trigger && !config.auto_trigger {
            return CompletionResult::default();
        }

        let env = req.env;
        let parsed = parse_command_line(req.line_before_cursor, env.shell);
        if parsed.is_comment {
            return CompletionResult::default();
        }
        if !req.manual_trigger && parsed.command_name.is_none() && parsed.token_unquoted.is_empty()
        {
            return CompletionResult::default();
        }
        if !req.manual_trigger && parsed.command_name.is_none() && parsed.token_unquoted == "/" {
            return CompletionResult::default();
        }

        let limit = config.max_visible_items.clamp(
            IntelliSenseConfig::MIN_VISIBLE_ITEMS,
            IntelliSenseConfig::MAX_VISIBLE_ITEMS,
        );
        let is_local_fs = env.is_local && !env.is_remote_or_wsl;
        let token_query = parsed.token_unquoted.as_str();
        let explicit_path = if is_local_fs {
            PathProvider::should_suggest_paths_in_context(
                token_query,
                false,
                parsed.after_double_dash,
            )
        } else {
            should_suggest_remote_paths_in_context(token_query, false, parsed.after_double_dash)
        };

        // Enforce `min_prefix_chars` strictly on the first command token (never block
        // subcommands/flags/args after space, env vars, redirections, or explicit paths).
        if !req.manual_trigger
            && matches!(parsed.active_kind, ActiveTokenKind::Command)
            && !parsed.trailing_space
            && !explicit_path
            && token_query.chars().count() < config.min_prefix_chars
        {
            return CompletionResult::default();
        }

        let mut items: Vec<CompletionItem> = Vec::with_capacity(limit * 4);
        let mut seen: HashSet<String> = HashSet::with_capacity(limit * 4);
        let mut loading = false;
        let mut signature: Option<CommandSignature> = None;
        let mut highlight_query = token_query.to_string();
        let fig_catalog =
            (config.enable_specs && config.enable_fig_specs).then(|| self.fig_specs.catalog());

        // Dispatch special structural tokens first (`EnvVar`, `RedirTarget`).
        match &parsed.active_kind {
            ActiveTokenKind::EnvVar {
                sigil_start_byte,
                style,
                prefix,
            } => {
                if config.enable_live_context {
                    self.collect_env_var_completions(
                        env,
                        *style,
                        prefix,
                        *sigil_start_byte,
                        &mut seen,
                        &mut items,
                    );
                    highlight_query.clone_from(prefix);
                }
                if config.show_parameter_hints {
                    if let Some(resolved) = Self::resolve_spec(&parsed, env, config) {
                        signature = Some(resolved.build_signature(format_context_label(
                            req.cwd,
                            env,
                            req.transport_id,
                            resolved.expects_path(),
                        )));
                    } else if let Some(ref cat) = fig_catalog
                        && let Some(fig_res) = resolve_fig_command_context(cat, &parsed, env)
                    {
                        signature = Some(fig_res.build_signature(format_context_label(
                            req.cwd,
                            env,
                            req.transport_id,
                            fig_res.expects_path(),
                        )));
                    }
                }
                return self.finalize_result(
                    &parsed,
                    &highlight_query,
                    limit,
                    items,
                    signature,
                    loading,
                    false,
                    config.show_parameter_hints,
                );
            }
            ActiveTokenKind::RedirTarget {
                path_prefix,
                path_start_byte,
                ..
            } => {
                if config.enable_live_context {
                    loading |= self.collect_paths_for_env(
                        req,
                        &parsed,
                        path_prefix,
                        true,
                        false,
                        &[],
                        Some(*path_start_byte),
                        limit,
                        &mut seen,
                        &mut items,
                    );
                    highlight_query.clone_from(path_prefix);
                }
                return self.finalize_result(
                    &parsed,
                    &highlight_query,
                    limit,
                    items,
                    None,
                    loading,
                    false,
                    config.show_parameter_hints,
                );
            }
            _ => {}
        }

        // Command position vs argument/subcommand/flag position.
        if parsed.command_name.is_none() {
            if !req.manual_trigger && parsed.in_open_quote {
                if explicit_path {
                    loading |= self.collect_paths_for_env(
                        req,
                        &parsed,
                        token_query,
                        false,
                        false,
                        &[],
                        None,
                        limit,
                        &mut seen,
                        &mut items,
                    );
                }
            } else {
                if !explicit_path {
                    self.collect_command_position(
                        token_query,
                        env,
                        config,
                        req.manual_trigger,
                        &mut seen,
                        &mut items,
                    );
                }
                if explicit_path {
                    loading |= self.collect_paths_for_env(
                        req,
                        &parsed,
                        token_query,
                        false,
                        false,
                        &[],
                        None,
                        limit,
                        &mut seen,
                        &mut items,
                    );
                }
                let seg_query = parsed.segment_raw.trim_start();
                if req.manual_trigger || seg_query.chars().count() >= 2 {
                    let hist_limit = if items.is_empty() {
                        limit
                    } else {
                        MAX_SECONDARY_HISTORY_ITEMS
                    };
                    self.collect_scoped_history(req, seg_query, hist_limit, &mut seen, &mut items);
                }
            }
            return self.finalize_result(
                &parsed,
                &highlight_query,
                limit,
                items,
                None,
                loading,
                false,
                config.show_parameter_hints,
            );
        }

        // Past the command token: resolve native Rust spec FIRST (strict precedence invariant),
        // then fall back to / augment with external Fig JSON specs without ever overriding native entries.
        let cmd_name = parsed.command_name.as_deref().unwrap_or("");
        let resolved = Self::resolve_spec(&parsed, env, config);
        let fig_resolved = fig_catalog
            .as_deref()
            .and_then(|cat| resolve_fig_command_context(cat, &parsed, env));

        if let Some(ref fig_ctx) = fig_resolved {
            let use_fig_primary = match resolved.as_ref() {
                None => true,
                Some(native_ctx) => fig_descended_into_missing_subcommand(native_ctx, fig_ctx),
            };
            if use_fig_primary {
                return self.complete_with_fig_context(req, &parsed, fig_ctx, explicit_path, limit);
            }
        }

        let mut keep_signature_when_empty = false;

        if config.show_parameter_hints
            && let Some(ref r) = resolved
        {
            let ctx_label = format_context_label(req.cwd, env, req.transport_id, r.expects_path());
            signature = Some(r.build_signature(ctx_label));
        }

        // Case A: Filling a value-taking flag (`-o `, `--output=ya`, `-xzf `, `git commit -m `, `git checkout -b `).
        if let Some(ref r) = resolved
            && let Some(pending_flag) = r.pending_flag
            && let Some(arg_spec) = pending_flag.value.as_ref()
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

            if arg_spec.source.is_freeform() {
                // Freeform flag value (e.g. `git commit -m `, `git checkout -b `):
                // emit a clean 1-line Parameter Hint Pill with ZERO path/history noise!
                keep_signature_when_empty = true;
                return self.finalize_result(
                    &parsed,
                    &highlight_query,
                    limit,
                    Vec::new(),
                    signature,
                    false,
                    keep_signature_when_empty,
                    config.show_parameter_hints,
                );
            }

            loading |= self.collect_value_source(
                req,
                &parsed,
                arg_spec.source,
                val_query,
                val_replace_start,
                limit,
                &mut seen,
                &mut items,
            );
            keep_signature_when_empty = items.is_empty();
            return self.finalize_result(
                &parsed,
                &highlight_query,
                limit,
                items,
                signature,
                loading,
                keep_signature_when_empty,
                config.show_parameter_hints,
            );
        }

        // Case B: Actively typing a flag (`-...`, Windows `/...` matching spec, `dig +...`).
        let is_spec_non_dash_flag = resolved.as_ref().is_some_and(|r| {
            !r.after_double_dash
                && !token_query.is_empty()
                && (token_query.starts_with('/') || token_query.starts_with('+'))
                && r.all_applicable_flags().iter().any(|f| {
                    f.short.is_some_and(|s| starts_with_ci(s, token_query))
                        || f.long.is_some_and(|l| starts_with_ci(l, token_query))
                })
        });
        let in_flag_slot =
            (parsed.is_flag_position() && !parsed.after_double_dash) || is_spec_non_dash_flag;

        if in_flag_slot {
            if let Some(ref r) = resolved {
                let exact_value_flag = self.collect_spec_flags(
                    r,
                    token_query,
                    TIER_ACTIVE_FLAG,
                    req.manual_trigger,
                    false,
                    &mut seen,
                    &mut items,
                );
                // If user typed an exact short value flag (`git commit -m`), surface its parameter
                // hint in the signature strip as well!
                if let Some(flag) = exact_value_flag
                    && config.show_parameter_hints
                    && let Some(arg) = flag.value.as_ref()
                    && let Some(ref mut sig) = signature
                {
                    sig.active_param = Some(ActiveParamHint {
                        name: arg.name.to_string(),
                        description: if arg.description.is_empty() {
                            flag.description.to_string()
                        } else {
                            arg.description.to_string()
                        },
                        required: arg.required,
                        flag_label: Some(
                            ResolvedCommandContext::format_flag_aliases(flag)
                                .unwrap_or_else(|| flag.primary_token().to_string()),
                        ),
                    });
                    keep_signature_when_empty = true;
                }
                if let Some(ref fig_ctx) = fig_resolved
                    && fig_ctx.subcommand_chain.len() == r.subcommand_chain.len()
                {
                    let native_flags = native_flag_skip_set(r);
                    let _ = collect_fig_options(
                        fig_ctx,
                        &FigOptionCollectParams {
                            query: token_query,
                            base_tier: TIER_FIG_AUGMENT_FLAG,
                            manual_trigger: req.manual_trigger,
                            proactive_only: false,
                            matcher: self.matcher,
                        },
                        Some(&native_flags),
                        &mut seen,
                        &mut items,
                    );
                }
            } else if config.enable_live_context && is_local_fs {
                // Unknown local command without static spec: try read-only Fish completion flags!
                // Never consult local host Fish completions for remote SSH / WSL sessions.
                self.collect_external_fish_flags(
                    cmd_name,
                    token_query,
                    req.manual_trigger,
                    &mut seen,
                    &mut items,
                );
            }

            // History fallback in flag slot ONLY when no spec/external flags matched.
            if items.is_empty() {
                self.collect_scoped_history(
                    req,
                    parsed.segment_raw.trim_start(),
                    limit,
                    &mut seen,
                    &mut items,
                );
            }
            return self.finalize_result(
                &parsed,
                &highlight_query,
                limit,
                items,
                signature,
                loading,
                keep_signature_when_empty,
                config.show_parameter_hints,
            );
        }

        // Case C: Subcommand, positional argument, trailing space, or after `--`.
        if !req.manual_trigger && parsed.in_open_quote {
            let expect_path = resolved
                .as_ref()
                .is_some_and(ResolvedCommandContext::expects_path);
            let dirs_only = resolved
                .as_ref()
                .is_some_and(ResolvedCommandContext::dirs_only);
            if expect_path || explicit_path {
                loading |= self.collect_paths_for_env(
                    req,
                    &parsed,
                    token_query,
                    expect_path,
                    dirs_only,
                    &[],
                    None,
                    limit,
                    &mut seen,
                    &mut items,
                );
            }
            return self.finalize_result(
                &parsed,
                &highlight_query,
                limit,
                items,
                signature,
                loading,
                false,
                config.show_parameter_hints,
            );
        }

        let mut allow_history = true;
        if let Some(ref r) = resolved {
            // 1. Subcommands (Tier 600; missing Fig subcommands augment at Tier 575 without overriding).
            if !r.after_double_dash && !r.active_subcommands.is_empty() {
                self.collect_subcommands(
                    r.active_subcommands,
                    token_query,
                    req.manual_trigger,
                    &mut seen,
                    &mut items,
                );
                if let Some(ref fig_ctx) = fig_resolved
                    && fig_ctx.subcommand_chain.len() == r.subcommand_chain.len()
                    && !fig_ctx.active_subcommands.is_empty()
                {
                    let native_subs = native_subcommand_skip_set(r);
                    collect_fig_subcommands(
                        fig_ctx.active_subcommands,
                        &FigSubcommandCollectParams {
                            query: token_query,
                            base_tier: TIER_FIG_AUGMENT_SUBCOMMAND,
                            manual_trigger: req.manual_trigger,
                            matcher: self.matcher,
                        },
                        Some(&native_subs),
                        &mut seen,
                        &mut items,
                    );
                }
            }

            // 2. Active positional `ArgSpec` (Tier 540..580).
            if let Some(arg_spec) = r.active_arg_spec() {
                if arg_spec.source.is_freeform() {
                    if explicit_path {
                        loading |= self.collect_paths_for_env(
                            req,
                            &parsed,
                            token_query,
                            false,
                            false,
                            &[],
                            None,
                            limit,
                            &mut seen,
                            &mut items,
                        );
                    }
                    // Show signature pill on trailing space when a command has a named required
                    // positional parameter and no selectable completions were found.
                    if parsed.trailing_space && arg_spec.required {
                        keep_signature_when_empty = true;
                    }
                } else {
                    loading |= self.collect_value_source(
                        req,
                        &parsed,
                        arg_spec.source,
                        token_query,
                        None,
                        limit,
                        &mut seen,
                        &mut items,
                    );
                }
            } else if explicit_path {
                loading |= self.collect_paths_for_env(
                    req,
                    &parsed,
                    token_query,
                    false,
                    false,
                    &[],
                    None,
                    limit,
                    &mut seen,
                    &mut items,
                );
            }

            // If user typed an explicit path prefix (e.g. `./foo`) even when `ArgSpec` wasn't a path:
            if explicit_path && !r.expects_path() {
                loading |= self.collect_paths_for_env(
                    req,
                    &parsed,
                    token_query,
                    false,
                    false,
                    &[],
                    None,
                    limit,
                    &mut seen,
                    &mut items,
                );
            }

            // 3. Proactive common flags after trailing space (Tier 460), or full flags on manual trigger.
            let should_show_proactive_flags = !r.after_double_dash
                && r.active_subcommands.is_empty()
                && (parsed.trailing_space || req.manual_trigger);
            if should_show_proactive_flags {
                let common_only = !req.manual_trigger;
                let base_tier = if common_only {
                    TIER_PROACTIVE_FLAG
                } else {
                    TIER_MANUAL_FLAG
                };
                let _ = self.collect_spec_flags(
                    r,
                    if parsed.trailing_space {
                        ""
                    } else {
                        token_query
                    },
                    base_tier,
                    req.manual_trigger,
                    common_only,
                    &mut seen,
                    &mut items,
                );
            }

            // Do not pollute explicit path or exact-matched freeform commands with unrelated noise.
            if r.active_arg_spec().is_some_and(|a| a.source.is_freeform())
                && !parsed.trailing_space
                && items.is_empty()
                && !req.manual_trigger
                && token_query.len() < 2
            {
                allow_history = false;
            }
        } else if explicit_path || (req.manual_trigger && parsed.trailing_space) {
            loading |= self.collect_paths_for_env(
                req,
                &parsed,
                token_query,
                req.manual_trigger,
                false,
                &[],
                None,
                limit,
                &mut seen,
                &mut items,
            );
        }

        // 4. Secondary scoped history (Tier 200..360 — NEVER outranks live state!).
        if allow_history {
            let hist_limit = if items.is_empty() {
                limit
            } else {
                MAX_SECONDARY_HISTORY_ITEMS
            };
            self.collect_scoped_history(
                req,
                parsed.segment_raw.trim_start(),
                hist_limit,
                &mut seen,
                &mut items,
            );
        }

        self.finalize_result(
            &parsed,
            &highlight_query,
            limit,
            items,
            signature,
            loading,
            keep_signature_when_empty,
            config.show_parameter_hints,
        )
    }

    fn complete_with_fig_context(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        fig: &ResolvedFigContext<'_>,
        explicit_path: bool,
        limit: usize,
    ) -> CompletionResult {
        let mut seen: HashSet<String> = HashSet::with_capacity(limit * 4);
        let mut items: Vec<CompletionItem> = Vec::with_capacity(limit * 4);
        let context_label =
            format_context_label(req.cwd, req.env, req.transport_id, fig.expects_path());
        let plan = evaluate_fig_context(
            fig,
            &FigEvalContextParams {
                parsed,
                dialect: req.env.shell,
                explicit_path,
                manual_trigger: req.manual_trigger,
                show_parameter_hints: req.config.show_parameter_hints,
                context_label,
                limit,
                max_secondary_history: MAX_SECONDARY_HISTORY_ITEMS,
                matcher: self.matcher,
            },
            &mut seen,
            &mut items,
        );

        let mut loading = false;
        if let Some(pr) = plan.path_request {
            loading |= self.collect_paths_for_env(
                req,
                parsed,
                &pr.query,
                pr.expect_path,
                pr.dirs_only,
                &[],
                pr.replace_start_byte,
                limit,
                &mut seen,
                &mut items,
            );
        }
        if let Some(hist_limit) = plan.history_limit {
            self.collect_scoped_history(
                req,
                parsed.segment_raw.trim_start(),
                hist_limit,
                &mut seen,
                &mut items,
            );
        }
        let keep_sig =
            plan.keep_signature_when_empty || (items.is_empty() && fig.pending_option.is_some());
        self.finalize_result(
            parsed,
            &plan.highlight_query,
            limit,
            items,
            plan.signature,
            loading,
            keep_sig,
            req.config.show_parameter_hints,
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal finalizer combines ranking, match-index highlighting, and signature visibility options"
    )]
    pub(super) fn finalize_result(
        &self,
        parsed: &ParsedCommandLine,
        highlight_query: &str,
        limit: usize,
        mut items: Vec<CompletionItem>,
        signature: Option<CommandSignature>,
        loading: bool,
        keep_signature_when_empty: bool,
        show_parameter_hints: bool,
    ) -> CompletionResult {
        let cmp = |a: &CompletionItem, b: &CompletionItem| {
            b.score
                .cmp(&a.score)
                .then_with(|| kind_tiebreak_rank(a.kind).cmp(&kind_tiebreak_rank(b.kind)))
                .then_with(|| a.label.len().cmp(&b.label.len()))
                .then_with(|| a.label.cmp(&b.label))
        };
        if items.len() > limit {
            items.select_nth_unstable_by(limit, cmp);
            items.truncate(limit);
        }
        items.sort_unstable_by(cmp);

        let seg_query = parsed.segment_raw.trim_start();
        for item in &mut items {
            if item.replace_segment {
                collect_history_match_indices(seg_query, &item.label, &mut item.match_indices);
            } else if item.kind == CompletionKind::Flag {
                collect_flag_match_indices(
                    self.matcher,
                    highlight_query,
                    &item.label,
                    &mut item.match_indices,
                );
            } else if item.kind.is_path() {
                let base_q = highlight_query
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(highlight_query);
                self.matcher
                    .collect_match_indices(base_q, &item.label, &mut item.match_indices);
            } else {
                self.matcher.collect_match_indices(
                    highlight_query,
                    &item.label,
                    &mut item.match_indices,
                );
            }
        }

        let final_signature = if !show_parameter_hints {
            None
        } else if !items.is_empty() || keep_signature_when_empty {
            signature
        } else {
            None
        };

        CompletionResult {
            items,
            signature: final_signature,
            loading,
        }
    }
}
