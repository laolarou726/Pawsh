//! First-run pure-Rust shell history importers for Zsh, Bash, Fish, and PowerShell.
//!
//! Design invariants:
//! - Bounded tail reads (`MAX_IMPORT_FILE_BYTES = 8 MiB` per file) prevent memory spikes on
//!   enormous legacy shell histories.
//! - Missing, unreadable, or partially malformed history files NEVER fail startup; warnings are
//!   logged cleanly via `tracing::warn!` and valid entries are imported.
//! - Every imported command preserves raw leading whitespace so [`super::HistoryPrivacyPolicy`]
//!   applies space-prefix skipping, exclude regexes, and mandatory P1.5 secret redaction BEFORE
//!   any record enters `redb`.

use crate::fs::env_home_dir;
use crate::history::NewHistoryEntry;
use crate::time::unix_epoch_ms;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Hard upper bound on bytes read from the tail of any single legacy shell history file (8 MiB).
pub const MAX_IMPORT_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Supported external shell history file formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShellHistoryKind {
    Zsh,
    Bash,
    Fish,
    PowerShell,
}

impl ShellHistoryKind {
    /// Canonical lowercase shell identifier stored in [`super::HistoryRecord::shell`].
    #[inline]
    #[must_use]
    pub const fn shell_name(self) -> &'static str {
        match self {
            Self::Zsh => "zsh",
            Self::Bash => "bash",
            Self::Fish => "fish",
            Self::PowerShell => "pwsh",
        }
    }
}

/// Parsed single command extracted from an external shell history file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedShellEntry {
    /// Raw command text preserving leading space (for privacy space-prefix check).
    pub raw_command: String,
    pub shell: &'static str,
    pub timestamp_ms: Option<i64>,
    pub duration_ms: Option<u64>,
}

/// Discovers standard shell history file paths for the active OS user profile, honoring
/// `$HISTFILE`, `$ZDOTDIR`, `$XDG_DATA_HOME`, and Windows `%APPDATA%`.
#[must_use]
pub fn discover_shell_history_paths() -> Vec<(ShellHistoryKind, PathBuf)> {
    let home = env_home_dir();
    let histfile = std::env::var("HISTFILE").ok();
    let zdotdir = std::env::var("ZDOTDIR").ok();
    let xdg_data_home = std::env::var("XDG_DATA_HOME").ok();
    #[cfg(target_os = "windows")]
    let appdata = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    #[cfg(not(target_os = "windows"))]
    let appdata: Option<PathBuf> = None;

    discover_shell_history_paths_from(
        home.as_deref(),
        histfile.as_deref(),
        zdotdir.as_deref(),
        xdg_data_home.as_deref(),
        appdata.as_deref(),
    )
}

/// Deterministic, testable shell history path discovery helper.
#[must_use]
pub fn discover_shell_history_paths_from(
    home: Option<&Path>,
    histfile: Option<&str>,
    zdotdir: Option<&str>,
    xdg_data_home: Option<&str>,
    windows_roaming_appdata: Option<&Path>,
) -> Vec<(ShellHistoryKind, PathBuf)> {
    let mut paths = Vec::with_capacity(8);

    if let Some(hf) = histfile.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = hf.to_ascii_lowercase();
        let kind = if lower.contains("zsh") {
            ShellHistoryKind::Zsh
        } else if lower.contains("fish") {
            ShellHistoryKind::Fish
        } else {
            ShellHistoryKind::Bash
        };
        paths.push((kind, PathBuf::from(hf)));
    }

    if let Some(zd) = zdotdir.map(str::trim).filter(|s| !s.is_empty()) {
        paths.push((
            ShellHistoryKind::Zsh,
            PathBuf::from(zd).join(".zsh_history"),
        ));
    }

    if let Some(home) = home {
        paths.push((ShellHistoryKind::Zsh, home.join(".zsh_history")));
        paths.push((ShellHistoryKind::Bash, home.join(".bash_history")));
        paths.push((
            ShellHistoryKind::Fish,
            home.join(".local")
                .join("share")
                .join("fish")
                .join("fish_history"),
        ));
        paths.push((
            ShellHistoryKind::PowerShell,
            home.join(".local")
                .join("share")
                .join("powershell")
                .join("PSReadLine")
                .join("ConsoleHost_history.txt"),
        ));
    }

    if let Some(xdg) = xdg_data_home.map(str::trim).filter(|s| !s.is_empty()) {
        paths.push((
            ShellHistoryKind::Fish,
            PathBuf::from(xdg).join("fish").join("fish_history"),
        ));
    }

    if let Some(roaming) = windows_roaming_appdata {
        paths.push((
            ShellHistoryKind::PowerShell,
            roaming
                .join("Microsoft")
                .join("Windows")
                .join("PowerShell")
                .join("PSReadLine")
                .join("ConsoleHost_history.txt"),
        ));
    }

    let mut seen: Vec<PathBuf> = Vec::with_capacity(paths.len());
    paths.retain(|(_, p)| {
        if seen.contains(p) {
            false
        } else {
            seen.push(p.clone());
            true
        }
    });
    paths
}

