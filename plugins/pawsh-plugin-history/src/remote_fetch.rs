//! Safe, read-only, bounded on-demand remote shell history importer for active SSH sessions.
//!
//! Security & Reliability Invariants:
//! - Runs STRICTLY off the UI thread over `RemoteCommandRunner::exec` with a hard 10-second
//!   timeout (`REMOTE_FETCH_TIMEOUT`) and 2 MiB byte cap (`MAX_REMOTE_FETCH_BYTES`) enforced
//!   on BOTH the remote command and locally in Rust.
//! - Zero compile-time coupling to `pawsh-plugin-ssh` or `pawsh-ssh`; resolves
//!   `RemoteCommandRunner` dynamically via `ServiceRegistry`.
//! - Parses Zsh (including metafication), Bash (`#timestamp` + plain), and Fish histories via
//!   `pawsh_core::history::importer`.
//! - Enforces leading-space skip, exclude regex rules, and MANDATORY P1.5 `SecretRedactor`
//!   before any record enters `HistoryService`.
//! - Tags imported records with the remote session's `host` label and merges idempotently
//!   into `HistoryService` (including idempotent deduplication of un-timestamped lines).

use pawsh_core::history::importer::{
    ImportedShellEntry, ShellHistoryKind, parse_bash_history, parse_fish_history,
    parse_zsh_history, unmeta_zsh_bytes,
};
use pawsh_core::{
    HISTORY_SYNC_SCHEMA_VERSION, HistoryPrivacyPolicy, HistoryRecord, HistoryService,
    HistoryStoreError, HistorySyncSnapshot, MAX_SYNC_HISTORY_RECORDS, NewHistoryEntry, SessionId,
    TransportError,
};
use pawsh_plugin_api::RemoteCommandRunner;
use rustc_hash::FxHashSet;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

/// Strict upper bound on remote shell history payload bytes (2 MiB).
pub const MAX_REMOTE_FETCH_BYTES: usize = 2 * 1024 * 1024;
/// Strict timeout for executing the remote bounded history read command (10 seconds).
pub const REMOTE_FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// Section header markers emitted by [`build_remote_history_fetch_command`].
pub const MARKER_ZSH: &str = "===PAWSH_HIST:zsh===";
pub const MARKER_BASH: &str = "===PAWSH_HIST:bash===";
pub const MARKER_FISH: &str = "===PAWSH_HIST:fish===";
pub const MARKER_HISTFILE_PREFIX: &str = "===PAWSH_HIST:histfile:";
pub const MARKER_SUFFIX: &str = "===";

/// Errors surfaced clearly to the user when remote shell history import fails.
#[derive(Debug, Error)]
pub enum RemoteFetchError {
    #[error("active session does not support remote exec")]
    UnsupportedSession,
    #[error("remote host label is empty")]
    MissingHost,
    #[error("remote exec failed: {0}")]
    ExecFailed(#[from] TransportError),
    #[error("failed to merge imported history into store: {0}")]
    StoreFailed(#[from] HistoryStoreError),
}

/// Summary returned after fetching and merging remote shell history into [`HistoryService`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteFetchOutcome {
    pub host: String,
    pub scanned: usize,
    pub inserted: usize,
    pub deduplicated: usize,
    pub skipped_privacy: usize,
    pub truncated: bool,
}

/// Result of parsing, scrubbing, tagging, and deduplicating raw remote history output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteFetchParsed {
    pub records: Vec<HistoryRecord>,
    pub scanned: usize,
    pub skipped_privacy: usize,
    pub deduplicated_local: usize,
    pub truncated: bool,
}

