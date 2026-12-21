//! Bounded, cancellation-aware remote SSH IntelliSense helpers:
//! - TTL-cache-friendly remote directory entry listing over SFTP (`list_remote_dir_entries`)
//! - Bounded read-only remote shell history loader & parsers for Bash, Zsh (extended + metafied),
//!   and Fish (`load_remote_shell_history`).

use crate::sftp::{
    SftpClient, SftpDirEntry, SftpError, SftpFileKind, TransferCancelToken, join_remote_path,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Default maximum directory entries returned for remote path completion.
pub const DEFAULT_COMPLETION_MAX_ENTRIES: usize = 256;

/// Default maximum tail bytes read from each remote shell history file (256 KiB).
pub const DEFAULT_HISTORY_MAX_BYTES: usize = 256 * 1024;

/// Default maximum parsed history commands returned for remote command IntelliSense.
pub const DEFAULT_HISTORY_MAX_ENTRIES: usize = 500;

/// Single lightweight remote path entry suitable for TTL-cached IntelliSense completion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCompletionEntry {
    pub name: String,
    pub full_path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
    pub size: u64,
    pub permissions: u32,
}

impl From<SftpDirEntry> for RemoteCompletionEntry {
    fn from(entry: SftpDirEntry) -> Self {
        let is_hidden = entry.name.starts_with('.');
        Self {
            name: entry.name,
            full_path: entry.path,
            is_dir: entry.metadata.kind == SftpFileKind::Directory,
            is_symlink: entry.metadata.kind == SftpFileKind::Symlink,
            is_hidden,
            size: entry.metadata.size,
            permissions: entry.metadata.permissions,
        }
    }
}

/// Options controlling bounded remote directory listing for path IntelliSense.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDirListOptions {
    pub max_entries: usize,
    pub include_hidden: bool,
    pub prefix_filter: Option<String>,
}

impl Default for RemoteDirListOptions {
    fn default() -> Self {
        Self {
            max_entries: DEFAULT_COMPLETION_MAX_ENTRIES,
            include_hidden: false,
            prefix_filter: None,
        }
    }
}

/// Bounded remote directory listing returned by [`list_remote_dir_entries`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteDirListing {
    pub dir_path: String,
    pub entries: Vec<RemoteCompletionEntry>,
    pub truncated: bool,
}

/// Lists remote directory entries over SFTP with strict entry cap, optional prefix/hidden
/// filtering, and cooperative cancellation for TTL-cached remote path completion.
pub async fn list_remote_dir_entries(
    sftp: &SftpClient,
    dir_path: &str,
    options: &RemoteDirListOptions,
    cancel: &TransferCancelToken,
) -> Result<RemoteDirListing, SftpError> {
    if cancel.is_cancelled() {
        return Err(SftpError::Cancelled);
    }

    let resolved_dir = if dir_path == "~" || dir_path.is_empty() || dir_path == "." {
        sftp.realpath(".").await.unwrap_or_else(|_| ".".to_string())
    } else if let Some(rest) = dir_path.strip_prefix("~/") {
        let home = sftp.realpath(".").await.unwrap_or_else(|_| ".".to_string());
        join_remote_path(&home, rest)
    } else {
        dir_path.to_string()
    };

    let (raw_entries, truncated) = sftp
        .list_dir_bounded(
            &resolved_dir,
            options.max_entries,
            options.include_hidden,
            options.prefix_filter.as_deref(),
            cancel,
        )
        .await?;

    let entries = raw_entries
        .into_iter()
        .map(RemoteCompletionEntry::from)
        .collect();

    Ok(RemoteDirListing {
        dir_path: resolved_dir,
        entries,
        truncated,
    })
}

/// Remote shell history format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteShellKind {
    Bash,
    Zsh,
    Fish,
    /// Probe Zsh, Bash, and Fish history files in the remote home directory.
    #[default]
    Auto,
}

/// Single parsed remote shell history command (newest-first when returned by loaders/parsers).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteHistoryEntry {
    pub command: String,
    /// Optional Unix epoch timestamp in seconds.
    pub timestamp: Option<u64>,
    pub shell: RemoteShellKind,
}