/// Reads and parses all existing shell history files in `sources`, returning [`NewHistoryEntry`]
/// values ready to pass through [`super::HistoryPrivacyPolicy`] and batch-insert into `redb`.
///
/// Missing files are skipped quietly; unreadable files emit a warning log and never abort import.
#[must_use]
pub fn import_shell_histories_from_paths(
    sources: &[(ShellHistoryKind, PathBuf)],
    fallback_base_ts_ms: Option<i64>,
) -> (Vec<NewHistoryEntry>, usize) {
    let base_ts =
        fallback_base_ts_ms.unwrap_or_else(|| i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX));
    let mut entries = Vec::new();
    let mut files_read = 0usize;

    for (kind, path) in sources {
        let bytes = match read_tail_bounded(path, MAX_IMPORT_FILE_BYTES) {
            Ok(Some(data)) => data,
            Ok(None) => continue,
            Err(err) => {
                if err.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(
                        path = %path.display(),
                        shell = kind.shell_name(),
                        error = %err,
                        "skipping unreadable shell history file during first-run import"
                    );
                }
                continue;
            }
        };
        files_read += 1;

        let parsed = match kind {
            ShellHistoryKind::Zsh => {
                let decoded = unmeta_zsh_bytes(&bytes);
                let text = String::from_utf8_lossy(&decoded);
                parse_zsh_history(&text)
            }
            ShellHistoryKind::Bash => {
                let text = String::from_utf8_lossy(&bytes);
                parse_bash_history(&text)
            }
            ShellHistoryKind::Fish => {
                let text = String::from_utf8_lossy(&bytes);
                parse_fish_history(&text)
            }
            ShellHistoryKind::PowerShell => {
                let text = String::from_utf8_lossy(&bytes);
                parse_powershell_history(&text)
            }
        };

        let total = parsed.len();
        for (idx, item) in parsed.into_iter().enumerate() {
            // Preserve chronological order even when shell history lacks per-entry timestamps.
            let fallback_offset = i64::try_from(total.saturating_sub(idx)).unwrap_or(0);
            let ts = item
                .timestamp_ms
                .unwrap_or_else(|| base_ts.saturating_sub(fallback_offset.saturating_mul(1_000)));
            entries.push(NewHistoryEntry::new(
                item.raw_command,
                String::new(),
                "local",
                item.shell,
                None,
                item.duration_ms,
                ts,
            ));
        }
    }

    (entries, files_read)
}

/// Reads at most the last `max_bytes` of `path` safely, discarding any truncated leading partial
/// line when the file exceeds `max_bytes`.
fn read_tail_bounded(path: &Path, max_bytes: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len == 0 {
        return Ok(None);
    }
    let truncated = len > max_bytes;
    if truncated {
        file.seek(SeekFrom::Start(len - max_bytes))?;
    }
    let cap = usize::try_from(len.min(max_bytes)).unwrap_or(usize::MAX);
    let mut buf = Vec::with_capacity(cap);
    file.read_to_end(&mut buf)?;
    if truncated && let Some(pos) = buf.iter().position(|&b| b == b'\n') {
        buf.drain(..=pos);
    }
    Ok(Some(buf))
}