/// Builds a safe, strictly read-only, bounded POSIX shell command that reads at most
/// `MAX_REMOTE_FETCH_BYTES` from `$HISTFILE`, `~/.zsh_history`, `~/.bash_history`, and
/// `${XDG_DATA_HOME:-~/.local/share}/fish/fish_history`.
///
/// Never mutates remote files, never spawns interactive shells, and gracefully tolerates
/// missing files or minimal BusyBox/POSIX `tail` implementations.
#[must_use]
pub fn build_remote_history_fetch_command() -> String {
    let cap = MAX_REMOTE_FETCH_BYTES;
    format!(
        concat!(
            "sh -c '",
            "CAP={cap}; ",
            "read_tail() {{ ",
            "f=\"$1\"; ",
            "[ -r \"$f\" ] && [ -f \"$f\" ] || return 0; ",
            "tail -c \"$CAP\" \"$f\" 2>/dev/null || tail -n 10000 \"$f\" 2>/dev/null || true; ",
            "}}; ",
            "hf=\"${{HISTFILE:-}}\"; ",
            "if [ -n \"$hf\" ] && [ -r \"$hf\" ] && [ -f \"$hf\" ]; then ",
            "bn=$(basename \"$hf\" 2>/dev/null || printf \"%s\" \"$hf\"); ",
            "printf \"\\n{hf_prefix}%s{suffix}\\n\" \"$bn\"; ",
            "read_tail \"$hf\"; ",
            "fi; ",
            "z=\"$HOME/.zsh_history\"; ",
            "if [ -r \"$z\" ] && [ \"$z\" != \"$hf\" ]; then ",
            "printf \"\\n{m_zsh}\\n\"; ",
            "read_tail \"$z\"; ",
            "fi; ",
            "b=\"$HOME/.bash_history\"; ",
            "if [ -r \"$b\" ] && [ \"$b\" != \"$hf\" ]; then ",
            "printf \"\\n{m_bash}\\n\"; ",
            "read_tail \"$b\"; ",
            "fi; ",
            "x=\"${{XDG_DATA_HOME:-$HOME/.local/share}}/fish/fish_history\"; ",
            "if [ -r \"$x\" ] && [ \"$x\" != \"$hf\" ]; then ",
            "printf \"\\n{m_fish}\\n\"; ",
            "read_tail \"$x\"; ",
            "fi",
            "' | tail -c {cap}"
        ),
        cap = cap,
        hf_prefix = MARKER_HISTFILE_PREFIX,
        suffix = MARKER_SUFFIX,
        m_zsh = MARKER_ZSH,
        m_bash = MARKER_BASH,
        m_fish = MARKER_FISH,
    )
}

/// Defensively caps raw remote output to at most the trailing `max_bytes`, discarding any
/// partial leading line when truncated so downstream parsers never see half a command.
#[must_use]
pub fn truncate_remote_payload_tail(raw: &[u8], max_bytes: usize) -> (&[u8], bool) {
    if raw.len() <= max_bytes {
        return (raw, false);
    }
    let tail = &raw[raw.len() - max_bytes..];
    if let Some(nl) = tail.iter().position(|&b| b == b'\n') {
        (&tail[nl + 1..], true)
    } else {
        (tail, true)
    }
}

/// Classifies a remote history filename or marker hint into [`ShellHistoryKind`].
#[must_use]
pub fn detect_shell_kind_from_name(name: &str) -> ShellHistoryKind {
    let lower = name.trim().to_ascii_lowercase();
    if lower.contains("zsh") {
        ShellHistoryKind::Zsh
    } else if lower.contains("fish") {
        ShellHistoryKind::Fish
    } else {
        ShellHistoryKind::Bash
    }
}

fn detect_shell_kind_from_content(content: &str) -> ShellHistoryKind {
    for line in content.lines().take(24) {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.starts_with("- cmd: ") {
            return ShellHistoryKind::Fish;
        }
        if trimmed.starts_with(": ") && trimmed.contains(';') {
            return ShellHistoryKind::Zsh;
        }
    }
    ShellHistoryKind::Bash
}

fn parse_section_marker(line: &str) -> Option<ShellHistoryKind> {
    let trimmed = line.trim();
    if trimmed == MARKER_ZSH {
        return Some(ShellHistoryKind::Zsh);
    }
    if trimmed == MARKER_BASH {
        return Some(ShellHistoryKind::Bash);
    }
    if trimmed == MARKER_FISH {
        return Some(ShellHistoryKind::Fish);
    }
    if let Some(rest) = trimmed.strip_prefix(MARKER_HISTFILE_PREFIX)
        && let Some(name) = rest.strip_suffix(MARKER_SUFFIX)
    {
        return Some(detect_shell_kind_from_name(name));
    }
    None
}

