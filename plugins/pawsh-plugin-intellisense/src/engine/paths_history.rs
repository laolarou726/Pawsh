//! Local/remote path completion, scoped history collection, and acceptance/formatting utilities.

use super::CompletionRequest;
use super::IntelliSenseEngine;
use super::ranking::HISTORY_MAX_TOTAL_SCORE;
use super::ranking::PreParsedHistoryQuery;
use super::ranking::TIER_DIRECTORY;
use super::ranking::TIER_FILE;
use super::ranking::TIER_HISTORY_BASE;
use super::ranking::history_meta_bonus;
use super::ranking::partial_top_k;
use super::ranking::scale_fuzzy_score;
use super::ranking::scale_history_match;
use super::ranking::score_history_indexed;
use crate::history::HistoryStore;
use crate::history::is_history_entry_compatible;
use crate::parser::EnvVarStyle;
use crate::parser::ParsedCommandLine;
use crate::parser::compute_item_replacement_bytes;
use crate::parser::escape_for_shell;
use crate::parser::parse_command_line;
use crate::paths::PathCompleteOptions;
use crate::paths::PathProvider;
use crate::remote::should_suggest_remote_paths_in_context;
use crate::types::CommandSpec;
use crate::types::CompletionItem;
use crate::types::CompletionKind;
use crate::types::LinuxDistro;
use crate::types::ProbeState;
use crate::types::SessionEnvSnapshot;
use crate::types::ShellDialect;
use crate::types::TargetOs;
use memchr::memmem;
use pawsh_core::SessionId;
use pawsh_core::usize_to_i32_sat;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