/// Options controlling bounded read-only remote shell history loading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteHistoryOptions {
    pub shell: RemoteShellKind,
    pub max_bytes_per_file: usize,
    pub max_entries: usize,
    pub deduplicate: bool,
}

impl Default for RemoteHistoryOptions {
    fn default() -> Self {
        Self {
            shell: RemoteShellKind::Auto,
            max_bytes_per_file: DEFAULT_HISTORY_MAX_BYTES,
            max_entries: DEFAULT_HISTORY_MAX_ENTRIES,
            deduplicate: true,
        }
    }
}

/// Reads remote shell history files read-only over SFTP (reading only the tail up to
/// `options.max_bytes_per_file` per file) and returns normalized commands ordered newest-first.
pub async fn load_remote_shell_history(
    sftp: &SftpClient,
    options: &RemoteHistoryOptions,
    cancel: &TransferCancelToken,
) -> Result<Vec<RemoteHistoryEntry>, SftpError> {
    if cancel.is_cancelled() {
        return Err(SftpError::Cancelled);
    }
    if options.max_entries == 0 || options.max_bytes_per_file == 0 {
        return Ok(Vec::new());
    }

    let home = sftp.realpath(".").await.unwrap_or_else(|_| ".".to_string());
    let targets: &[(&str, RemoteShellKind)] = match options.shell {
        RemoteShellKind::Bash => &[(".bash_history", RemoteShellKind::Bash)],
        RemoteShellKind::Zsh => &[(".zsh_history", RemoteShellKind::Zsh)],
        RemoteShellKind::Fish => &[(".local/share/fish/fish_history", RemoteShellKind::Fish)],
        RemoteShellKind::Auto => &[
            (".zsh_history", RemoteShellKind::Zsh),
            (".bash_history", RemoteShellKind::Bash),
            (".local/share/fish/fish_history", RemoteShellKind::Fish),
        ],
    };

    let mut combined: Vec<RemoteHistoryEntry> = Vec::new();
    for &(rel_path, kind) in targets {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let full_path = join_remote_path(&home, rel_path);
        let bytes = match sftp
            .read_file_tail_bytes(&full_path, options.max_bytes_per_file, cancel)
            .await
        {
            Ok(data) => data,
            Err(SftpError::Cancelled) => return Err(SftpError::Cancelled),
            Err(err) if err.is_not_found() || err.is_permission_denied() => continue,
            Err(err) => {
                tracing::debug!(path = %full_path, %err, "skipping unreadable remote history file");
                continue;
            }
        };

        let parsed = match kind {
            RemoteShellKind::Bash => {
                let text = String::from_utf8_lossy(&bytes);
                parse_bash_history(&text, options.max_entries)
            }
            RemoteShellKind::Zsh => parse_zsh_history_bytes(&bytes, options.max_entries),
            RemoteShellKind::Fish => {
                let text = String::from_utf8_lossy(&bytes);
                parse_fish_history(&text, options.max_entries)
            }
            RemoteShellKind::Auto => Vec::new(),
        };
        combined.extend(parsed);
    }

    // If multiple shells had timestamped history, sort newest timestamp first while preserving
    // relative order for entries without timestamps.
    if options.shell == RemoteShellKind::Auto && combined.len() > 1 {
        combined.sort_by_key(|entry| std::cmp::Reverse(entry.timestamp));
    }

    if options.deduplicate {
        let mut seen = HashSet::new();
        combined.retain(|entry| seen.insert(entry.command.clone()));
    }
    combined.truncate(options.max_entries);
    Ok(combined)
}

