//! Non-blocking, bounded shell history store supporting bash, zsh, PowerShell, fish,
//! and live command learning inside Pawsh.

use parking_lot::RwLock;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

static GLOBAL_HISTORY_STORE: OnceLock<Arc<RwLock<HistoryStore>>> = OnceLock::new();
static GLOBAL_HISTORY_LOAD_STARTED: AtomicBool = AtomicBool::new(false);

/// Hard upper bound on bytes read from the tail of any single shell history file (2 MiB).
const MAX_HISTORY_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Maximum distinct commands retained in memory to keep ranking fast and bounded.
pub const DEFAULT_MAX_HISTORY_ENTRIES: usize = 8_000;
/// Maximum character length of a single indexed command line (skips pasted blobs).
const MAX_COMMAND_LEN: usize = 512;

/// A deduplicated shell history entry tracking both usage frequency and recency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub command: String,
    pub frequency: u32,
    pub last_used_seq: u64,
}

/// Bounded in-memory command history store supporting frequency + recency ranking and O(bucket)
/// prefix/command lookups with zero per-candidate lowercasing allocations.
#[derive(Clone, Debug)]
pub struct HistoryStore {
    max_entries: usize,
    next_seq: u64,
    revision: u64,
    index: HashMap<String, usize>,
    entries: Vec<HistoryEntry>,
    /// Parallel pre-lowercased copy of `entries[i].command`.
    entries_lower: Vec<String>,
    /// Byte length of the first whitespace-delimited command token inside `entries_lower[i]`.
    first_cmd_end: Vec<usize>,
    /// Lowercase first command token -> entry indices.
    cmd_buckets: HashMap<String, Vec<u32>>,
    /// First ASCII byte of `entries_lower[i]` -> entry indices (covers ~99% of shell commands).
    first_byte_buckets: Box<[Vec<u32>; 128]>,
    /// Entry indices whose first character is non-ASCII.
    non_ascii_bucket: Vec<u32>,
}

fn empty_first_byte_buckets() -> Box<[Vec<u32>; 128]> {
    Box::new(std::array::from_fn(|_| Vec::new()))
}

#[inline]
fn first_whitespace_end(s: &str) -> usize {
    s.find(char::is_whitespace).unwrap_or(s.len())
}

impl Default for HistoryStore {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_HISTORY_ENTRIES)
    }
}