impl IntelliSenseEngine {
    #[allow(
        clippy::too_many_arguments,
        reason = "internal path router forwards local/remote path filters, replace range, limit, and output buffers"
    )]
    pub(super) fn collect_paths_for_env(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        token: &str,
        expect_path: bool,
        dirs_only: bool,
        extensions: &[&str],
        replace_start_byte: Option<usize>,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> bool {
        let is_local_fs = req.env.is_local && !req.env.is_remote_or_wsl;
        if is_local_fs {
            if !req.config.enable_paths
                || !PathProvider::should_suggest_paths_in_context(
                    token,
                    expect_path,
                    parsed.after_double_dash,
                )
            {
                return false;
            }
            return self.collect_local_paths_v2(
                req,
                parsed,
                token,
                dirs_only,
                extensions,
                replace_start_byte,
                limit,
                seen,
                out,
            );
        }

        // Remote SSH / WSL session: NEVER consult local `PathProvider`.
        if !req.config.enable_remote_paths {
            return false;
        }
        let Some(sid) = req.session_id else {
            return false;
        };
        if !should_suggest_remote_paths_in_context(token, expect_path, parsed.after_double_dash) {
            return false;
        }
        self.collect_remote_paths_v2(
            req,
            parsed,
            sid,
            token,
            dirs_only,
            extensions,
            replace_start_byte,
            limit,
            seen,
            out,
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal local path collector passes filter flags, replace range, limit, and mutable output buffers"
    )]
    pub(super) fn collect_local_paths_v2(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        token: &str,
        dirs_only: bool,
        extensions: &[&str],
        replace_start_byte: Option<usize>,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> bool {
        let opts = PathCompleteOptions {
            dirs_only,
            extensions,
            dialect: req.env.shell,
            quote_state: parsed.quote_state,
            allow_sync_fs: req.allow_sync_fs,
            allow_fast_sync_fallback: req.allow_fast_sync_fallback,
            include_dot_navigation: true,
        };
        let Some(res) =
            self.paths
                .lock()
                .complete_paths_v2(token, req.cwd, &opts, req.bg_ready_notify)
        else {
            return false;
        };

        let query_lower = res.query_segment.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let mut scored: Vec<(i32, usize)> = Vec::with_capacity(res.items.len());

        for (idx, item) in res.items.iter().enumerate() {
            let stem = item.label.trim_end_matches(['/', '\\']);
            let is_dot_nav = stem == "." || stem == "..";
            let raw_score = if is_dot_nav && (token == "." || token == "..") {
                360
            } else if let Some(s) = self.matcher.score_fast(q_bytes, &res.query_segment, stem) {
                s
            } else {
                continue;
            };
            let is_dir = item.kind == CompletionKind::Directory;
            let base = if is_dir {
                TIER_DIRECTORY + if dirs_only { 20 } else { 0 }
            } else {
                TIER_FILE
            };
            let order_bonus = if res.query_segment.is_empty() {
                usize_to_i32_sat(res.items.len().saturating_sub(idx).min(32))
            } else {
                0
            };
            scored.push((base + scale_fuzzy_score(raw_score) + order_bonus, idx));
        }

        partial_top_k(&mut scored, limit.saturating_mul(2));
        for (score, idx) in scored {
            let mut item = res.items[idx].clone();
            if !req.manual_trigger && item.kind == CompletionKind::File && item.insert_text == token
            {
                continue;
            }
            if !seen.insert(format!("path:{}", item.insert_text)) {
                continue;
            }
            item.score = score;
            if let Some(start) = replace_start_byte {
                item.replace_start_byte = Some(start);
            }
            out.push(item);
        }

        res.loading
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal remote path collector passes session, filter flags, replace range, limit, and output buffers"
    )]
    pub(super) fn collect_remote_paths_v2(
        &self,
        req: &CompletionRequest<'_>,
        parsed: &ParsedCommandLine,
        session_id: SessionId,
        token: &str,
        dirs_only: bool,
        extensions: &[&str],
        replace_start_byte: Option<usize>,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) -> bool {
        let ttl = req.config.remote_path_ttl();
        let Some(lookup) = self.remote.lookup_dir_entries(
            session_id,
            token,
            req.cwd,
            ttl,
            req.allow_remote_bg_fetch,
            req.bg_ready_notify,
        ) else {
            return false;
        };

        let is_loading = self.remote.in_flight_dir(session_id).is_some();

        if (token == "." || token == "..")
            && (!lookup.entries.is_empty()
                || self.remote.has_connected_session(session_id)
                || self.remote.has_remote_exec(session_id))
            && seen.insert(format!("path:{token}/"))
        {
            let label = format!("{token}/");
            let insert_text = escape_for_shell(&label, req.env.shell, parsed.quote_state, true);
            out.push(
                CompletionItem::new(label, insert_text, CompletionKind::Directory)
                    .with_detail("SSH")
                    .with_description("Remote directory")
                    .with_score(TIER_DIRECTORY + 180)
                    .with_source_tag("SSH")
                    .with_append_space(false)
                    .with_replace_start_byte(replace_start_byte)
                    .with_chains_next(true),
            );
        }

        if lookup.entries.is_empty() {
            return is_loading;
        }

        let show_hidden = lookup.query_segment.starts_with('.');
        let query_lower = lookup.query_segment.to_ascii_lowercase();
        let q_bytes = query_lower.as_bytes();
        let mut scored: Vec<(i32, usize)> = Vec::with_capacity(lookup.entries.len());

        for (idx, entry) in lookup.entries.iter().enumerate() {
            if dirs_only && !entry.is_dir {
                continue;
            }
            if !show_hidden && entry.is_hidden {
                continue;
            }
            if !entry.is_dir
                && !extensions.is_empty()
                && !matches_extensions(&entry.name, extensions)
            {
                continue;
            }
            if let Some(raw_score) =
                self.matcher
                    .score_fast(q_bytes, &lookup.query_segment, &entry.name)
            {
                let base = if entry.is_dir {
                    TIER_DIRECTORY + if dirs_only { 20 } else { 0 }
                } else {
                    TIER_FILE
                };
                let order_bonus = if lookup.query_segment.is_empty() {
                    usize_to_i32_sat(lookup.entries.len().saturating_sub(idx).min(32))
                } else {
                    0
                };
                scored.push((base + scale_fuzzy_score(raw_score) + order_bonus, idx));
            }
        }
        partial_top_k(&mut scored, limit.saturating_mul(2));

        for (score, idx) in scored {
            let entry = &lookup.entries[idx];
            let display_name = if entry.is_dir {
                format!("{}/", entry.name)
            } else {
                entry.name.clone()
            };
            let raw_joined = format!("{}{}", lookup.display_prefix, display_name);
            let insert_text =
                escape_for_shell(&raw_joined, req.env.shell, parsed.quote_state, entry.is_dir);
            if !req.manual_trigger && !entry.is_dir && insert_text == token {
                continue;
            }
            if !seen.insert(format!("path:{insert_text}")) {
                continue;
            }
            let kind = if entry.is_dir {
                CompletionKind::Directory
            } else {
                CompletionKind::File
            };
            let description = if entry.is_dir {
                if entry.is_symlink {
                    "Remote symlink directory"
                } else {
                    "Remote directory"
                }
            } else if entry.is_symlink {
                "Remote symlink"
            } else {
                "Remote file"
            };
            out.push(
                CompletionItem::new(display_name, insert_text, kind)
                    .with_detail(if entry.is_symlink { "symlink" } else { "SSH" })
                    .with_description(description)
                    .with_score(score)
                    .with_source_tag("SSH")
                    .with_append_space(!entry.is_dir)
                    .with_replace_start_byte(replace_start_byte)
                    .with_chains_next(entry.is_dir),
            );
        }

        is_loading
    }

    /// Collects strictly scoped, environment-filtered secondary history (`200..=360`).
    ///
    /// **Zero SSH/WSL Local History Leak**: when `!env.is_local || env.is_remote_or_wsl`, NEVER
    /// consults the local [`HistoryStore`]! Only queries that session's isolated remote history.
    pub(super) fn collect_scoped_history(
        &self,
        req: &CompletionRequest<'_>,
        segment_query: &str,
        limit: usize,
        seen: &mut HashSet<String>,
        out: &mut Vec<CompletionItem>,
    ) {
        if segment_query.is_empty() || limit == 0 {
            return;
        }
        let Some(parsed_q) = PreParsedHistoryQuery::parse(segment_query) else {
            return;
        };

        let is_true_local = req.env.is_local && !req.env.is_remote_or_wsl;
        let strict_auto = !req.manual_trigger;
        let mut seen_normalized: HashSet<String> = HashSet::with_capacity(limit * 2);
        let mut prefix_bucket_counts: HashMap<String, usize> = HashMap::with_capacity(limit * 2);

        if is_true_local {
            if !req.config.enable_history {
                return;
            }
            let guard = self.history.read();
            collect_history_from_store(
                &guard,
                &parsed_q,
                limit,
                strict_auto,
                req.env,
                req.config.filter_by_environment,
                0,
                None,
                &mut seen_normalized,
                &mut prefix_bucket_counts,
                seen,
                out,
            );
        } else if req.config.enable_remote_history
            && let Some(sid) = req.session_id
        {
            if req.allow_remote_bg_fetch {
                self.remote
                    .ensure_remote_history_loading(sid, req.bg_ready_notify.cloned());
            }
            self.remote.with_session_history(sid, |remote_store| {
                collect_history_from_store(
                    remote_store,
                    &parsed_q,
                    limit,
                    strict_auto,
                    req.env,
                    req.config.filter_by_environment,
                    10,
                    Some("SSH"),
                    &mut seen_normalized,
                    &mut prefix_bucket_counts,
                    seen,
                    out,
                );
            });
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal history collector threads store, parsed query, env filter, remote tiebreak, and dedup maps"
)]
fn collect_history_from_store(
    store: &HistoryStore,
    parsed: &PreParsedHistoryQuery,
    limit: usize,
    strict_auto: bool,
    env: &SessionEnvSnapshot,
    filter_by_env: bool,
    remote_tiebreak: i32,
    detail_prefix: Option<&str>,
    seen_normalized: &mut HashSet<String>,
    prefix_bucket_counts: &mut HashMap<String, usize>,
    seen: &mut HashSet<String>,
    out: &mut Vec<CompletionItem>,
) {
    if store.is_empty() || limit == 0 {
        return;
    }

    let entries = store.entries();
    let latest_seq = store.latest_seq();
    let target_k = limit.saturating_mul(6).max(16);
    let mut scored: Vec<(i32, usize)> = Vec::with_capacity(target_k.min(256));

    let score_idx =
        |idx: usize, finder: Option<&memmem::Finder<'_>>, out_v: &mut Vec<(i32, usize)>| {
            let cand_lower = store.entry_lower(idx);
            let cmd_end = store.first_cmd_end(idx);
            if let Some(raw_match) =
                score_history_indexed(parsed, cand_lower, cmd_end, strict_auto, finder)
            {
                let entry = &entries[idx];
                if filter_by_env
                    && !is_history_entry_compatible(&entry.command, store.entry_dialect(idx), env)
                {
                    return;
                }
                let meta = history_meta_bonus(entry.frequency, entry.last_used_seq, latest_seq);
                let total =
                    (TIER_HISTORY_BASE + scale_history_match(raw_match) + meta + remote_tiebreak)
                        .min(HISTORY_MAX_TOTAL_SCORE);
                out_v.push((total, idx));
            }
        };

    if strict_auto {
        if parsed.has_ws || parsed.trailing_space {
            if let Some(bucket) = store.bucket_for_command(&parsed.lower_q_cmd) {
                for &idx in bucket {
                    score_idx(idx as usize, None, &mut scored);
                }
            }
        } else if let Some(first_b) = parsed.lower_trimmed.bytes().next() {
            let bucket = if first_b < 128 {
                store.bucket_for_first_byte(first_b)
            } else {
                store.non_ascii_indices()
            };
            for &idx in bucket {
                score_idx(idx as usize, None, &mut scored);
            }
        }
    } else if parsed.has_ws {
        if let Some(first_b) = parsed.lower_trimmed.bytes().next() {
            let bucket = if first_b < 128 {
                store.bucket_for_first_byte(first_b)
            } else {
                store.non_ascii_indices()
            };
            for &idx in bucket {
                score_idx(idx as usize, None, &mut scored);
            }
        }
    } else if parsed.char_count >= 3 {
        let finder = memmem::Finder::new(parsed.lower_trimmed.as_bytes());
        for idx in 0..entries.len() {
            score_idx(idx, Some(&finder), &mut scored);
        }
    } else if let Some(first_b) = parsed.lower_trimmed.bytes().next() {
        let bucket = if first_b < 128 {
            store.bucket_for_first_byte(first_b)
        } else {
            store.non_ascii_indices()
        };
        for &idx in bucket {
            score_idx(idx as usize, None, &mut scored);
        }
    }

    partial_top_k(&mut scored, target_k);
    let query_trimmed = parsed.raw_trimmed.as_str();
    let mut added = 0usize;

    for (score, idx) in scored {
        if added >= limit {
            break;
        }
        let entry = &entries[idx];
        if entry.command.trim() == query_trimmed {
            continue;
        }
        let normalized = entry
            .command
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !seen_normalized.insert(normalized) {
            continue;
        }
        let bucket: String = entry.command.chars().take(44).collect();
        let count = prefix_bucket_counts.entry(bucket).or_insert(0);
        if *count >= 2 {
            continue;
        }
        if !seen.insert(format!("hist:{}", entry.command)) {
            continue;
        }
        *count += 1;
        added += 1;

        let detail = match (detail_prefix, entry.frequency > 1) {
            (Some(pfx), true) => Some(format!("{pfx} ×{}", entry.frequency)),
            (Some(pfx), false) => Some(pfx.to_string()),
            (None, true) => Some(format!("×{}", entry.frequency)),
            (None, false) => None,
        };
        let source_tag = if detail_prefix.is_some() {
            "SSH • History"
        } else {
            "History"
        };
        out.push(
            CompletionItem::new(&entry.command, &entry.command, CompletionKind::History)
                .with_optional_detail(detail)
                .with_score(score)
                .with_source_tag(source_tag)
                .with_append_space(false)
                .with_replace_segment(true)
                .with_chains_next(false),
        );
    }
}