/// Decodes Zsh's metafication byte encoding (`0x83` followed by `byte ^ 0x20`).
///
/// Handles truncated trailing `0x83` bytes safely without panicking.
#[must_use]
pub fn unmeta_zsh_bytes(input: &[u8]) -> Vec<u8> {
    if !input.contains(&0x83) {
        return input.to_vec();
    }
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0usize;
    while i < input.len() {
        if input[i] == 0x83 && i + 1 < input.len() {
            out.push(input[i + 1] ^ 0x20);
            i += 2;
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    out
}

/// Parses `~/.zsh_history`, handling:
/// - Extended format `: <unix_seconds>:<elapsed_seconds>;<command>`
/// - Plain un-timestamped lines
/// - Backslash-continued (`\`) multiline commands (joined with `\n`)
/// - Preservation of leading ASCII spaces for privacy space-prefix filtering
#[must_use]
pub fn parse_zsh_history(content: &str) -> Vec<ImportedShellEntry> {
    let mut out = Vec::new();
    let mut pending_cmd: Option<String> = None;
    let mut pending_ts: Option<i64> = None;
    let mut pending_dur: Option<u64> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r');

        if let Some(ref mut buf) = pending_cmd {
            buf.push('\n');
            if let Some(stripped) = strip_odd_trailing_backslash(line) {
                buf.push_str(stripped);
            } else {
                buf.push_str(line);
                let finished = pending_cmd.take().unwrap_or_default();
                let ts = pending_ts.take();
                let dur = pending_dur.take();
                if !finished.trim().is_empty() {
                    out.push(ImportedShellEntry {
                        raw_command: finished,
                        shell: ShellHistoryKind::Zsh.shell_name(),
                        timestamp_ms: ts,
                        duration_ms: dur,
                    });
                }
            }
            continue;
        }

        let (ts, dur, cmd_part) = parse_zsh_extended_prefix(line);
        if let Some(stripped) = strip_odd_trailing_backslash(cmd_part) {
            pending_cmd = Some(stripped.to_string());
            pending_ts = ts;
            pending_dur = dur;
        } else if !cmd_part.trim().is_empty() {
            out.push(ImportedShellEntry {
                raw_command: cmd_part.to_string(),
                shell: ShellHistoryKind::Zsh.shell_name(),
                timestamp_ms: ts,
                duration_ms: dur,
            });
        }
    }

    if let Some(finished) = pending_cmd
        && !finished.trim().is_empty()
    {
        out.push(ImportedShellEntry {
            raw_command: finished,
            shell: ShellHistoryKind::Zsh.shell_name(),
            timestamp_ms: pending_ts,
            duration_ms: pending_dur,
        });
    }

    out
}

/// Parses `: <epoch_secs>:<elapsed_secs>;<command>` when present, returning
/// `(timestamp_ms, duration_ms, command_slice)`.
fn parse_zsh_extended_prefix(line: &str) -> (Option<i64>, Option<u64>, &str) {
    let Some(rest) = line.strip_prefix(": ") else {
        return (None, None, line);
    };
    let Some(semi_pos) = rest.find(';') else {
        return (None, None, line);
    };
    let meta = &rest[..semi_pos];
    let Some((ts_part, dur_part)) = meta.split_once(':') else {
        return (None, None, line);
    };
    let ts_str = ts_part.trim();
    let dur_str = dur_part.trim();
    if ts_str.is_empty()
        || !ts_str.bytes().all(|b| b.is_ascii_digit())
        || !dur_str.bytes().all(|b| b.is_ascii_digit())
    {
        return (None, None, line);
    }
    let ts_ms = ts_str
        .parse::<i64>()
        .ok()
        .map(|secs| secs.saturating_mul(1_000));
    let dur_ms = dur_str
        .parse::<u64>()
        .ok()
        .filter(|&secs| secs > 0)
        .map(|secs| secs.saturating_mul(1_000));
    (ts_ms, dur_ms, &rest[semi_pos + 1..])
}

/// Returns `Some(prefix_without_trailing_backslash)` iff `line` ends with an ODD number of
/// consecutive `\` bytes (so escaped literal `\\` at EOL is NOT misread as a continuation).
fn strip_odd_trailing_backslash(line: &str) -> Option<&str> {
    let bs_count = line.bytes().rev().take_while(|&b| b == b'\\').count();
    if bs_count % 2 == 1 {
        Some(&line[..line.len() - 1])
    } else {
        None
    }
}

/// Parses `~/.bash_history`, capturing optional `#<unix_seconds>` timestamp lines and preserving
/// leading spaces for privacy filtering.
#[must_use]
pub fn parse_bash_history(content: &str) -> Vec<ImportedShellEntry> {
    let mut out = Vec::new();
    let mut pending_ts: Option<i64> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('#')
            && !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_digit())
            && let Ok(secs) = rest.parse::<i64>()
        {
            pending_ts = Some(secs.saturating_mul(1_000));
            continue;
        }
        out.push(ImportedShellEntry {
            raw_command: line.to_string(),
            shell: ShellHistoryKind::Bash.shell_name(),
            timestamp_ms: pending_ts.take(),
            duration_ms: None,
        });
    }

    out
}