impl HistoryStore {
    pub fn new(max_entries: usize) -> Self {
        let cap = max_entries.max(64);
        Self {
            max_entries: cap,
            next_seq: 1,
            revision: 0,
            index: HashMap::with_capacity(cap.min(1024)),
            entries: Vec::with_capacity(cap.min(1024)),
            entries_lower: Vec::with_capacity(cap.min(1024)),
            first_cmd_end: Vec::with_capacity(cap.min(1024)),
            cmd_buckets: HashMap::with_capacity(cap.min(256)),
            first_byte_buckets: empty_first_byte_buckets(),
            non_ascii_bucket: Vec::new(),
        }
    }

    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline]
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    #[inline]
    pub(crate) fn entry_lower(&self, idx: usize) -> &str {
        self.entries_lower.get(idx).map_or("", String::as_str)
    }

    #[inline]
    pub(crate) fn first_cmd_end(&self, idx: usize) -> usize {
        self.first_cmd_end.get(idx).copied().unwrap_or(0)
    }

    #[inline]
    pub(crate) fn bucket_for_command(&self, cmd_lower: &str) -> Option<&[u32]> {
        self.cmd_buckets.get(cmd_lower).map(Vec::as_slice)
    }

    #[inline]
    pub(crate) fn bucket_for_first_byte(&self, b: u8) -> &[u32] {
        if (b as usize) < 128 {
            &self.first_byte_buckets[b as usize]
        } else {
            &self.non_ascii_bucket
        }
    }

    #[inline]
    pub(crate) fn non_ascii_indices(&self) -> &[u32] {
        &self.non_ascii_bucket
    }

    #[inline]
    pub fn latest_seq(&self) -> u64 {
        self.next_seq.saturating_sub(1)
    }

    pub fn clear(&mut self) {
        self.index.clear();
        self.entries.clear();
        self.entries_lower.clear();
        self.first_cmd_end.clear();
        self.cmd_buckets.clear();
        for bucket in &mut *self.first_byte_buckets {
            bucket.clear();
        }
        self.non_ascii_bucket.clear();
        self.next_seq = 1;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Records a single command into the store (deduplicating, bumping frequency & recency).
    pub fn record(&mut self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.len() > MAX_COMMAND_LEN
            || trimmed.starts_with('#')
            || trimmed.chars().any(|c| c.is_control() && c != '\t')
            || is_junk_or_sensitive_command(trimmed)
        {
            return;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);

        if let Some(&idx) = self.index.get(trimmed) {
            let entry = &mut self.entries[idx];
            entry.frequency = entry.frequency.saturating_add(1);
            entry.last_used_seq = seq;
            self.revision = self.revision.wrapping_add(1);
            return;
        }

        let owned = trimmed.to_string();
        let lower = if trimmed.is_ascii() {
            trimmed.to_ascii_lowercase()
        } else {
            trimmed.to_lowercase()
        };
        let cmd_end = first_whitespace_end(&lower);
        let idx = self.entries.len();
        self.index.insert(owned.clone(), idx);
        self.entries.push(HistoryEntry {
            command: owned,
            frequency: 1,
            last_used_seq: seq,
        });
        let idx_u32 = idx as u32;
        if let Some(first_b) = lower.bytes().next() {
            if first_b < 128 {
                self.first_byte_buckets[first_b as usize].push(idx_u32);
            } else {
                self.non_ascii_bucket.push(idx_u32);
            }
        }
        let cmd_key = &lower[..cmd_end];
        if let Some(bucket) = self.cmd_buckets.get_mut(cmd_key) {
            bucket.push(idx_u32);
        } else {
            self.cmd_buckets.insert(cmd_key.to_string(), vec![idx_u32]);
        }
        self.entries_lower.push(lower);
        self.first_cmd_end.push(cmd_end);
        self.revision = self.revision.wrapping_add(1);

        if self.entries.len() > self.max_entries {
            self.evict_stale();
        }
    }

    /// Bulk-records parsed history commands in chronological order.
    pub fn extend_commands<I, S>(&mut self, commands: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for cmd in commands {
            self.record(cmd.as_ref());
        }
    }

    /// Loads default shell history files from the current user's profile (`bash`, `zsh`,
    /// `PowerShell`, `fish`) using bounded tail reads.
    pub fn load_default_shell_histories(&mut self) {
        for (kind, path) in discover_shell_history_paths() {
            if let Some(bytes) = read_tail_bounded(&path, MAX_HISTORY_FILE_BYTES) {
                match kind {
                    ShellHistoryKind::Bash => {
                        let text = String::from_utf8_lossy(&bytes);
                        self.extend_commands(parse_bash_history(&text));
                    }
                    ShellHistoryKind::Zsh => {
                        let decoded = unmeta_zsh_bytes(&bytes);
                        let text = String::from_utf8_lossy(&decoded);
                        self.extend_commands(parse_zsh_history(&text));
                    }
                    ShellHistoryKind::PowerShell => {
                        let text = String::from_utf8_lossy(&bytes);
                        self.extend_commands(parse_powershell_history(&text));
                    }
                    ShellHistoryKind::Fish => {
                        let text = String::from_utf8_lossy(&bytes);
                        self.extend_commands(parse_fish_history(&text));
                    }
                }
            }
        }
    }

    /// Returns the process-wide shared [`HistoryStore`] reused across all Pawsh windows so
    /// secondary windows avoid duplicating shell history parsing and memory.
    pub fn global() -> Arc<RwLock<HistoryStore>> {
        Arc::clone(
            GLOBAL_HISTORY_STORE.get_or_init(|| Arc::new(RwLock::new(HistoryStore::default()))),
        )
    }

    /// Ensures the process-wide shared [`HistoryStore`] has been loaded at least once on a
    /// background blocking worker, preferring Core's shared Tokio runtime when available.
    pub fn ensure_global_loaded_on(
        runtime: Option<&tokio::runtime::Handle>,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) {
        if GLOBAL_HISTORY_LOAD_STARTED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            Self::spawn_background_load_on(Self::global(), runtime, notify);
        }
    }

    /// Spawns a low-priority background load that reads shell history files without blocking UI.
    pub fn spawn_background_load(shared: Arc<RwLock<HistoryStore>>) {
        Self::spawn_background_load_on(shared, None, None);
    }

    /// Variant of [`Self::spawn_background_load`] that notifies `notify` once indexing completes.
    pub fn spawn_background_load_with_notify(
        shared: Arc<RwLock<HistoryStore>>,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) {
        Self::spawn_background_load_on(shared, None, notify);
    }

    /// Loads shell history files asynchronously on Core's shared Tokio blocking pool when
    /// `runtime` is provided, falling back to a lightweight OS thread only in standalone tests.
    pub fn spawn_background_load_on(
        shared: Arc<RwLock<HistoryStore>>,
        runtime: Option<&tokio::runtime::Handle>,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) {
        let task = move || {
            let mut loaded = HistoryStore::default();
            loaded.load_default_shell_histories();
            let count = loaded.len();
            let prev_rev = {
                let mut guard = shared.write();
                let prev_rev = guard.revision;
                // Preserve any commands learned interactively during startup by replaying them last.
                let learned: Vec<String> =
                    guard.entries.iter().map(|e| e.command.clone()).collect();
                *guard = loaded;
                for cmd in learned {
                    guard.record(&cmd);
                }
                guard.revision = prev_rev.max(guard.revision).wrapping_add(1);
                guard.revision
            };
            if let Some(n) = notify {
                n.notify_one();
            }
            tracing::debug!(
                entries = count,
                revision = prev_rev,
                "loaded shell history for intellisense"
            );
        };

        if let Some(handle) = runtime {
            handle.spawn_blocking(task);
        } else {
            let _ = std::thread::Builder::new()
                .name("pawsh-intellisense-hist".to_string())
                .spawn(task);
        }
    }

    fn rebuild_indexes(&mut self) {
        self.index.clear();
        self.entries_lower.clear();
        self.first_cmd_end.clear();
        self.cmd_buckets.clear();
        for bucket in &mut *self.first_byte_buckets {
            bucket.clear();
        }
        self.non_ascii_bucket.clear();

        self.entries_lower.reserve(self.entries.len());
        self.first_cmd_end.reserve(self.entries.len());

        for (idx, entry) in self.entries.iter().enumerate() {
            self.index.insert(entry.command.clone(), idx);
            let lower = if entry.command.is_ascii() {
                entry.command.to_ascii_lowercase()
            } else {
                entry.command.to_lowercase()
            };
            let cmd_end = first_whitespace_end(&lower);
            let idx_u32 = idx as u32;
            if let Some(first_b) = lower.bytes().next() {
                if first_b < 128 {
                    self.first_byte_buckets[first_b as usize].push(idx_u32);
                } else {
                    self.non_ascii_bucket.push(idx_u32);
                }
            }
            let cmd_key = &lower[..cmd_end];
            if let Some(bucket) = self.cmd_buckets.get_mut(cmd_key) {
                bucket.push(idx_u32);
            } else {
                self.cmd_buckets.insert(cmd_key.to_string(), vec![idx_u32]);
            }
            self.entries_lower.push(lower);
            self.first_cmd_end.push(cmd_end);
        }
    }

    fn evict_stale(&mut self) {
        // Keep the top `max_entries * 3 / 4` entries by recency + frequency weight.
        let target = (self.max_entries * 3) / 4;
        self.entries.sort_by(|a, b| {
            let score_a = a.last_used_seq.saturating_add((a.frequency as u64) * 32);
            let score_b = b.last_used_seq.saturating_add((b.frequency as u64) * 32);
            score_b.cmp(&score_a)
        });
        self.entries.truncate(target);
        self.rebuild_indexes();
    }
}