// ---------------------------------------------------------------------------
// Acceptance & Helper Utilities
// ---------------------------------------------------------------------------

/// Computes minimal terminal input bytes required to accept `item` against `line_before_cursor`
/// under `dialect`.
pub fn compute_replacement_bytes(
    line_before_cursor: &str,
    dialect: ShellDialect,
    item: &CompletionItem,
) -> Vec<u8> {
    let parsed = parse_command_line(line_before_cursor, dialect);
    compute_item_replacement_bytes(line_before_cursor, &parsed, item)
}

/// Returns `true` when accepting `item` should keep auto-trigger armed so the next completion
/// level (nested folders, subcommands, flag values, or argument values) opens seamlessly.
#[inline]
pub const fn should_chain_after_accept(item: &CompletionItem) -> bool {
    item.chains_next
}

#[inline]
pub(super) const fn kind_tiebreak_rank(kind: CompletionKind) -> u8 {
    match kind {
        CompletionKind::Subcommand => 0,
        CompletionKind::ArgValue => 1,
        CompletionKind::GitRef => 2,
        CompletionKind::Host => 3,
        CompletionKind::Target => 4,
        CompletionKind::EnvVar => 5,
        CompletionKind::Directory => 6,
        CompletionKind::File => 7,
        CompletionKind::Flag => 8,
        CompletionKind::Builtin => 9,
        CompletionKind::Command => 10,
        CompletionKind::History => 11,
    }
}