/// Splits raw remote output into `(ShellHistoryKind, &[u8])` byte sections preserving raw bytes
/// for Zsh metafication decoding (`0x83 ^ 0x20`).
fn split_remote_sections(raw: &[u8]) -> Vec<(ShellHistoryKind, Vec<u8>)> {
    let mut sections: Vec<(ShellHistoryKind, Vec<u8>)> = Vec::new();
    let mut current_kind: Option<ShellHistoryKind> = None;
    let mut current_buf: Vec<u8> = Vec::new();

    for raw_line in raw.split(|&b| b == b'\n') {
        if let Ok(line_str) = std::str::from_utf8(raw_line)
            && let Some(next_kind) = parse_section_marker(line_str)
        {
            let flushed = std::mem::take(&mut current_buf);
            let prev_kind = current_kind.take();
            if !flushed.is_empty() {
                if let Some(kind) = prev_kind {
                    sections.push((kind, flushed));
                } else if flushed.iter().any(|b| !b.is_ascii_whitespace()) {
                    let preview = String::from_utf8_lossy(&flushed);
                    let inferred = detect_shell_kind_from_content(&preview);
                    sections.push((inferred, flushed));
                }
            }
            current_kind = Some(next_kind);
            continue;
        }
        if !current_buf.is_empty() {
            current_buf.push(b'\n');
        }
        current_buf.extend_from_slice(raw_line);
    }

    if !current_buf.is_empty() {
        if let Some(prev_kind) = current_kind {
            sections.push((prev_kind, current_buf));
        } else if current_buf.iter().any(|b| !b.is_ascii_whitespace()) {
            let preview = String::from_utf8_lossy(&current_buf);
            let inferred = detect_shell_kind_from_content(&preview);
            sections.push((inferred, current_buf));
        }
    }

    sections
}

fn parse_section_bytes(kind: ShellHistoryKind, bytes: &[u8]) -> Vec<ImportedShellEntry> {
    match kind {
        ShellHistoryKind::Zsh => {
            let decoded = unmeta_zsh_bytes(bytes);
            let text = String::from_utf8_lossy(&decoded);
            parse_zsh_history(&text)
        }
        ShellHistoryKind::Bash => {
            let text = String::from_utf8_lossy(bytes);
            parse_bash_history(&text)
        }
        ShellHistoryKind::Fish => {
            let text = String::from_utf8_lossy(bytes);
            parse_fish_history(&text)
        }
        ShellHistoryKind::PowerShell => {
            let text = String::from_utf8_lossy(bytes);
            pawsh_core::history::importer::parse_powershell_history(&text)
        }
    }
}