/// Parses `~/.bash_history` content (including optional `#<unix_ts>` timestamp markers),
/// returning entries ordered newest-first up to `max_entries`.
pub fn parse_bash_history(content: &str, max_entries: usize) -> Vec<RemoteHistoryEntry> {
    if max_entries == 0 {
        return Vec::new();
    }

    let mut chronological = Vec::new();
    let mut pending_ts: Option<u64> = None;

    for raw_line in content.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#')
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_digit())
            && let Ok(ts) = rest.parse::<u64>()
        {
            pending_ts = Some(ts);
            continue;
        }
        chronological.push(RemoteHistoryEntry {
            command: trimmed.to_string(),
            timestamp: pending_ts.take(),
            shell: RemoteShellKind::Bash,
        });
    }

    chronological.reverse();
    chronological.truncate(max_entries);
    chronological
}

/// Parses raw `~/.zsh_history` bytes (handling Zsh's `0x83` metafied byte encoding as well as
/// extended-history `: <timestamp>:<elapsed>;<command>` and backslash multiline continuations),
/// returning entries ordered newest-first up to `max_entries`.
pub fn parse_zsh_history_bytes(bytes: &[u8], max_entries: usize) -> Vec<RemoteHistoryEntry> {
    let unmetafied = unmetafy_zsh_bytes(bytes);
    let text = String::from_utf8_lossy(&unmetafied);
    parse_zsh_history(&text, max_entries)
}