pub(super) fn matches_extensions(file_name: &str, extensions: &[&str]) -> bool {
    let lower = file_name.to_ascii_lowercase();
    extensions.iter().any(|ext| {
        let trimmed = ext.trim_start_matches('.');
        !trimmed.is_empty()
            && lower
                .strip_suffix(&trimmed.to_ascii_lowercase())
                .is_some_and(|stem| stem.ends_with('.'))
    })
}

pub(super) fn extract_env_var_name(label: &str, style: EnvVarStyle) -> &str {
    match style {
        EnvVarStyle::Dollar => label.strip_prefix('$').unwrap_or(label),
        EnvVarStyle::DollarBrace => label
            .strip_prefix("${")
            .unwrap_or(label)
            .strip_suffix('}')
            .unwrap_or(label),
        EnvVarStyle::PowerShellEnv => label
            .strip_prefix("$env:")
            .or_else(|| label.strip_prefix("$ENV:"))
            .unwrap_or(label),
        EnvVarStyle::CmdPercent => label
            .strip_prefix('%')
            .unwrap_or(label)
            .strip_suffix('%')
            .unwrap_or(label),
    }
}

pub(super) fn remote_transport_badge(
    transport_id: Option<&str>,
    env: &SessionEnvSnapshot,
) -> &'static str {
    match transport_id.map(str::trim) {
        Some("ssh") => "SSH",
        Some("docker" | "container" | "podman") => "Docker",
        Some("k8s" | "kubernetes" | "kubectl") => "K8s",
        Some("mosh") => "Mosh",
        Some("serial") => "Serial",
        Some("telnet") => "Telnet",
        Some("local") if env.is_remote_or_wsl => {
            if cfg!(windows) {
                "WSL"
            } else {
                "Remote"
            }
        }
        _ if !env.is_local => "SSH",
        _ => "Remote",
    }
}