/// Parses Fish shell `~/.local/share/fish/fish_history` YAML-like format (`- cmd:` + `when:`),
/// unescaping `\n` and `\\` safely and ignoring malformed or unknown lines gracefully.
#[must_use]
pub fn parse_fish_history(content: &str) -> Vec<ImportedShellEntry> {
    let mut out: Vec<ImportedShellEntry> = Vec::new();
    let mut current: Option<ImportedShellEntry> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(encoded) = line.strip_prefix("- cmd: ") {
            if let Some(prev) = current.take()
                && !prev.raw_command.trim().is_empty()
            {
                out.push(prev);
            }
            let decoded = unescape_fish_cmd(encoded);
            if !decoded.trim().is_empty() {
                current = Some(ImportedShellEntry {
                    raw_command: decoded,
                    shell: ShellHistoryKind::Fish.shell_name(),
                    timestamp_ms: None,
                    duration_ms: None,
                });
            }
            continue;
        }

        if let Some(ref mut entry) = current
            && let Some(when_str) = line.trim_start().strip_prefix("when:")
            && let Ok(secs) = when_str.trim().parse::<i64>()
        {
            entry.timestamp_ms = Some(secs.saturating_mul(1_000));
        }
    }

    if let Some(prev) = current
        && !prev.raw_command.trim().is_empty()
    {
        out.push(prev);
    }

    out
}

fn unescape_fish_cmd(encoded: &str) -> String {
    let mut decoded = String::with_capacity(encoded.len());
    let mut chars = encoded.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => decoded.push('\n'),
                Some('\\') | None => decoded.push('\\'),
                Some(other) => {
                    decoded.push('\\');
                    decoded.push(other);
                }
            }
        } else {
            decoded.push(ch);
        }
    }
    decoded
}

/// Parses PowerShell PSReadLine `ConsoleHost_history.txt` (including backtick `` ` ``
/// multiline continuations).
#[must_use]
pub fn parse_powershell_history(content: &str) -> Vec<ImportedShellEntry> {
    let mut out = Vec::new();
    let mut pending: Option<String> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(ref mut buf) = pending {
            if !buf.ends_with(char::is_whitespace) {
                buf.push(' ');
            }
            if let Some(stripped) = line.strip_suffix('`') {
                buf.push_str(stripped.trim());
            } else {
                buf.push_str(line.trim_start());
                let finished = pending.take().unwrap_or_default();
                if !finished.trim().is_empty() {
                    out.push(ImportedShellEntry {
                        raw_command: finished,
                        shell: ShellHistoryKind::PowerShell.shell_name(),
                        timestamp_ms: None,
                        duration_ms: None,
                    });
                }
            }
            continue;
        }

        if let Some(stripped) = line.strip_suffix('`') {
            pending = Some(stripped.trim_end().to_string());
        } else if !line.trim().is_empty() {
            out.push(ImportedShellEntry {
                raw_command: line.to_string(),
                shell: ShellHistoryKind::PowerShell.shell_name(),
                timestamp_ms: None,
                duration_ms: None,
            });
        }
    }

    if let Some(finished) = pending
        && !finished.trim().is_empty()
    {
        out.push(ImportedShellEntry {
            raw_command: finished,
            shell: ShellHistoryKind::PowerShell.shell_name(),
            timestamp_ms: None,
            duration_ms: None,
        });
    }

    out
}