/// Parses raw remote shell history output, enforces the 2 MiB tail cap, runs privacy filtering
/// (leading-space ignore, exclude regexes, and mandatory P1.5 `SecretRedactor`), tags records
/// with `remote_host`, and idempotently deduplicates both timestamped and un-timestamped entries.
#[must_use]
pub fn parse_and_redact_remote_output(
    raw_output: &[u8],
    remote_host: &str,
    policy: &HistoryPrivacyPolicy,
    existing_records: &[HistoryRecord],
    now_ms: i64,
) -> RemoteFetchParsed {
    let host = remote_host.trim();
    if host.is_empty() || raw_output.is_empty() {
        return RemoteFetchParsed::default();
    }

    let (bounded, truncated) = truncate_remote_payload_tail(raw_output, MAX_REMOTE_FETCH_BYTES);
    let sections = split_remote_sections(bounded);

    // Pre-index existing records for this remote host so repeated fetches of un-timestamped
    // `.bash_history` / `.zsh_history` files are 100% idempotent — including against live
    // remote commands recorded with `shell = "ssh"` before a manual remote history fetch.
    let mut existing_host_cmds: FxHashSet<String> = FxHashSet::default();
    let mut existing_timestamped: FxHashSet<(i64, String, String)> = FxHashSet::default();
    for rec in existing_records {
        if rec.host.eq_ignore_ascii_case(host) {
            existing_host_cmds.insert(rec.command.clone());
            existing_timestamped.insert((rec.timestamp_ms, rec.shell.clone(), rec.command.clone()));
        }
    }

    let mut out = Vec::new();
    let mut scanned = 0usize;
    let mut skipped_privacy = 0usize;
    let mut deduplicated_local = 0usize;
    let mut seen_untimestamped: FxHashSet<(String, String)> = FxHashSet::default();
    let mut seen_timestamped: FxHashSet<(i64, String, String)> = FxHashSet::default();
    let base_ts = now_ms.max(0);

    for (kind, bytes) in sections {
        let parsed = parse_section_bytes(kind, &bytes);
        let total = parsed.len();
        for (idx, item) in parsed.into_iter().enumerate() {
            scanned += 1;
            let has_explicit_ts = item.timestamp_ms.is_some();
            let fallback_offset = i64::try_from(total.saturating_sub(idx)).unwrap_or(0);
            let ts = item
                .timestamp_ms
                .unwrap_or_else(|| base_ts.saturating_sub(fallback_offset.saturating_mul(1_000)))
                .max(0);

            let entry = NewHistoryEntry::new(
                item.raw_command,
                String::new(),
                host,
                item.shell,
                None,
                item.duration_ms,
                ts,
            );

            // Enforce privacy policy (leading-space skip, exclude regexes, mandatory P1.5 redaction).
            let Some(prepared_cmd) = policy.prepare_command(&entry) else {
                skipped_privacy += 1;
                continue;
            };
            // Belt-and-suspenders mandatory P1.5 secret redaction.
            let scrubbed_cmd = HistoryPrivacyPolicy::redact_command_mandatory(&prepared_cmd);
            if scrubbed_cmd.trim().is_empty() {
                skipped_privacy += 1;
                continue;
            }

            let shell = item.shell.to_string();
            if has_explicit_ts {
                let key = (ts, shell.clone(), scrubbed_cmd.clone());
                if existing_timestamped.contains(&key) || !seen_timestamped.insert(key) {
                    deduplicated_local += 1;
                    continue;
                }
            } else {
                let key = (shell.clone(), scrubbed_cmd.clone());
                if existing_host_cmds.contains(&scrubbed_cmd) || !seen_untimestamped.insert(key) {
                    deduplicated_local += 1;
                    continue;
                }
            }

            out.push(HistoryRecord {
                id: 0,
                command: scrubbed_cmd,
                cwd: String::new(),
                host: host.to_string(),
                shell,
                exit_code: None,
                duration_ms: item.duration_ms,
                timestamp_ms: ts,
            });
        }
    }

    // Keep newest entries if total exceeds the bounded sync snapshot limit.
    if out.len() > MAX_SYNC_HISTORY_RECORDS {
        out.sort_unstable_by_key(|a| std::cmp::Reverse(a.timestamp_ms));
        out.truncate(MAX_SYNC_HISTORY_RECORDS);
    }

    RemoteFetchParsed {
        records: out,
        scanned,
        skipped_privacy,
        deduplicated_local,
        truncated,
    }
}

/// Fetches bounded shell history from an active remote SSH session over [`RemoteCommandRunner`]
/// (10s timeout, 2 MiB cap), scrubs via P1.5 `SecretRedactor`, and merges idempotently into
/// [`HistoryService`].
pub async fn fetch_and_merge_remote_history(
    runner: Arc<dyn RemoteCommandRunner>,
    history_service: Arc<HistoryService>,
    session_id: SessionId,
    remote_host: String,
    policy: HistoryPrivacyPolicy,
    now_ms: i64,
) -> Result<RemoteFetchOutcome, RemoteFetchError> {
    let host = remote_host.trim().to_string();
    if host.is_empty() {
        return Err(RemoteFetchError::MissingHost);
    }
    if !runner.supports_session(session_id) {
        return Err(RemoteFetchError::UnsupportedSession);
    }

    let cmd = build_remote_history_fetch_command();
    let stdout = runner.exec(session_id, &cmd, REMOTE_FETCH_TIMEOUT).await?;
    let existing = history_service.recent_records(usize::MAX);
    let parsed =
        parse_and_redact_remote_output(stdout.as_bytes(), &host, &policy, &existing, now_ms);

    if parsed.records.is_empty() {
        return Ok(RemoteFetchOutcome {
            host,
            scanned: parsed.scanned,
            inserted: 0,
            deduplicated: parsed.deduplicated_local,
            skipped_privacy: parsed.skipped_privacy,
            truncated: parsed.truncated,
        });
    }

    let snapshot = HistorySyncSnapshot {
        schema_version: HISTORY_SYNC_SCHEMA_VERSION,
        exported_at_ms: now_ms.max(0),
        records: parsed.records,
    };
    let stats = history_service.merge_sync_snapshot(snapshot).await?;

    Ok(RemoteFetchOutcome {
        host,
        scanned: parsed.scanned,
        inserted: stats.inserted,
        deduplicated: parsed.deduplicated_local.saturating_add(stats.deduplicated),
        skipped_privacy: parsed.skipped_privacy,
        truncated: parsed.truncated,
    })
}