pub(super) fn format_context_label(
    cwd: Option<&str>,
    env: &SessionEnvSnapshot,
    transport_id: Option<&str>,
    expects_path: bool,
) -> Option<String> {
    let is_true_local = env.is_local && !env.is_remote_or_wsl;
    if expects_path && let Some(raw_cwd) = cwd.map(str::trim).filter(|c| !c.is_empty()) {
        let compact = compact_cwd_display(raw_cwd, is_true_local);
        return Some(if is_true_local {
            compact
        } else {
            let badge = remote_transport_badge(transport_id, env);
            format!("{badge} • {compact}")
        });
    }
    if !is_true_local {
        let mut parts = vec![remote_transport_badge(transport_id, env)];
        if env.distro != LinuxDistro::Unknown && env.distro != LinuxDistro::Other {
            parts.push(env.distro.as_str());
        } else if env.os != TargetOs::Unknown {
            parts.push(env.os.as_str());
        }
        return Some(parts.join(" • "));
    }
    if let Some(raw_cwd) = cwd.map(str::trim).filter(|c| !c.is_empty()) {
        return Some(compact_cwd_display(raw_cwd, true));
    }
    None
}

pub(super) fn compact_cwd_display(cwd: &str, abbreviate_home: bool) -> String {
    let mut display = cwd.to_string();
    if abbreviate_home
        && let Some(home) = dirs::home_dir()
        && let Some(home_str) = home.to_str()
        && !home_str.is_empty()
        && let Some(rest) = display.strip_prefix(home_str)
    {
        display = if rest.is_empty() {
            "~".to_string()
        } else {
            format!("~{rest}")
        };
    }
    if display.chars().count() <= 28 {
        return display;
    }
    let sep = if display.contains('\\') && !display.contains('/') {
        '\\'
    } else {
        '/'
    };
    let parts: Vec<&str> = display.split(sep).filter(|s| !s.is_empty()).collect();
    if parts.len() >= 2 {
        format!(
            "…{sep}{}{sep}{}",
            parts[parts.len() - 2],
            parts[parts.len() - 1]
        )
    } else {
        display
    }
}