fn is_junk_or_sensitive_command(trimmed: &str) -> bool {
    const JUNK_SUBSTRINGS: &[&str] = &[
        "[y/n]",
        "(y/n)",
        "(yes/no)",
        "[yes/no]",
        "password:",
        "password for ",
        "passphrase",
        "authorization: bearer ",
    ];
    const SECRET_KEYS: &[&str] = &[
        "password=",
        "passwd=",
        "api_key=",
        "secret=",
        "access_token=",
        "auth_token=",
        "private_key=",
    ];

    if matches!(trimmed, "y" | "Y" | "n" | "N" | "q" | "Q") || trimmed.ends_with("^C") {
        return true;
    }

    let lower = trimmed.to_ascii_lowercase();
    if JUNK_SUBSTRINGS.iter().any(|pat| lower.contains(pat)) {
        return true;
    }

    for key in SECRET_KEYS {
        let mut search_from = 0usize;
        while let Some(rel) = lower[search_from..].find(key) {
            let pos = search_from + rel;
            let after = &trimmed[pos + key.len()..];
            let val = after
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(['\'', '"']);
            if !val.is_empty() && !val.starts_with('$') {
                return true;
            }
            search_from = pos + key.len();
        }
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShellHistoryKind {
    Bash,
    Zsh,
    PowerShell,
    Fish,
}

fn discover_shell_history_paths() -> Vec<(ShellHistoryKind, PathBuf)> {
    let mut paths = Vec::with_capacity(6);
    if let Some(home) = dirs::home_dir() {
        paths.push((ShellHistoryKind::Bash, home.join(".bash_history")));
        paths.push((ShellHistoryKind::Zsh, home.join(".zsh_history")));
        paths.push((
            ShellHistoryKind::Fish,
            home.join(".local/share/fish/fish_history"),
        ));
        paths.push((
            ShellHistoryKind::PowerShell,
            home.join(".local/share/powershell/PSReadLine/ConsoleHost_history.txt"),
        ));
    }

    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        paths.push((
            ShellHistoryKind::Fish,
            PathBuf::from(xdg).join("fish/fish_history"),
        ));
    }

    #[cfg(target_os = "windows")]
    if let Some(roaming) = dirs::config_dir() {
        paths.push((
            ShellHistoryKind::PowerShell,
            roaming.join("Microsoft\\Windows\\PowerShell\\PSReadLine\\ConsoleHost_history.txt"),
        ));
    }

    // Deduplicate paths while keeping deterministic order.
    let mut seen = Vec::with_capacity(paths.len());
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

/// Reads at most the last `max_bytes` of `path` safely (aligning past any truncated leading line).
fn read_tail_bounded(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len == 0 {
        return None;
    }
    let truncated = len > max_bytes;
    if truncated {
        file.seek(SeekFrom::Start(len - max_bytes)).ok()?;
    }
    let mut buf = Vec::with_capacity(len.min(max_bytes) as usize);
    file.read_to_end(&mut buf).ok()?;
    if truncated && let Some(pos) = buf.iter().position(|&b| b == b'\n') {
        buf.drain(..=pos);
    }
    Some(buf)
}

/// Decodes Zsh's metafication encoding (`0x83` followed by `byte ^ 0x20`).
pub fn unmeta_zsh_bytes(input: &[u8]) -> Vec<u8> {
    if !input.contains(&0x83) {
        return input.to_vec();
    }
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

/// Parses `~/.bash_history`, skipping `#<timestamp>` markers and blank lines.
pub fn parse_bash_history(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#')
            && rest.chars().all(|c| c.is_ascii_digit())
            && !rest.is_empty()
        {
            continue;
        }
        out.push(trimmed.to_string());
    }
    out
}

/// Parses `~/.zsh_history` supporting both plain lines and extended `: <epoch>:<dur>;<cmd>` format
/// as well as backslash-continued multiline commands.
pub fn parse_zsh_history(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pending = String::new();

    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r');
        if !pending.is_empty() {
            if let Some(stripped) = line.strip_suffix('\\') {
                pending.push(' ');
                pending.push_str(stripped.trim());
                continue;
            }
            pending.push(' ');
            pending.push_str(line.trim());
            let finished = std::mem::take(&mut pending);
            let trimmed = finished.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
            continue;
        }

        let cmd_part = if let Some(rest) = line.strip_prefix(": ")
            && let Some(semi_pos) = rest.find(';')
            && rest[..semi_pos]
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b':' || b == b' ')
        {
            &rest[semi_pos + 1..]
        } else {
            line
        };

        if let Some(stripped) = cmd_part.strip_suffix('\\') {
            pending.push_str(stripped.trim());
        } else {
            let trimmed = cmd_part.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
        }
    }

    if !pending.trim().is_empty() {
        out.push(pending.trim().to_string());
    }
    out
}