/// Parses UTF-8 `~/.zsh_history` text (both extended `: <timestamp>:<elapsed>;<cmd>` and plain
/// lines, including backslash-continued multiline commands), returning entries newest-first.
pub fn parse_zsh_history(content: &str, max_entries: usize) -> Vec<RemoteHistoryEntry> {
    if max_entries == 0 {
        return Vec::new();
    }

    let mut chronological: Vec<RemoteHistoryEntry> = Vec::new();
    let mut lines = content.lines();

    while let Some(raw_line) = lines.next() {
        let mut line = raw_line.strip_suffix('\r').unwrap_or(raw_line).to_string();
        // Join Zsh backslash-continued multiline history entries.
        while line.ends_with('\\') && !has_escaped_trailing_backslash(&line) {
            line.pop();
            line.push('\n');
            if let Some(next_raw) = lines.next() {
                line.push_str(next_raw.strip_suffix('\r').unwrap_or(next_raw));
            } else {
                break;
            }
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let (timestamp, command) = parse_zsh_extended_line(trimmed);
        let cmd_clean = command.trim();
        if cmd_clean.is_empty() {
            continue;
        }
        chronological.push(RemoteHistoryEntry {
            command: cmd_clean.to_string(),
            timestamp,
            shell: RemoteShellKind::Zsh,
        });
    }

    chronological.reverse();
    chronological.truncate(max_entries);
    chronological
}

fn parse_zsh_extended_line(line: &str) -> (Option<u64>, &str) {
    // Format: `: 1700000000:0;git status`
    if let Some(rest) = line.strip_prefix(": ")
        && let Some((meta, cmd)) = rest.split_once(';')
    {
        let meta_trimmed = meta.trim();
        if let Some((ts_str, elapsed_str)) = meta_trimmed.split_once(':')
            && let Ok(ts) = ts_str.trim().parse::<u64>()
            && elapsed_str.trim().chars().all(|c| c.is_ascii_digit())
            && !elapsed_str.trim().is_empty()
        {
            return (Some(ts), cmd);
        }
    }
    (None, line)
}

fn has_escaped_trailing_backslash(line: &str) -> bool {
    let trailing_count = line.chars().rev().take_while(|&c| c == '\\').count();
    trailing_count % 2 == 0
}

/// Decodes Zsh's history metafication (`0x83` meta marker followed by `byte ^ 0x20`).
fn unmetafy_zsh_bytes(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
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

/// Parses `~/.local/share/fish/fish_history` YAML-like entries (`- cmd:` and optional `when:`),
/// unescaping Fish's `\n` and `\\` sequences and returning entries ordered newest-first.
pub fn parse_fish_history(content: &str, max_entries: usize) -> Vec<RemoteHistoryEntry> {
    if max_entries == 0 {
        return Vec::new();
    }

    let mut chronological: Vec<RemoteHistoryEntry> = Vec::new();
    let mut current_cmd: Option<String> = None;
    let mut current_when: Option<u64> = None;

    for raw_line in content.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(cmd_raw) = line.strip_prefix("- cmd: ") {
            if let Some(prev_cmd) = current_cmd.take() {
                chronological.push(RemoteHistoryEntry {
                    command: prev_cmd,
                    timestamp: current_when.take(),
                    shell: RemoteShellKind::Fish,
                });
            }
            let unescaped = unescape_fish_cmd(cmd_raw);
            let trimmed = unescaped.trim();
            if !trimmed.is_empty() {
                current_cmd = Some(trimmed.to_string());
                current_when = None;
            }
        } else if let Some(when_raw) = line.trim_start().strip_prefix("when: ")
            && current_cmd.is_some()
            && let Ok(ts) = when_raw.trim().parse::<u64>()
        {
            current_when = Some(ts);
        }
    }

    if let Some(prev_cmd) = current_cmd {
        chronological.push(RemoteHistoryEntry {
            command: prev_cmd,
            timestamp: current_when,
            shell: RemoteShellKind::Fish,
        });
    }

    chronological.reverse();
    chronological.truncate(max_entries);
    chronological
}

fn unescape_fish_cmd(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('\\') | None => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bash_history_with_and_without_timestamps() {
        let raw = "\
#1700000001
ls -la
#1700000010
kubectl get pods -A
# not a timestamp comment
docker ps
";
        let entries = parse_bash_history(raw, 10);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].command, "docker ps");
        assert_eq!(entries[0].timestamp, None);
        assert_eq!(entries[1].command, "# not a timestamp comment");
        assert_eq!(entries[2].command, "kubectl get pods -A");
        assert_eq!(entries[2].timestamp, Some(1_700_000_010));
        assert_eq!(entries[3].command, "ls -la");
        assert_eq!(entries[3].timestamp, Some(1_700_000_001));
    }

    #[test]
    fn parses_zsh_extended_multiline_and_metafied_history() {
        let raw = "\
: 1700000100:0;git status
: 1700000200:3;echo hello \\
world
plain_cmd
";
        let entries = parse_zsh_history(raw, 10);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].command, "plain_cmd");
        assert_eq!(entries[0].timestamp, None);
        assert_eq!(entries[1].command, "echo hello \nworld");
        assert_eq!(entries[1].timestamp, Some(1_700_000_200));
        assert_eq!(entries[2].command, "git status");
        assert_eq!(entries[2].timestamp, Some(1_700_000_100));

        // Metafied UTF-8 byte sequence (`é` = 0xC3 0xA9, with 0x83 metafying 0x83 -> 0xA3).
        let mut raw_bytes = b": 1700000300:0;echo caf".to_vec();
        raw_bytes.extend_from_slice(&[0xC3, 0x83, 0x89]); // 0x83 0x89 => 0xA9 ('é')
        raw_bytes.push(b'\n');
        let meta_entries = parse_zsh_history_bytes(&raw_bytes, 5);
        assert_eq!(meta_entries.len(), 1);
        assert_eq!(meta_entries[0].command, "echo café");
        assert_eq!(meta_entries[0].timestamp, Some(1_700_000_300));
    }

    #[test]
    fn parses_fish_history_with_escapes_and_timestamps() {
        let raw = "\
- cmd: git commit -m \"feat\"
  when: 1700001000
- cmd: echo line1\\nline2\\\\end
  when: 1700002000
  paths:
    - /srv/app
";
        let entries = parse_fish_history(raw, 10);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].command, "echo line1\nline2\\end");
        assert_eq!(entries[0].timestamp, Some(1_700_002_000));
        assert_eq!(entries[0].shell, RemoteShellKind::Fish);
        assert_eq!(entries[1].command, "git commit -m \"feat\"");
        assert_eq!(entries[1].timestamp, Some(1_700_001_000));
    }

    #[test]
    fn history_parsers_enforce_max_entries_bound() {
        let bash = "cmd1\ncmd2\ncmd3\ncmd4\n";
        let entries = parse_bash_history(bash, 2);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].command, "cmd4");
        assert_eq!(entries[1].command, "cmd3");
    }
}