pub(super) fn permissive_env_for_spec(
    spec: &CommandSpec,
    base: &SessionEnvSnapshot,
) -> SessionEnvSnapshot {
    let os = if spec.platform.os.contains(base.os) {
        base.os
    } else if spec.platform.os.contains(TargetOs::Linux) {
        TargetOs::Linux
    } else if spec.platform.os.contains(TargetOs::MacOs) {
        TargetOs::MacOs
    } else if spec.platform.os.contains(TargetOs::Windows) {
        TargetOs::Windows
    } else {
        TargetOs::Bsd
    };
    let distro = if spec.platform.distro.contains(base.distro) {
        base.distro
    } else {
        [
            LinuxDistro::Ubuntu,
            LinuxDistro::Arch,
            LinuxDistro::Fedora,
            LinuxDistro::Alpine,
            LinuxDistro::OpenSuse,
            LinuxDistro::NixOs,
            LinuxDistro::Gentoo,
        ]
        .into_iter()
        .find(|&d| spec.platform.distro.contains(d))
        .unwrap_or(LinuxDistro::Unknown)
    };
    let shell = if spec.platform.shell.contains(base.shell) {
        base.shell
    } else {
        [
            ShellDialect::Posix,
            ShellDialect::Fish,
            ShellDialect::PowerShell,
            ShellDialect::Cmd,
        ]
        .into_iter()
        .find(|&s| spec.platform.shell.contains(s))
        .unwrap_or(base.shell)
    };
    SessionEnvSnapshot {
        os,
        distro,
        shell,
        is_local: base.is_local,
        is_remote_or_wsl: base.is_remote_or_wsl,
        probe_state: ProbeState::Fallback,
        has_probed_path: false,
        available_commands: Arc::clone(&base.available_commands),
        executables: Arc::clone(&base.executables),
        builtins: base.builtins,
        env_vars: Arc::clone(&base.env_vars),
        revision: base.revision,
    }
}