/// Parses PowerShell PSReadLine `ConsoleHost_history.txt` (including `` ` `` line continuations).
pub fn parse_powershell_history(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pending = String::new();

    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r');
        if !pending.is_empty() {
            if let Some(stripped) = line.strip_suffix('`') {
                pending.push(' ');
                pending.push_str(stripped.trim());
                continue;
            }
            pending.push(' ');
            pending.push_str(line.trim());
            let finished = std::mem::take(&mut pending);
            if !finished.trim().is_empty() {
                out.push(finished.trim().to_string());
            }
            continue;
        }

        if let Some(stripped) = line.strip_suffix('`') {
            pending.push_str(stripped.trim());
        } else {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
        }
    }

    if !pending.trim().is_empty() {
        out.push(pending.trim().to_string());
    }
    out
}

/// Parses Fish shell `fish_history` YAML-like format (`- cmd: ...`, unescaping `\n` and `\\`).
pub fn parse_fish_history(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r');
        let Some(encoded) = line.strip_prefix("- cmd: ") else {
            continue;
        };
        let mut decoded = String::with_capacity(encoded.len());
        let mut chars = encoded.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => decoded.push(' '),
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
        let trimmed = decoded.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bash_history_skipping_timestamps() {
        let sample =
            "#1700000001\ngit status\n#1700000005\ncargo test -p pawsh-core\n\n# not a timestamp\n";
        let cmds = parse_bash_history(sample);
        assert_eq!(
            cmds,
            vec![
                "git status",
                "cargo test -p pawsh-core",
                "# not a timestamp"
            ]
        );
    }

    #[test]
    fn parses_zsh_extended_multiline_and_metafied_history() {
        let sample = ": 1700000100:0;git commit -m \"hello\"\n: 1700000200:2;docker run \\\n  -it alpine\nplain command\n";
        let cmds = parse_zsh_history(sample);
        assert_eq!(
            cmds,
            vec![
                "git commit -m \"hello\"",
                "docker run -it alpine",
                "plain command"
            ]
        );

        // Metafied byte: 0x83 followed by (0xa0 ^ 0x20 = 0x80) decodes back to 0xa0
        let metafied = vec![b'e', b'c', b'h', b'o', b' ', 0x83, 0x80];
        assert_eq!(
            unmeta_zsh_bytes(&metafied),
            vec![b'e', b'c', b'h', b'o', b' ', 0xa0]
        );
    }

    #[test]
    fn parses_powershell_history_with_backtick_continuations() {
        let sample = "Get-ChildItem -Force\r\ncargo build `\r\n  --release\r\n";
        let cmds = parse_powershell_history(sample);
        assert_eq!(cmds, vec!["Get-ChildItem -Force", "cargo build --release"]);
    }

    #[test]
    fn parses_fish_history_and_unescapes_backslashes() {
        let sample = "- cmd: git log --oneline\n  when: 1700000100\n- cmd: echo a\\\\b\\nline2\n  when: 1700000200\n  paths:\n    - /tmp\n";
        let cmds = parse_fish_history(sample);
        assert_eq!(cmds, vec!["git log --oneline", "echo a\\b line2"]);
    }

    #[test]
    fn history_store_deduplicates_tracks_frequency_and_evicts_when_full() {
        let mut store = HistoryStore::new(64);
        store.record("git status");
        store.record("cargo test");
        store.record("git status");
        assert_eq!(store.len(), 2);
        let gs = store
            .entries()
            .iter()
            .find(|e| e.command == "git status")
            .unwrap();
        assert_eq!(gs.frequency, 2);
        assert_eq!(gs.last_used_seq, 3);

        for i in 0..100 {
            store.record(&format!("cmd-{i}"));
        }
        assert!(store.len() <= 64);
    }

    #[test]
    fn history_store_rejects_junk_interactive_and_sensitive_commands() {
        let mut store = HistoryStore::new(64);
        for rejected in [
            "y",
            "n",
            "q",
            "Do you want to continue? [Y/n]",
            "Proceed (yes/no)?",
            "[sudo] password for ubuntu:",
            "Enter passphrase for key:",
            "ls /nix/store/abc-cli^C",
            "API_KEY=sk-123456 curl https://example.com",
            "DB_PASSWORD=\"hunter2\" psql",
            "curl -H 'Authorization: Bearer tok_secret' https://example.com",
        ] {
            store.record(rejected);
        }
        assert!(store.is_empty(), "recorded: {:?}", store.entries());

        store.record("git status");
        store.record("cargo test");
        store.record("API_KEY=$MY_KEY curl https://example.com");
        assert_eq!(store.len(), 3);
    }

    #[test]
    fn history_store_index_tracks_revision_and_survives_eviction() {
        let mut store = HistoryStore::new(64);
        assert_eq!(store.revision(), 0);
        store.record("git status");
        let rev1 = store.revision();
        assert!(rev1 > 0);
        store.record("git status");
        assert!(store.revision() > rev1);
        assert_eq!(store.bucket_for_command("git"), Some(&[0u32][..]));
        assert_eq!(store.entry_lower(0), "git status");
        assert_eq!(store.first_cmd_end(0), 3);

        for i in 0..90 {
            store.record(&format!("tool-{i} run"));
        }
        assert!(store.len() <= 64);
        assert_eq!(store.entries().len(), store.entries_lower.len());
        assert_eq!(store.entries().len(), store.first_cmd_end.len());
        store.clear();
        assert!(store.is_empty());
        assert!(store.bucket_for_command("git").is_none());
    }
}
