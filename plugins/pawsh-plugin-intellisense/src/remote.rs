//! Asynchronous, debounced, TTL-cached remote SSH IntelliSense provider.
//!
//! Backs remote SSH sessions (`is_local == false`) with:
//! - Bounded LRU + TTL remote directory listing cache (`RemotePathCache`) populated over SFTP
//!   (`pawsh_ssh::list_remote_dir_entries`) on Tokio background tasks with debounce and cooperative
//!   cancellation (`TransferCancelToken`), ensuring zero GPUI UI blocking and zero local FS leaks.
//! - Live per-session remote CWD tracking from `HostEvent::SessionCwdUpdated` / `CwdChanged`.
//! - Per-session lazily opened & epoch-aware `SftpClient` reuse (`SftpClient::from_live_session`).
//! - Opt-in, lazy, per-session isolated remote shell history ingestion
//!   (`pawsh_ssh::load_remote_shell_history`).

use crate::history::HistoryStore;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{SessionId, TransportError};
use pawsh_plugin_api::{
    AsyncRuntimeService, RemoteCommandRunner, ServiceRegistry, SessionCwdUpdate,
};
use pawsh_ssh::{
    DEFAULT_COMPLETION_MAX_ENTRIES, RemoteCompletionEntry, RemoteDirListOptions, RemoteDirListing,
    RemoteHistoryEntry, RemoteHistoryOptions, SftpClient, SftpError, SshSessionRegistry,
    TransferCancelToken, list_remote_dir_entries, load_remote_shell_history,
};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Default maximum `(SessionId, normalized_dir)` entries retained in [`RemotePathCache`].
pub const DEFAULT_REMOTE_CACHE_MAX_ENTRIES: usize = 128;

/// Default TTL for cached remote directory listings.
pub const DEFAULT_REMOTE_PATH_TTL: Duration = Duration::from_secs(8);

/// Default debounce delay coalescing rapid keystrokes before firing an SFTP directory listing.
pub const DEFAULT_REMOTE_FETCH_DEBOUNCE: Duration = Duration::from_millis(75);

/// Default TTL for cached remote git branch/tag probes executed over [`RemoteCommandRunner`].
pub const DEFAULT_REMOTE_GIT_TTL: Duration = Duration::from_secs(10);

/// Default timeout for one-shot read-only [`RemoteCommandRunner::exec`] probes.
pub const DEFAULT_REMOTE_EXEC_TIMEOUT: Duration = Duration::from_secs(4);

/// Compact, read-only POSIX `sh` one-shot remote environment probe executed over
/// [`RemoteCommandRunner::exec`] (zero PTY pollution).
///
/// Output format matches `crate::env::parse_remote_env_probe_output`:
/// - Line 1: `uname -s`
/// - Optional `/etc/os-release` lines
/// - `__PAWSH_SHELL__=...`, `__PAWSH_HOME__=...`, `__PAWSH_PATH__=...`
/// - `__PAWSH_BINS__` followed by up to 4096 newline-separated `$PATH` binary names
pub const REMOTE_ENV_PROBE_SCRIPT: &str = r#"sh -c 'uname -s; [ -r /etc/os-release ] && cat /etc/os-release; printf "\n__PAWSH_SHELL__=%s\n__PAWSH_HOME__=%s\n__PAWSH_PATH__=%s\n__PAWSH_BINS__\n" "${SHELL:-}" "${HOME:-}" "${PATH:-}"; IFS=:; for d in $PATH; do [ -d "$d" ] && ls -1 "$d" 2>/dev/null; done | head -n 4096'"#;

/// Maximum cached `(SessionId, remote_cwd)` remote git ref entries retained in memory.
const DEFAULT_REMOTE_GIT_CACHE_MAX_ENTRIES: usize = 64;

/// Cooldown after a failed remote exec environment probe for a session.
const REMOTE_PROBE_ERROR_BACKOFF: Duration = Duration::from_secs(15);

/// Maximum per-session remote history entries retained in memory.
const DEFAULT_MAX_REMOTE_HISTORY_PER_SESSION: usize = 1_000;

/// Timeout for lazily opening an SFTP subsystem channel over a live SSH session.
const SFTP_OPEN_TIMEOUT: Duration = Duration::from_secs(5);

/// Timeout for a single remote directory listing RPC over SFTP.
const SFTP_LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// Timeout for lazy read-only remote shell history loading over SFTP.
const SFTP_HISTORY_TIMEOUT: Duration = Duration::from_secs(8);

/// Cooldown after an SFTP subsystem or history failure for a given session epoch so servers
/// without SFTP enabled are not hammered on every keystroke.
const SFTP_ERROR_BACKOFF: Duration = Duration::from_secs(10);

/// Single normalized remote directory entry stored inside [`RemotePathCache`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteCachedEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
}

impl From<RemoteCompletionEntry> for RemoteCachedEntry {
    fn from(entry: RemoteCompletionEntry) -> Self {
        Self {
            is_hidden: entry.is_hidden || entry.name.starts_with('.'),
            name: entry.name,
            is_dir: entry.is_dir,
            is_symlink: entry.is_symlink,
        }
    }
}

impl From<&RemoteCompletionEntry> for RemoteCachedEntry {
    fn from(entry: &RemoteCompletionEntry) -> Self {
        Self {
            is_hidden: entry.is_hidden || entry.name.starts_with('.'),
            name: entry.name.clone(),
            is_dir: entry.is_dir,
            is_symlink: entry.is_symlink,
        }
    }
}

/// Parsed components of a user-typed remote POSIX path token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemotePathSplit {
    /// Normalized remote directory path used as cache key and SFTP target (`"/"`, `"/srv/app"`, `"~"`).
    pub remote_dir: String,
    /// Exact user-typed prefix preserved before the completed basename (`"./"`, `"/etc/"`, `"~/"`, ...).
    pub display_prefix: String,
    /// Trailing filename segment matched against remote directory entries.
    pub query_segment: String,
}

/// Zero-clone cached lookup result returned by [`RemoteIntelliSenseProvider::lookup_dir_entries`].
#[derive(Clone, Debug)]
pub struct RemoteDirLookup {
    pub remote_dir: String,
    pub display_prefix: String,
    pub query_segment: String,
    pub entries: Arc<[RemoteCachedEntry]>,
}

/// Composite cache key scoping cached remote directory listings strictly per SSH session.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RemoteCacheKey {
    pub session_id: SessionId,
    pub dir_path: String,
}

/// Result of querying [`RemotePathCache`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CacheLookup {
    /// Entry exists and is within TTL (no refresh needed).
    Fresh(Arc<[RemoteCachedEntry]>),
    /// Entry exists within TTL but was marked stale (e.g. CWD changed); serve immediately and refresh.
    Stale(Arc<[RemoteCachedEntry]>),
    /// Entry is missing or expired past TTL.
    Miss,
}

#[derive(Debug)]
struct CachedRemoteDir {
    fetched_at: Instant,
    stale: bool,
    last_access: AtomicU64,
    entries: Arc<[RemoteCachedEntry]>,
}

/// Bounded LRU + TTL cache for remote SFTP directory listings, keyed by `(SessionId, remote_dir)`.
#[derive(Debug)]
pub struct RemotePathCache {
    max_entries: usize,
    entries: RwLock<HashMap<RemoteCacheKey, CachedRemoteDir>>,
    access_clock: AtomicU64,
    revision: AtomicU64,
}

impl Default for RemotePathCache {
    fn default() -> Self {
        Self::new(DEFAULT_REMOTE_CACHE_MAX_ENTRIES)
    }
}

impl RemotePathCache {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            entries: RwLock::new(HashMap::new()),
            access_clock: AtomicU64::new(0),
            revision: AtomicU64::new(0),
        }
    }

    #[inline]
    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.read().len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.read().is_empty()
    }

    /// Looks up `(session_id, dir_path)` at the current timestamp.
    pub fn lookup(&self, session_id: SessionId, dir_path: &str, ttl: Duration) -> CacheLookup {
        self.lookup_at(session_id, dir_path, ttl, Instant::now())
    }

    /// Deterministic timestamp-parameterized lookup (ideal for unit tests).
    pub fn lookup_at(
        &self,
        session_id: SessionId,
        dir_path: &str,
        ttl: Duration,
        now: Instant,
    ) -> CacheLookup {
        let key = RemoteCacheKey {
            session_id,
            dir_path: dir_path.to_string(),
        };
        let guard = self.entries.read();
        let Some(cached) = guard.get(&key) else {
            return CacheLookup::Miss;
        };
        if now.duration_since(cached.fetched_at) > ttl {
            return CacheLookup::Miss;
        }
        let tick = self.access_clock.fetch_add(1, Ordering::Relaxed) + 1;
        cached.last_access.store(tick, Ordering::Relaxed);
        if cached.stale {
            CacheLookup::Stale(Arc::clone(&cached.entries))
        } else {
            CacheLookup::Fresh(Arc::clone(&cached.entries))
        }
    }

    /// Inserts sorted directory entries at the current timestamp, enforcing LRU capacity bounds.
    pub fn insert(
        &self,
        session_id: SessionId,
        dir_path: String,
        entries: Vec<RemoteCachedEntry>,
        ttl: Duration,
    ) {
        self.insert_at(session_id, dir_path, entries, ttl, Instant::now());
    }

    /// Deterministic timestamp-parameterized insert enforcing expiry pruning and LRU eviction.
    pub fn insert_at(
        &self,
        session_id: SessionId,
        dir_path: String,
        mut entries: Vec<RemoteCachedEntry>,
        ttl: Duration,
        now: Instant,
    ) {
        sort_remote_entries(&mut entries);
        let arc_entries: Arc<[RemoteCachedEntry]> = Arc::from(entries);
        let key = RemoteCacheKey {
            session_id,
            dir_path,
        };
        let tick = self.access_clock.fetch_add(1, Ordering::Relaxed) + 1;

        let mut guard = self.entries.write();
        if !guard.contains_key(&key) && guard.len() >= self.max_entries {
            // First drop entries already expired past TTL.
            guard.retain(|_, v| now.duration_since(v.fetched_at) <= ttl);
            // If still at capacity, evict the least-recently-used entry.
            while guard.len() >= self.max_entries {
                let oldest_key = guard
                    .iter()
                    .min_by_key(|(_, v)| v.last_access.load(Ordering::Relaxed))
                    .map(|(k, _)| k.clone());
                if let Some(evict_key) = oldest_key {
                    guard.remove(&evict_key);
                } else {
                    break;
                }
            }
        }

        let unchanged = guard
            .get(&key)
            .is_some_and(|prev| !prev.stale && prev.entries == arc_entries);
        guard.insert(
            key,
            CachedRemoteDir {
                fetched_at: now,
                stale: false,
                last_access: AtomicU64::new(tick),
                entries: arc_entries,
            },
        );
        if !unchanged {
            self.revision.fetch_add(1, Ordering::Release);
        }
    }

    /// Marks every cached directory belonging to `session_id` stale so the next lookup serves
    /// existing entries immediately while triggering a background refresh.
    pub fn mark_session_stale(&self, session_id: SessionId) {
        let mut touched = false;
        let mut guard = self.entries.write();
        for (k, v) in guard.iter_mut() {
            if k.session_id == session_id && !v.stale {
                v.stale = true;
                touched = true;
            }
        }
        if touched {
            self.revision.fetch_add(1, Ordering::Release);
        }
    }

    /// Removes all cached directories owned by `session_id`.
    pub fn remove_session(&self, session_id: SessionId) {
        let mut guard = self.entries.write();
        let before = guard.len();
        guard.retain(|k, _| k.session_id != session_id);
        if guard.len() != before {
            self.revision.fetch_add(1, Ordering::Release);
        }
    }

    /// Clears the entire cache across all sessions.
    pub fn clear(&self) {
        let mut guard = self.entries.write();
        if !guard.is_empty() {
            guard.clear();
            self.revision.fetch_add(1, Ordering::Release);
        }
    }
}

fn sort_remote_entries(entries: &mut [RemoteCachedEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.is_hidden.cmp(&b.is_hidden))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.name.cmp(&b.name))
    });
}

// ---------------------------------------------------------------------------
// Remote Exec Escaping, Probing & Output Parsers (Zero PTY Pollution)
// ---------------------------------------------------------------------------

/// A single remote git branch or tag returned by [`probe_remote_git_refs`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteGitRef {
    pub name: String,
    pub is_tag: bool,
    pub is_head: bool,
}

#[derive(Debug)]
struct CachedRemoteGitRefs {
    fetched_at: Instant,
    last_access: AtomicU64,
    refs: Arc<[RemoteGitRef]>,
}

/// Strictly single-quote escapes `arg` for POSIX `sh` so arbitrary characters (`$()`, backticks,
/// `;`, `|`, `&`, newlines, quotes, spaces) are interpreted literally with zero command injection.
pub fn escape_posix_single_quote(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('\'');
    for ch in arg.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Builds a safe POSIX `sh` path expression preserving tilde expansion (`~` -> `"$HOME"`,
/// `~/sub` -> `"$HOME"/'sub'`) while strictly single-quoting every literal path component.
pub fn build_posix_path_expr(path: &str) -> String {
    if path == "~" {
        return "\"$HOME\"".to_string();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if rest.is_empty() {
            return "\"$HOME\"".to_string();
        }
        return format!("\"$HOME\"/{}", escape_posix_single_quote(rest));
    }
    escape_posix_single_quote(path)
}

/// Builds a read-only POSIX `ls` directory listing command following symlinks (`-L`) and marking
/// directories with trailing `/` (`-p`), safely quoting `dir` against command injection.
pub fn build_remote_ls_command(dir: &str) -> String {
    format!(
        "ls -1ApL -- {} 2>/dev/null | head -n 1024",
        build_posix_path_expr(dir)
    )
}

/// Builds a read-only remote `git for-each-ref` command for `cwd` (bounded to 128 refs).
pub fn build_remote_git_refs_command(cwd: &str) -> String {
    format!(
        "git -C {} for-each-ref --format='%(refname)\t%(refname:short)\t%(HEAD)' refs/heads refs/tags 2>/dev/null | head -n 128",
        build_posix_path_expr(cwd)
    )
}

/// Parses `ls -1ApL` output into sorted [`RemoteCachedEntry`] entries.
pub fn parse_remote_ls_output(stdout: &str) -> Vec<RemoteCachedEntry> {
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let (name, is_dir) = match line.strip_suffix('/') {
            Some(dir_name) => (dir_name, true),
            None => (line, false),
        };
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        if !seen.insert(name.to_string()) {
            continue;
        }
        entries.push(RemoteCachedEntry {
            is_hidden: name.starts_with('.'),
            name: name.to_string(),
            is_dir,
            is_symlink: false,
        });
    }
    sort_remote_entries(&mut entries);
    entries
}

/// Parses output from [`build_remote_git_refs_command`] (supporting both tab-delimited
/// `%(refname)\t%(refname:short)\t%(HEAD)` and plain `%(refname:short)` lines).
pub fn parse_remote_git_refs_output(stdout: &str) -> Vec<RemoteGitRef> {
    let mut refs = Vec::new();
    let mut seen: HashSet<(String, bool)> = HashSet::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        let parsed = if line.contains('\t') {
            let mut cols = line.split('\t');
            let full_ref = cols.next().unwrap_or("").trim();
            let short_raw = cols.next().unwrap_or("").trim();
            let head_marker = cols.next().unwrap_or("").trim();

            let is_tag = full_ref.starts_with("refs/tags/");
            let name = if !short_raw.is_empty() {
                short_raw.to_string()
            } else if let Some(s) = full_ref.strip_prefix("refs/heads/") {
                s.to_string()
            } else if let Some(s) = full_ref.strip_prefix("refs/tags/") {
                s.to_string()
            } else {
                full_ref.to_string()
            };
            let is_head = !is_tag && head_marker == "*";
            RemoteGitRef {
                name,
                is_tag,
                is_head,
            }
        } else {
            RemoteGitRef {
                name: line.to_string(),
                is_tag: false,
                is_head: false,
            }
        };

        if !parsed.name.is_empty() && seen.insert((parsed.name.clone(), parsed.is_tag)) {
            refs.push(parsed);
        }
    }

    refs.sort_by(|a, b| {
        b.is_head
            .cmp(&a.is_head)
            .then_with(|| a.is_tag.cmp(&b.is_tag))
            .then_with(|| a.name.cmp(&b.name))
    });
    refs
}

/// Extracts `__PAWSH_HOME__=/...` from [`REMOTE_ENV_PROBE_SCRIPT`] stdout if present.
pub fn parse_remote_env_home(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        if let Some(val) = line.trim().strip_prefix("__PAWSH_HOME__=") {
            let trimmed = val.trim();
            if trimmed.starts_with('/') {
                return Some(normalize_absolute_posix(trimmed));
            }
        }
    }
    None
}

/// Runs [`REMOTE_ENV_PROBE_SCRIPT`] on an independent exec channel (zero PTY impact).
pub async fn probe_remote_env(
    runner: &dyn RemoteCommandRunner,
    session_id: SessionId,
    timeout: Duration,
) -> Result<String, TransportError> {
    runner
        .exec(session_id, REMOTE_ENV_PROBE_SCRIPT, timeout)
        .await
}

/// Lists a remote directory via [`RemoteCommandRunner::exec`] (`ls -1ApL`), serving as a fast
/// symlink-aware fallback when SFTP is unavailable.
pub async fn list_remote_dir_via_exec(
    runner: &dyn RemoteCommandRunner,
    session_id: SessionId,
    dir: &str,
    timeout: Duration,
) -> Result<Vec<RemoteCachedEntry>, TransportError> {
    let cmd = build_remote_ls_command(dir);
    let stdout = runner.exec(session_id, &cmd, timeout).await?;
    Ok(parse_remote_ls_output(&stdout))
}

/// Probes remote git branches and tags in `cwd` via [`RemoteCommandRunner::exec`].
pub async fn probe_remote_git_refs(
    runner: &dyn RemoteCommandRunner,
    session_id: SessionId,
    cwd: &str,
    timeout: Duration,
) -> Result<Vec<RemoteGitRef>, TransportError> {
    let cmd = build_remote_git_refs_command(cwd);
    let stdout = runner.exec(session_id, &cmd, timeout).await?;
    Ok(parse_remote_git_refs_output(&stdout))
}

// ---------------------------------------------------------------------------
// Remote POSIX Path Helpers
// ---------------------------------------------------------------------------

/// Returns `true` when `token` looks like a remote POSIX path (or `expect_path_arg` is set).
///
/// Rejects CLI flags (unless `after_double_dash == true`), URLs, `user@host:path` SSH specs,
/// prompt brackets, and Windows drive paths.
pub fn should_suggest_remote_paths(token: &str, expect_path_arg: bool) -> bool {
    should_suggest_remote_paths_in_context(token, expect_path_arg, false)
}

/// Variant of [`should_suggest_remote_paths`] allowing dash-prefixed filenames after `--`.
pub fn should_suggest_remote_paths_in_context(
    token: &str,
    expect_path_arg: bool,
    after_double_dash: bool,
) -> bool {
    if (!after_double_dash && token.starts_with('-'))
        || token.contains("://")
        || (token.contains('@') && token.contains(':'))
        || token.starts_with('[')
        || token.starts_with('(')
        || has_windows_drive_prefix(token)
    {
        return false;
    }
    if token.starts_with("./")
        || token.starts_with("../")
        || token.starts_with('/')
        || token.starts_with("~/")
        || token == "~"
        || token == "."
        || token == ".."
    {
        return true;
    }
    if token.contains('/') && !token.contains(['?', '*', '[', ']', '<', '>', '|']) {
        return true;
    }
    expect_path_arg
}

fn has_windows_drive_prefix(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/')
}

/// Normalizes a remote POSIX directory path (`"/"`, `"/srv/app"`, `"~"`, `"~/proj"`), collapsing
/// redundant slashes and resolving `.` / `..`.
///
/// Returns `None` for empty strings or non-POSIX paths (such as Windows drive paths `C:\...`).
pub fn normalize_remote_dir(raw: &str, remote_home: Option<&str>) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with('/') {
        return Some(normalize_absolute_posix(trimmed));
    }

    if trimmed == "~" || trimmed.starts_with("~/") {
        let rest = trimmed.strip_prefix("~/").unwrap_or("");
        if let Some(home) = remote_home.map(str::trim).filter(|h| h.starts_with('/')) {
            let combined = if rest.is_empty() {
                home.to_string()
            } else {
                format!("{home}/{rest}")
            };
            return Some(normalize_absolute_posix(&combined));
        }

        let mut stack: Vec<&str> = Vec::new();
        for seg in rest.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    stack.pop();
                }
                other => stack.push(other),
            }
        }
        return Some(if stack.is_empty() {
            "~".to_string()
        } else {
            format!("~/{}", stack.join("/"))
        });
    }

    None
}

fn normalize_absolute_posix(path: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    if stack.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", stack.join("/"))
    }
}

fn split_posix_dir_and_query(s: &str) -> (&str, &str) {
    if let Some(pos) = s.rfind('/') {
        (&s[..=pos], &s[pos + 1..])
    } else {
        ("", s)
    }
}

/// Splits a remote POSIX path token into `(remote_dir, display_prefix, query_segment)`.
///
/// - Absolute (`/...`) and home-relative (`~`, `~/...`) tokens resolve even when `remote_cwd` is unknown.
/// - Relative tokens (`./...`, `../...`, `sub/...`, `""`) resolve against `remote_cwd`.
/// - Non-POSIX `remote_cwd` strings (e.g. local Windows paths) are safely rejected.
pub fn split_remote_path_token(
    token: &str,
    remote_cwd: Option<&str>,
    remote_home: Option<&str>,
) -> Option<RemotePathSplit> {
    if token.is_empty() {
        let remote_dir = normalize_remote_dir(remote_cwd?, remote_home)?;
        return Some(RemotePathSplit {
            remote_dir,
            display_prefix: String::new(),
            query_segment: String::new(),
        });
    }

    if token == "~" {
        let remote_dir = normalize_remote_dir("~", remote_home)?;
        return Some(RemotePathSplit {
            remote_dir,
            display_prefix: "~/".to_string(),
            query_segment: String::new(),
        });
    }

    if let Some(after_tilde) = token.strip_prefix("~/") {
        let (dir_rel, query) = split_posix_dir_and_query(after_tilde);
        let raw_dir = if dir_rel.is_empty() {
            "~".to_string()
        } else {
            format!("~/{dir_rel}")
        };
        let remote_dir = normalize_remote_dir(&raw_dir, remote_home)?;
        return Some(RemotePathSplit {
            remote_dir,
            display_prefix: format!("~/{dir_rel}"),
            query_segment: query.to_string(),
        });
    }

    if token.starts_with('/') {
        let (dir_part, query) = split_posix_dir_and_query(token);
        let remote_dir = normalize_remote_dir(dir_part, remote_home)?;
        return Some(RemotePathSplit {
            remote_dir,
            display_prefix: dir_part.to_string(),
            query_segment: query.to_string(),
        });
    }

    // Relative path: resolve strictly against remote CWD (never local process CWD).
    let base = normalize_remote_dir(remote_cwd?, remote_home)?;
    let (dir_part, query) = split_posix_dir_and_query(token);
    let combined = if dir_part.is_empty() {
        base
    } else {
        format!("{base}/{dir_part}")
    };
    let remote_dir = normalize_remote_dir(&combined, remote_home)?;
    Some(RemotePathSplit {
        remote_dir,
        display_prefix: dir_part.to_string(),
        query_segment: query.to_string(),
    })
}

// ---------------------------------------------------------------------------
// In-flight Fetch & SFTP Session Management
// ---------------------------------------------------------------------------

struct CachedSftpClient {
    epoch: u64,
    client: Arc<SftpClient>,
}

#[derive(Debug)]
struct InFlightPathFetch {
    request_id: u64,
    dir_path: String,
    cancel: TransferCancelToken,
    cancel_notify: Arc<tokio::sync::Notify>,
}

#[derive(Debug)]
enum RemoteHistoryLoadState {
    Loading {
        cancel: TransferCancelToken,
        cancel_notify: Arc<tokio::sync::Notify>,
    },
    Loaded,
    Failed {
        at: Instant,
        epoch: u64,
    },
}

/// Thread-safe coordinator for remote SSH IntelliSense: SFTP client pool, debounced TTL path
/// cache, tracked remote CWDs, and opt-in per-session isolated remote shell history.
pub struct RemoteIntelliSenseProvider {
    path_cache: Arc<RemotePathCache>,
    debounce: Duration,
    session_registry: RwLock<Arc<SshSessionRegistry>>,
    runtime_handle: RwLock<Option<tokio::runtime::Handle>>,
    services_synced: AtomicBool,
    fallback_runtime: OnceLock<tokio::runtime::Runtime>,
    /// Per-session lazily opened SFTP client guarded by an async mutex so only one channel opens
    /// per reconnect epoch while concurrent RPCs share `Arc<SftpClient>` lock-free.
    sftp_slots: Mutex<HashMap<SessionId, Arc<tokio::sync::Mutex<Option<CachedSftpClient>>>>>,
    /// Per-session backoff after an SFTP open failure on a given epoch.
    sftp_backoff: Mutex<HashMap<SessionId, (u64, Instant)>>,
    /// At most one active path listing fetch per session; new directories supersede & cancel prior ones.
    in_flight_paths: Mutex<HashMap<SessionId, InFlightPathFetch>>,
    next_request_id: AtomicU64,
    /// Tracked live remote CWD per session from `HostEvent::SessionCwdUpdated` / `CwdChanged`.
    session_cwds: RwLock<HashMap<SessionId, Arc<str>>>,
    /// Discovered remote `$HOME` per session (resolved when `~` is listed over SFTP).
    session_homes: RwLock<HashMap<SessionId, Arc<str>>>,
    /// Sessions where a directory-changing command (`cd`/`pushd`/`popd`) ran without OSC 7 or
    /// POSIX prompt CWD, disabling the initial login `"~"` fallback to avoid stale home listings.
    cd_seen_without_cwd: Mutex<HashSet<SessionId>>,
    /// Per-session isolated remote shell history stores.
    remote_histories: RwLock<HashMap<SessionId, HistoryStore>>,
    /// Per-session remote shell history load lifecycle state.
    history_states: Mutex<HashMap<SessionId, RemoteHistoryLoadState>>,
    remote_history_rev: AtomicU64,
    /// Optional `RemoteCommandRunner` resolved from [`ServiceRegistry`] for zero-PTY exec probes.
    command_runner: RwLock<Option<Arc<dyn RemoteCommandRunner>>>,
    /// Bounded LRU + TTL cache for remote git branches/tags probed over exec channels.
    remote_git_cache: RwLock<HashMap<RemoteCacheKey, CachedRemoteGitRefs>>,
    remote_git_access_clock: AtomicU64,
    remote_git_rev: AtomicU64,
    /// Deduplication set for currently executing remote git ref probes.
    in_flight_git: Mutex<HashSet<RemoteCacheKey>>,
    /// Deduplication set for currently executing remote environment probes.
    in_flight_env_probes: Mutex<HashSet<SessionId>>,
    /// Backoff timestamps after failed remote environment probes.
    env_probe_backoff: Mutex<HashMap<SessionId, Instant>>,
}

impl Default for RemoteIntelliSenseProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteIntelliSenseProvider {
    pub fn new() -> Self {
        Self::with_session_registry(Arc::clone(SshSessionRegistry::global()))
    }

    /// Creates a provider backed by an injectable [`SshSessionRegistry`] (ideal for unit tests).
    pub fn with_session_registry(session_registry: Arc<SshSessionRegistry>) -> Self {
        Self::with_options(
            session_registry,
            DEFAULT_REMOTE_CACHE_MAX_ENTRIES,
            DEFAULT_REMOTE_FETCH_DEBOUNCE,
        )
    }

    /// Creates a provider with custom cache capacity and debounce delay.
    pub fn with_options(
        session_registry: Arc<SshSessionRegistry>,
        max_cache_entries: usize,
        debounce: Duration,
    ) -> Self {
        Self {
            path_cache: Arc::new(RemotePathCache::new(max_cache_entries)),
            debounce,
            session_registry: RwLock::new(session_registry),
            runtime_handle: RwLock::new(None),
            services_synced: AtomicBool::new(false),
            fallback_runtime: OnceLock::new(),
            sftp_slots: Mutex::new(HashMap::new()),
            sftp_backoff: Mutex::new(HashMap::new()),
            in_flight_paths: Mutex::new(HashMap::new()),
            next_request_id: AtomicU64::new(0),
            session_cwds: RwLock::new(HashMap::new()),
            session_homes: RwLock::new(HashMap::new()),
            cd_seen_without_cwd: Mutex::new(HashSet::new()),
            remote_histories: RwLock::new(HashMap::new()),
            history_states: Mutex::new(HashMap::new()),
            remote_history_rev: AtomicU64::new(0),
            command_runner: RwLock::new(None),
            remote_git_cache: RwLock::new(HashMap::new()),
            remote_git_access_clock: AtomicU64::new(0),
            remote_git_rev: AtomicU64::new(0),
            in_flight_git: Mutex::new(HashSet::new()),
            in_flight_env_probes: Mutex::new(HashSet::new()),
            env_probe_backoff: Mutex::new(HashMap::new()),
        }
    }

    /// Syncs Core's shared `AsyncRuntimeService`, `pawsh.ssh`'s `SshSessionRegistry`, and
    /// `RemoteCommandRunner` from [`ServiceRegistry`].
    pub fn sync_services(&self, services: &ServiceRegistry) {
        if self.runtime_handle.read().is_none()
            && let Some(async_svc) = services.get::<AsyncRuntimeService>()
        {
            *self.runtime_handle.write() = Some(async_svc.handle().clone());
        }
        if let Some(reg) = services.get::<SshSessionRegistry>() {
            let same = Arc::ptr_eq(&self.session_registry.read(), &reg);
            if !same {
                *self.session_registry.write() = reg;
            }
        }
        if let Some(runner) = services.get::<Arc<dyn RemoteCommandRunner>>() {
            *self.command_runner.write() = Some(Arc::clone(&*runner));
        }
        self.services_synced.store(true, Ordering::Release);
    }

    /// Explicitly injects a [`RemoteCommandRunner`] (useful for unit tests and decoupled wiring).
    pub fn set_command_runner(&self, runner: Arc<dyn RemoteCommandRunner>) {
        *self.command_runner.write() = Some(runner);
    }

    /// Returns the currently synced [`RemoteCommandRunner`], if registered.
    pub fn command_runner(&self) -> Option<Arc<dyn RemoteCommandRunner>> {
        self.command_runner.read().clone()
    }

    /// Returns `true` when `RemoteCommandRunner` is available and supports `session_id`.
    pub fn has_remote_exec(&self, session_id: SessionId) -> bool {
        self.command_runner
            .read()
            .as_ref()
            .is_some_and(|r| r.supports_session(session_id))
    }

    #[inline]
    pub fn git_cache_revision(&self) -> u64 {
        self.remote_git_rev.load(Ordering::Acquire)
    }

    /// Lock-free fast-path wrapper around [`Self::sync_services`] for hot render & input hooks.
    #[inline]
    pub fn sync_services_if_needed(&self, services: &ServiceRegistry) {
        if !self.services_synced.load(Ordering::Acquire) {
            self.sync_services(services);
        }
    }

    /// Marks cached services stale so the next render/input hook re-queries [`ServiceRegistry`]
    /// (e.g. when `pawsh.ssh` is enabled live at runtime).
    #[inline]
    pub fn invalidate_services_sync(&self) {
        self.services_synced.store(false, Ordering::Release);
    }

    /// Returns the synced Core Tokio runtime handle, if available (without lazily spinning up
    /// a fallback runtime).
    #[inline]
    pub fn runtime_handle_if_synced(&self) -> Option<tokio::runtime::Handle> {
        self.runtime_handle.read().clone()
    }

    /// Explicitly binds a Tokio runtime handle (useful in async tests).
    pub fn set_runtime_handle(&self, handle: tokio::runtime::Handle) {
        *self.runtime_handle.write() = Some(handle);
    }

    /// Resolves a Tokio runtime handle from `AsyncRuntimeService`, ambient runtime, or a lazy fallback.
    pub fn tokio_handle(&self) -> tokio::runtime::Handle {
        if let Some(handle) = self.runtime_handle.read().as_ref() {
            return handle.clone();
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            return handle;
        }
        self.fallback_runtime
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_all()
                    .thread_name("pawsh-intellisense-ssh")
                    .build()
                    .expect("build fallback IntelliSense SSH Tokio runtime")
            })
            .handle()
            .clone()
    }

    #[inline]
    pub fn path_cache(&self) -> &Arc<RemotePathCache> {
        &self.path_cache
    }

    #[inline]
    pub fn path_cache_revision(&self) -> u64 {
        self.path_cache.revision()
    }

    #[inline]
    pub fn history_revision(&self) -> u64 {
        self.remote_history_rev.load(Ordering::Acquire)
    }

    /// Returns `true` if `session_id` currently has a connected live SSH session in the registry.
    pub fn has_connected_session(&self, session_id: SessionId) -> bool {
        let reg = self.session_registry.read();
        reg.get(session_id).is_some_and(|live| live.is_connected())
    }

    /// Returns the current reconnect epoch of a live connected SSH session, if available.
    pub fn session_epoch(&self, session_id: SessionId) -> Option<u64> {
        let reg = self.session_registry.read();
        reg.get(session_id)
            .filter(pawsh_ssh::LiveSshSession::is_connected)
            .map(|live| live.epoch())
    }

    /// Returns all currently connected live SSH session IDs from the synced [`SshSessionRegistry`].
    pub fn connected_session_ids(&self) -> Vec<SessionId> {
        let reg = self.session_registry.read();
        reg.list()
            .into_iter()
            .filter(pawsh_ssh::LiveSshSession::is_connected)
            .map(|live| live.session_id())
            .collect()
    }

    /// Lazily kicks off remote shell history loading for every currently connected SSH session.
    pub fn ensure_remote_history_loading_all_connected(
        self: &Arc<Self>,
        notify: Option<&Arc<tokio::sync::Notify>>,
    ) {
        for sid in self.connected_session_ids() {
            self.ensure_remote_history_loading(sid, notify.cloned());
        }
    }

    // -----------------------------------------------------------------------
    // Tracked Remote CWD & Home
    // -----------------------------------------------------------------------

    /// Records that a user submitted `command` in remote `session_id` so the initial login `"~"`
    /// fallback is retired if the user executes `cd`/`pushd`/`popd` on a server lacking OSC 7 and
    /// POSIX prompt paths.
    pub fn note_remote_command_submitted(&self, session_id: SessionId, command: &str) {
        if command_changes_directory(command) {
            self.cd_seen_without_cwd.lock().insert(session_id);
        }
    }

    /// Updates tracked remote CWD for `session_id` and marks its cached path entries stale.
    pub fn update_session_cwd(&self, session_id: SessionId, cwd: &str) {
        let trimmed = cwd.trim();
        if trimmed.is_empty() {
            return;
        }
        self.cd_seen_without_cwd.lock().remove(&session_id);
        let changed = {
            let mut guard = self.session_cwds.write();
            let same = guard
                .get(&session_id)
                .is_some_and(|prev| prev.as_ref() == trimmed);
            if same {
                false
            } else {
                guard.insert(session_id, Arc::from(trimmed));
                true
            }
        };
        if changed {
            self.path_cache.mark_session_stale(session_id);
        }
    }

    /// Updates tracked remote CWD from a structured `OSC 7` [`SessionCwdUpdate`].
    pub fn update_session_cwd_from_event(&self, update: &SessionCwdUpdate) {
        self.update_session_cwd(update.session_id, &update.cwd);
    }

    /// Returns the last tracked remote CWD for `session_id`, if any.
    pub fn session_cwd(&self, session_id: SessionId) -> Option<Arc<str>> {
        self.session_cwds.read().get(&session_id).cloned()
    }

    /// Records the resolved absolute remote home directory for `session_id` (e.g. `"/home/ops"`).
    pub fn set_session_home(&self, session_id: SessionId, home: &str) {
        let trimmed = home.trim();
        if trimmed.starts_with('/') {
            let normalized = normalize_absolute_posix(trimmed);
            self.session_homes
                .write()
                .insert(session_id, Arc::from(normalized.as_str()));
        }
    }

    /// Returns the discovered remote home directory for `session_id`, if known.
    pub fn session_home(&self, session_id: SessionId) -> Option<Arc<str>> {
        self.session_homes.read().get(&session_id).cloned()
    }

    /// Directly seeds remote directory entries into the cache for `session_id` (normalizing `dir_path`).
    pub fn seed_dir_entries(
        &self,
        session_id: SessionId,
        dir_path: &str,
        entries: Vec<RemoteCompletionEntry>,
        ttl: Duration,
    ) {
        let home = self.session_home(session_id);
        let key_dir = normalize_remote_dir(dir_path, home.as_deref())
            .unwrap_or_else(|| dir_path.trim().to_string());
        let cached: Vec<RemoteCachedEntry> =
            entries.into_iter().map(RemoteCachedEntry::from).collect();
        self.path_cache.insert(session_id, key_dir, cached, ttl);
    }

    // -----------------------------------------------------------------------
    // Remote Directory Lookup & Debounced Background Fetch
    // -----------------------------------------------------------------------

    /// Non-blocking remote directory lookup backed strictly by [`RemotePathCache`].
    ///
    /// - Never touches the local filesystem.
    /// - On `CacheLookup::Fresh`, returns cached entries immediately with zero I/O.
    /// - On `CacheLookup::Stale`, returns cached entries immediately AND schedules an async refresh
    ///   when `allow_bg_fetch == true`.
    /// - On `CacheLookup::Miss`, schedules an async debounced SFTP fetch when `allow_bg_fetch == true`
    ///   and returns an empty entry slice so GPUI never stalls.
    pub fn lookup_dir_entries(
        self: &Arc<Self>,
        session_id: SessionId,
        token: &str,
        cursor_cwd: Option<&str>,
        ttl: Duration,
        allow_bg_fetch: bool,
        notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> Option<RemoteDirLookup> {
        let tracked_cwd = self.session_cwd(session_id);
        let explicit_cwd = cursor_cwd
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .or(tracked_cwd.as_deref());
        // On fresh SSH sessions without OSC 7 or a POSIX path in the prompt (e.g. `bash-5.2$ `),
        // the login shell starts in `$HOME` (`~`) until the user changes directory.
        let initial_home_fallback = if explicit_cwd.is_none()
            && self.has_connected_session(session_id)
            && !self.cd_seen_without_cwd.lock().contains(&session_id)
        {
            Some("~")
        } else {
            None
        };
        let effective_cwd = explicit_cwd.or(initial_home_fallback);
        let home = self.session_home(session_id);
        let split = split_remote_path_token(token, effective_cwd, home.as_deref())?;

        let (entries, needs_fetch) =
            match self.path_cache.lookup(session_id, &split.remote_dir, ttl) {
                CacheLookup::Fresh(cached) => (cached, false),
                CacheLookup::Stale(cached) => (cached, true),
                CacheLookup::Miss => (Arc::from([]), true),
            };

        if needs_fetch && allow_bg_fetch {
            self.schedule_sftp_dir_fetch(
                session_id,
                split.remote_dir.clone(),
                ttl,
                notify.cloned(),
            );
        }

        Some(RemoteDirLookup {
            remote_dir: split.remote_dir,
            display_prefix: split.display_prefix,
            query_segment: split.query_segment,
            entries,
        })
    }

    /// Reserves an in-flight fetch slot for `(session_id, dir_path)`.
    ///
    /// - Returns `None` if an identical `(session_id, dir_path)` fetch is already in flight
    ///   (deduplication).
    /// - Cancels any superseded in-flight fetch for `session_id` pointing to a different directory
    ///   before issuing a fresh `(request_id, TransferCancelToken, cancel_notify)`.
    fn reserve_path_fetch_slot(
        &self,
        session_id: SessionId,
        dir_path: &str,
    ) -> Option<(u64, TransferCancelToken, Arc<tokio::sync::Notify>)> {
        let mut guard = self.in_flight_paths.lock();
        if let Some(existing) = guard.get(&session_id) {
            if existing.dir_path == dir_path && !existing.cancel.is_cancelled() {
                return None;
            }
            existing.cancel.cancel();
            existing.cancel_notify.notify_waiters();
        }
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed) + 1;
        let cancel = TransferCancelToken::new();
        let cancel_notify = Arc::new(tokio::sync::Notify::new());
        guard.insert(
            session_id,
            InFlightPathFetch {
                request_id,
                dir_path: dir_path.to_string(),
                cancel: cancel.clone(),
                cancel_notify: Arc::clone(&cancel_notify),
            },
        );
        Some((request_id, cancel, cancel_notify))
    }

    fn finish_path_fetch_slot(&self, session_id: SessionId, request_id: u64) {
        let mut guard = self.in_flight_paths.lock();
        if guard
            .get(&session_id)
            .is_some_and(|req| req.request_id == request_id)
        {
            guard.remove(&session_id);
        }
    }

    /// Returns the currently in-flight remote directory path for `session_id`, if any.
    pub fn in_flight_dir(&self, session_id: SessionId) -> Option<String> {
        self.in_flight_paths
            .lock()
            .get(&session_id)
            .filter(|req| !req.cancel.is_cancelled())
            .map(|req| req.dir_path.clone())
    }

    /// Schedules a debounced, cancellable remote directory listing using a live SFTP client,
    /// falling back cleanly to [`RemoteCommandRunner::exec`] (`ls -1ApL`) when SFTP is unavailable.
    fn schedule_sftp_dir_fetch(
        self: &Arc<Self>,
        session_id: SessionId,
        dir_path: String,
        ttl: Duration,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) {
        let has_exec = self.has_remote_exec(session_id);
        if !self.has_connected_session(session_id) && !has_exec {
            return;
        }
        let provider = Arc::clone(self);
        self.schedule_dir_fetch_with_loader(
            session_id,
            dir_path,
            ttl,
            notify,
            move |dir, cancel| {
                let provider = Arc::clone(&provider);
                async move {
                    if let Some((epoch, sftp)) = provider.get_or_open_sftp(session_id).await {
                        let opts = RemoteDirListOptions {
                            max_entries: DEFAULT_COMPLETION_MAX_ENTRIES,
                            include_hidden: true,
                            prefix_filter: None,
                        };
                        match tokio::time::timeout(
                            SFTP_LIST_TIMEOUT,
                            list_remote_dir_entries(&sftp, &dir, &opts, &cancel),
                        )
                        .await
                        {
                            Ok(Ok(listing)) => return Ok(listing),
                            Ok(Err(err))
                                if err.is_not_found()
                                    || err.is_permission_denied()
                                    || matches!(err, SftpError::Cancelled) =>
                            {
                                return Err(err);
                            }
                            Ok(Err(err)) => {
                                if matches!(
                                    err,
                                    SftpError::Closed
                                        | SftpError::Transport(_)
                                        | SftpError::Protocol(_)
                                ) {
                                    provider.invalidate_sftp_client(session_id, epoch).await;
                                }
                                tracing::debug!(
                                    session = session_id.as_u64(),
                                    dir = %dir,
                                    %err,
                                    "SFTP dir listing failed; trying RemoteCommandRunner fallback"
                                );
                            }
                            Err(_) => {
                                tracing::debug!(
                                    session = session_id.as_u64(),
                                    dir = %dir,
                                    "remote IntelliSense SFTP directory listing timed out"
                                );
                            }
                        }
                    }

                    // Fallback: read-only `ls -1ApL` over `RemoteCommandRunner::exec`.
                    if !cancel.is_cancelled()
                        && let Some(runner) = provider.command_runner()
                        && runner.supports_session(session_id)
                        && let Ok(entries) = list_remote_dir_via_exec(
                            runner.as_ref(),
                            session_id,
                            &dir,
                            DEFAULT_REMOTE_EXEC_TIMEOUT,
                        )
                        .await
                    {
                        let comp_entries = entries
                            .into_iter()
                            .map(|e| {
                                let full_path = if dir == "/" {
                                    format!("/{}", e.name)
                                } else {
                                    format!("{dir}/{}", e.name)
                                };
                                RemoteCompletionEntry {
                                    name: e.name,
                                    full_path,
                                    is_dir: e.is_dir,
                                    is_symlink: e.is_symlink,
                                    is_hidden: e.is_hidden,
                                    size: 0,
                                    permissions: if e.is_dir { 0o755 } else { 0o644 },
                                }
                            })
                            .collect();
                        return Ok(RemoteDirListing {
                            dir_path: dir,
                            entries: comp_entries,
                            truncated: false,
                        });
                    }

                    Err(SftpError::Closed)
                }
            },
        );
    }

    /// Schedules an explicit [`RemoteCommandRunner::exec`]-backed debounced directory listing for
    /// `session_id` and populates [`RemotePathCache`] on completion.
    pub fn schedule_exec_dir_fetch(
        self: &Arc<Self>,
        session_id: SessionId,
        dir_path: String,
        ttl: Duration,
        runner: Option<Arc<dyn RemoteCommandRunner>>,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) -> bool {
        let Some(active_runner) = runner.or_else(|| self.command_runner()) else {
            return false;
        };
        if !active_runner.supports_session(session_id) {
            return false;
        }
        self.schedule_dir_fetch_with_loader(
            session_id,
            dir_path,
            ttl,
            notify,
            move |dir, cancel| async move {
                if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }
                match list_remote_dir_via_exec(
                    active_runner.as_ref(),
                    session_id,
                    &dir,
                    DEFAULT_REMOTE_EXEC_TIMEOUT,
                )
                .await
                {
                    Ok(entries) => {
                        let comp_entries = entries
                            .into_iter()
                            .map(|e| {
                                let full_path = if dir == "/" {
                                    format!("/{}", e.name)
                                } else {
                                    format!("{dir}/{}", e.name)
                                };
                                RemoteCompletionEntry {
                                    name: e.name,
                                    full_path,
                                    is_dir: e.is_dir,
                                    is_symlink: e.is_symlink,
                                    is_hidden: e.is_hidden,
                                    size: 0,
                                    permissions: if e.is_dir { 0o755 } else { 0o644 },
                                }
                            })
                            .collect();
                        Ok(RemoteDirListing {
                            dir_path: dir,
                            entries: comp_entries,
                            truncated: false,
                        })
                    }
                    Err(_) => Err(SftpError::Closed),
                }
            },
        )
    }

    // -----------------------------------------------------------------------
    // Remote Environment & Git Ref Probing via RemoteCommandRunner
    // -----------------------------------------------------------------------

    /// Schedules a non-blocking, deduplicated one-shot [`REMOTE_ENV_PROBE_SCRIPT`] probe over
    /// [`RemoteCommandRunner::exec`] (zero PTY pollution).
    ///
    /// Automatically updates `session_home` from `__PAWSH_HOME__`, delivers raw probe stdout to
    /// `on_output`, and signals `notify` when complete.
    pub fn schedule_remote_env_probe<F>(
        self: &Arc<Self>,
        session_id: SessionId,
        runner: Option<Arc<dyn RemoteCommandRunner>>,
        notify: Option<Arc<tokio::sync::Notify>>,
        on_output: F,
    ) -> bool
    where
        F: FnOnce(String) + Send + 'static,
    {
        let Some(active_runner) = runner.or_else(|| self.command_runner()) else {
            return false;
        };
        if !active_runner.supports_session(session_id) {
            return false;
        }
        if let Some(failed_at) = self.env_probe_backoff.lock().get(&session_id)
            && failed_at.elapsed() < REMOTE_PROBE_ERROR_BACKOFF
        {
            return false;
        }
        if !self.in_flight_env_probes.lock().insert(session_id) {
            return false;
        }

        let provider = Arc::clone(self);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            let res = probe_remote_env(
                active_runner.as_ref(),
                session_id,
                DEFAULT_REMOTE_EXEC_TIMEOUT,
            )
            .await;
            provider.in_flight_env_probes.lock().remove(&session_id);

            match res {
                Ok(stdout) => {
                    provider.env_probe_backoff.lock().remove(&session_id);
                    if let Some(home) = parse_remote_env_home(&stdout) {
                        provider.set_session_home(session_id, &home);
                    }
                    on_output(stdout);
                    if let Some(n) = notify {
                        n.notify_one();
                    }
                }
                Err(err) => {
                    provider
                        .env_probe_backoff
                        .lock()
                        .insert(session_id, Instant::now());
                    tracing::debug!(
                        session = session_id.as_u64(),
                        %err,
                        "remote IntelliSense environment probe failed"
                    );
                }
            }
        });
        true
    }

    /// Seeds cached remote git refs directly for `(session_id, cwd)` (ideal for tests).
    pub fn seed_remote_git_refs(
        &self,
        session_id: SessionId,
        cwd: &str,
        refs: Vec<RemoteGitRef>,
    ) {
        let home = self.session_home(session_id);
        let normalized = normalize_remote_dir(cwd, home.as_deref())
            .unwrap_or_else(|| cwd.trim().to_string());
        self.insert_remote_git_refs(session_id, normalized, refs, Instant::now());
    }

    /// Non-blocking TTL-cached lookup of remote git branches & tags for `(session_id, cwd)`.
    ///
    /// Serves cached entries within [`DEFAULT_REMOTE_GIT_TTL`] (10s) immediately and dispatches
    /// a coalesced background [`probe_remote_git_refs`] call via [`RemoteCommandRunner`] on miss.
    pub fn lookup_remote_git_refs(
        self: &Arc<Self>,
        session_id: SessionId,
        cursor_cwd: Option<&str>,
        allow_bg_fetch: bool,
        notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> (Arc<[RemoteGitRef]>, bool) {
        let tracked_cwd = self.session_cwd(session_id);
        let raw_cwd = cursor_cwd
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .or(tracked_cwd.as_deref());
        let Some(raw_cwd) = raw_cwd else {
            return (Arc::from([]), false);
        };
        let home = self.session_home(session_id);
        let Some(remote_cwd) = normalize_remote_dir(raw_cwd, home.as_deref()) else {
            return (Arc::from([]), false);
        };
        let key = RemoteCacheKey {
            session_id,
            dir_path: remote_cwd.clone(),
        };

        let now = Instant::now();
        let stale_window = DEFAULT_REMOTE_GIT_TTL.saturating_mul(3);
        let (cached_refs, needs_fetch) = {
            let guard = self.remote_git_cache.read();
            if let Some(entry) = guard.get(&key) {
                let tick = self.remote_git_access_clock.fetch_add(1, Ordering::Relaxed) + 1;
                entry.last_access.store(tick, Ordering::Relaxed);
                let age = now.duration_since(entry.fetched_at);
                if age <= DEFAULT_REMOTE_GIT_TTL {
                    return (Arc::clone(&entry.refs), false);
                }
                if age <= stale_window {
                    (Arc::clone(&entry.refs), true)
                } else {
                    (Arc::from([]), true)
                }
            } else {
                (Arc::from([]), true)
            }
        };

        if needs_fetch && allow_bg_fetch {
            let scheduled = self.schedule_remote_git_probe(
                session_id,
                remote_cwd,
                None,
                notify.cloned(),
            );
            return (cached_refs, scheduled);
        }

        (cached_refs, false)
    }

    /// Schedules a background remote git branch/tag probe over [`RemoteCommandRunner::exec`].
    pub fn schedule_remote_git_probe(
        self: &Arc<Self>,
        session_id: SessionId,
        remote_cwd: String,
        runner: Option<Arc<dyn RemoteCommandRunner>>,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) -> bool {
        let Some(active_runner) = runner.or_else(|| self.command_runner()) else {
            return false;
        };
        if !active_runner.supports_session(session_id) {
            return false;
        }
        let key = RemoteCacheKey {
            session_id,
            dir_path: remote_cwd.clone(),
        };
        if !self.in_flight_git.lock().insert(key.clone()) {
            return true;
        }

        let provider = Arc::clone(self);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            let res = probe_remote_git_refs(
                active_runner.as_ref(),
                session_id,
                &remote_cwd,
                DEFAULT_REMOTE_EXEC_TIMEOUT,
            )
            .await;
            provider.in_flight_git.lock().remove(&key);

            match res {
                Ok(refs) => {
                    provider.insert_remote_git_refs(session_id, remote_cwd, refs, Instant::now());
                    if let Some(n) = notify {
                        n.notify_one();
                    }
                }
                Err(err) => {
                    tracing::debug!(
                        session = session_id.as_u64(),
                        cwd = %remote_cwd,
                        %err,
                        "remote IntelliSense git ref probe failed"
                    );
                }
            }
        });
        true
    }

    fn insert_remote_git_refs(
        &self,
        session_id: SessionId,
        remote_cwd: String,
        refs: Vec<RemoteGitRef>,
        now: Instant,
    ) {
        let key = RemoteCacheKey {
            session_id,
            dir_path: remote_cwd,
        };
        let arc_refs: Arc<[RemoteGitRef]> = Arc::from(refs);
        let tick = self.remote_git_access_clock.fetch_add(1, Ordering::Relaxed) + 1;
        let mut guard = self.remote_git_cache.write();
        if !guard.contains_key(&key) && guard.len() >= DEFAULT_REMOTE_GIT_CACHE_MAX_ENTRIES {
            let oldest = guard
                .iter()
                .min_by_key(|(_, v)| v.last_access.load(Ordering::Relaxed))
                .map(|(k, _)| k.clone());
            if let Some(evict) = oldest {
                guard.remove(&evict);
            }
        }
        let unchanged = guard
            .get(&key)
            .is_some_and(|prev| prev.refs == arc_refs);
        guard.insert(
            key,
            CachedRemoteGitRefs {
                fetched_at: now,
                last_access: AtomicU64::new(tick),
                refs: arc_refs,
            },
        );
        if !unchanged {
            self.remote_git_rev.fetch_add(1, Ordering::Release);
        }
    }

    /// Schedules a debounced, deduplicated, cooperatively cancellable async directory fetch
    /// backed by `loader` (shared by production SFTP fetching and deterministic async unit tests).
    pub fn schedule_dir_fetch_with_loader<F, Fut>(
        self: &Arc<Self>,
        session_id: SessionId,
        dir_path: String,
        ttl: Duration,
        notify: Option<Arc<tokio::sync::Notify>>,
        loader: F,
    ) -> bool
    where
        F: FnOnce(String, TransferCancelToken) -> Fut + Send + 'static,
        Fut: Future<Output = Result<RemoteDirListing, SftpError>> + Send + 'static,
    {
        let Some((request_id, cancel, cancel_notify)) =
            self.reserve_path_fetch_slot(session_id, &dir_path)
        else {
            return false;
        };

        let provider = Arc::clone(self);
        let debounce = self.debounce;
        let handle = self.tokio_handle();

        handle.spawn(async move {
            if !debounce.is_zero() {
                tokio::select! {
                    () = tokio::time::sleep(debounce) => {}
                    () = cancel_notify.notified() => {
                        provider.finish_path_fetch_slot(session_id, request_id);
                        return;
                    }
                }
            }
            if cancel.is_cancelled() {
                provider.finish_path_fetch_slot(session_id, request_id);
                return;
            }

            let result = loader(dir_path.clone(), cancel.clone()).await;
            provider.finish_path_fetch_slot(session_id, request_id);

            if cancel.is_cancelled() {
                return;
            }

            match result {
                Ok(listing) => {
                    provider.store_listing(session_id, &dir_path, listing, ttl);
                    if let Some(n) = notify {
                        n.notify_one();
                    }
                }
                Err(SftpError::Cancelled) => {}
                Err(err) if err.is_not_found() || err.is_permission_denied() => {
                    // Negative-cache nonexistent/unreadable directories for TTL to avoid RPC storms.
                    provider
                        .path_cache
                        .insert(session_id, dir_path, Vec::new(), ttl);
                }
                Err(err) => {
                    tracing::debug!(
                        session = session_id.as_u64(),
                        dir = %dir_path,
                        %err,
                        "remote IntelliSense directory fetch failed"
                    );
                }
            }
        });

        true
    }

    fn store_listing(
        &self,
        session_id: SessionId,
        requested_dir: &str,
        listing: RemoteDirListing,
        ttl: Duration,
    ) {
        let resolved = normalize_remote_dir(&listing.dir_path, None);
        if let Some(ref abs_dir) = resolved
            && abs_dir.starts_with('/')
        {
            if requested_dir == "~" {
                self.set_session_home(session_id, abs_dir);
            } else if let Some(rel) = requested_dir.strip_prefix("~/")
                && !rel.is_empty()
            {
                let suffix = format!("/{rel}");
                if let Some(home_prefix) = abs_dir.strip_suffix(&suffix)
                    && home_prefix.starts_with('/')
                {
                    self.set_session_home(session_id, home_prefix);
                }
            }
        }

        let entries: Vec<RemoteCachedEntry> = listing
            .entries
            .into_iter()
            .map(RemoteCachedEntry::from)
            .collect();

        // Store under the requested key so immediate re-lookups hit even before `~` normalization.
        self.path_cache
            .insert(session_id, requested_dir.to_string(), entries.clone(), ttl);

        // Also populate the canonical resolved directory key if distinct (e.g. `"~"` -> `"/home/ops"`).
        if let Some(abs_dir) = resolved
            && abs_dir != requested_dir
        {
            self.path_cache.insert(session_id, abs_dir, entries, ttl);
        }
    }

    async fn get_or_open_sftp(&self, session_id: SessionId) -> Option<(u64, Arc<SftpClient>)> {
        let live = {
            let reg = self.session_registry.read();
            reg.get(session_id)
        }?;
        if !live.is_connected() {
            return None;
        }
        let epoch = live.epoch();

        let slot = {
            let mut slots = self.sftp_slots.lock();
            Arc::clone(
                slots
                    .entry(session_id)
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(None))),
            )
        };

        let mut guard = slot.lock().await;
        if let Some(cached) = guard.as_ref()
            && cached.epoch == epoch
            && !cached.client.is_stale_epoch()
        {
            return Some((epoch, Arc::clone(&cached.client)));
        }

        // Respect error backoff for the same connection epoch.
        if let Some(&(failed_epoch, failed_at)) = self.sftp_backoff.lock().get(&session_id)
            && failed_epoch == epoch
            && failed_at.elapsed() < SFTP_ERROR_BACKOFF
        {
            return None;
        }

        match tokio::time::timeout(SFTP_OPEN_TIMEOUT, SftpClient::from_live_session(live)).await {
            Ok(Ok(client)) => {
                let arc_client = Arc::new(client);
                *guard = Some(CachedSftpClient {
                    epoch,
                    client: Arc::clone(&arc_client),
                });
                self.sftp_backoff.lock().remove(&session_id);
                Some((epoch, arc_client))
            }
            Ok(Err(err)) => {
                tracing::debug!(
                    session = session_id.as_u64(),
                    %err,
                    "failed to open SFTP channel for remote IntelliSense"
                );
                *guard = None;
                self.sftp_backoff
                    .lock()
                    .insert(session_id, (epoch, Instant::now()));
                None
            }
            Err(_) => {
                tracing::debug!(
                    session = session_id.as_u64(),
                    "opening SFTP channel for remote IntelliSense timed out"
                );
                *guard = None;
                self.sftp_backoff
                    .lock()
                    .insert(session_id, (epoch, Instant::now()));
                None
            }
        }
    }

    async fn invalidate_sftp_client(&self, session_id: SessionId, failed_epoch: u64) {
        let slot = self.sftp_slots.lock().get(&session_id).cloned();
        if let Some(slot) = slot {
            let mut guard = slot.lock().await;
            if guard
                .as_ref()
                .is_some_and(|cached| cached.epoch == failed_epoch)
            {
                *guard = None;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Opt-in Per-Session Remote Shell History
    // -----------------------------------------------------------------------

    /// Ingests parsed [`RemoteHistoryEntry`] records (newest-first, as returned by
    /// `pawsh_ssh::load_remote_shell_history`) into `session_id`'s isolated [`HistoryStore`].
    pub fn ingest_remote_history_entries(
        &self,
        session_id: SessionId,
        entries: &[RemoteHistoryEntry],
    ) {
        {
            let mut histories = self.remote_histories.write();
            let store = histories
                .entry(session_id)
                .or_insert_with(|| HistoryStore::new(DEFAULT_MAX_REMOTE_HISTORY_PER_SESSION));
            // Reverse newest-first loader output so newest commands receive highest `last_used_seq`.
            for entry in entries.iter().rev() {
                let single_line = normalize_remote_history_command(&entry.command);
                if !single_line.is_empty() {
                    store.record(&single_line);
                }
            }
        }
        self.history_states
            .lock()
            .insert(session_id, RemoteHistoryLoadState::Loaded);
        self.remote_history_rev.fetch_add(1, Ordering::Release);
    }

    /// Records a single interactively executed command into `session_id`'s isolated remote history.
    pub fn record_remote_command(&self, session_id: SessionId, command: &str) {
        let single_line = normalize_remote_history_command(command);
        if single_line.is_empty() {
            return;
        }
        {
            let mut histories = self.remote_histories.write();
            let store = histories
                .entry(session_id)
                .or_insert_with(|| HistoryStore::new(DEFAULT_MAX_REMOTE_HISTORY_PER_SESSION));
            store.record(&single_line);
        }
        self.remote_history_rev.fetch_add(1, Ordering::Release);
    }

    /// Invokes `f` with a read guard on `session_id`'s remote [`HistoryStore`], if populated.
    pub fn with_session_history<R>(
        &self,
        session_id: SessionId,
        f: impl FnOnce(&HistoryStore) -> R,
    ) -> Option<R> {
        let guard = self.remote_histories.read();
        guard.get(&session_id).map(f)
    }

    /// Number of remote history entries currently stored for `session_id`.
    pub fn session_history_len(&self, session_id: SessionId) -> usize {
        self.remote_histories
            .read()
            .get(&session_id)
            .map_or(0, HistoryStore::len)
    }

    /// Total number of remote history entries across all active remote sessions.
    pub fn total_remote_history_count(&self) -> usize {
        self.remote_histories
            .read()
            .values()
            .map(HistoryStore::len)
            .sum()
    }

    /// Lazily kicks off a bounded, read-only background SFTP fetch of remote shell history for
    /// `session_id` if connected and not yet loaded or in-flight.
    pub fn ensure_remote_history_loading(
        self: &Arc<Self>,
        session_id: SessionId,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) -> bool {
        let Some(epoch) = ({
            let reg = self.session_registry.read();
            reg.get(session_id)
                .filter(pawsh_ssh::LiveSshSession::is_connected)
                .map(|live| live.epoch())
        }) else {
            return false;
        };

        let (cancel, cancel_notify) = {
            let mut states = self.history_states.lock();
            match states.get(&session_id) {
                Some(RemoteHistoryLoadState::Loaded | RemoteHistoryLoadState::Loading { .. }) => {
                    return false;
                }
                Some(RemoteHistoryLoadState::Failed {
                    at,
                    epoch: failed_epoch,
                }) if *failed_epoch == epoch && at.elapsed() < SFTP_ERROR_BACKOFF => {
                    return false;
                }
                _ => {}
            }
            let cancel = TransferCancelToken::new();
            let cancel_notify = Arc::new(tokio::sync::Notify::new());
            states.insert(
                session_id,
                RemoteHistoryLoadState::Loading {
                    cancel: cancel.clone(),
                    cancel_notify: Arc::clone(&cancel_notify),
                },
            );
            (cancel, cancel_notify)
        };

        let provider = Arc::clone(self);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            let sftp_opt = tokio::select! {
                res = provider.get_or_open_sftp(session_id) => res,
                () = cancel_notify.notified() => None,
            };
            if cancel.is_cancelled() {
                return;
            }

            let Some((sftp_epoch, sftp)) = sftp_opt else {
                provider.record_history_load_failure(session_id, epoch);
                return;
            };

            let opts = RemoteHistoryOptions::default();
            let res = tokio::select! {
                out = tokio::time::timeout(
                    SFTP_HISTORY_TIMEOUT,
                    load_remote_shell_history(&sftp, &opts, &cancel),
                ) => out,
                () = cancel_notify.notified() => return,
            };

            if cancel.is_cancelled() {
                return;
            }

            match res {
                Ok(Ok(entries)) => {
                    let count = entries.len();
                    provider.ingest_remote_history_entries(session_id, &entries);
                    if let Some(n) = notify {
                        n.notify_one();
                    }
                    tracing::debug!(
                        session = session_id.as_u64(),
                        entries = count,
                        "ingested remote SSH shell history for intellisense"
                    );
                }
                Ok(Err(SftpError::Cancelled)) => {}
                Ok(Err(err)) => {
                    if matches!(
                        err,
                        SftpError::Closed | SftpError::Transport(_) | SftpError::Protocol(_)
                    ) {
                        provider
                            .invalidate_sftp_client(session_id, sftp_epoch)
                            .await;
                    }
                    provider.record_history_load_failure(session_id, sftp_epoch);
                    tracing::debug!(
                        session = session_id.as_u64(),
                        %err,
                        "failed to load remote SSH shell history"
                    );
                }
                Err(_) => {
                    provider.record_history_load_failure(session_id, sftp_epoch);
                    tracing::debug!(
                        session = session_id.as_u64(),
                        "remote SSH shell history load timed out"
                    );
                }
            }
        });

        true
    }

    fn record_history_load_failure(&self, session_id: SessionId, epoch: u64) {
        let mut states = self.history_states.lock();
        if matches!(
            states.get(&session_id),
            Some(RemoteHistoryLoadState::Loading { .. })
        ) {
            states.insert(
                session_id,
                RemoteHistoryLoadState::Failed {
                    at: Instant::now(),
                    epoch,
                },
            );
        }
    }

    /// Cancels in-flight remote history loads and clears all per-session remote histories.
    pub fn clear_all_remote_history(&self) {
        {
            let mut states = self.history_states.lock();
            for (_, state) in states.drain() {
                if let RemoteHistoryLoadState::Loading {
                    cancel,
                    cancel_notify,
                } = state
                {
                    cancel.cancel();
                    cancel_notify.notify_waiters();
                }
            }
        }
        let mut histories = self.remote_histories.write();
        if !histories.is_empty() {
            histories.clear();
            self.remote_history_rev.fetch_add(1, Ordering::Release);
        }
    }

    /// Clears path cache entries and cancels any in-flight remote directory fetches.
    pub fn clear_path_cache(&self) {
        let mut in_flight = self.in_flight_paths.lock();
        for (_, req) in in_flight.drain() {
            req.cancel.cancel();
            req.cancel_notify.notify_waiters();
        }
        drop(in_flight);
        self.path_cache.clear();
    }

    /// Cleans up all cached paths, SFTP handles, tracked CWD/home, and remote history for a closed session.
    pub fn handle_session_closed(&self, session_id: SessionId) {
        if let Some(req) = self.in_flight_paths.lock().remove(&session_id) {
            req.cancel.cancel();
            req.cancel_notify.notify_waiters();
        }
        if let Some(RemoteHistoryLoadState::Loading {
            cancel,
            cancel_notify,
        }) = self.history_states.lock().remove(&session_id)
        {
            cancel.cancel();
            cancel_notify.notify_waiters();
        }
        self.sftp_slots.lock().remove(&session_id);
        self.sftp_backoff.lock().remove(&session_id);
        self.path_cache.remove_session(session_id);
        self.session_cwds.write().remove(&session_id);
        self.session_homes.write().remove(&session_id);
        self.cd_seen_without_cwd.lock().remove(&session_id);
        self.in_flight_env_probes.lock().remove(&session_id);
        self.env_probe_backoff.lock().remove(&session_id);
        self.in_flight_git
            .lock()
            .retain(|k| k.session_id != session_id);
        {
            let mut git_guard = self.remote_git_cache.write();
            let before = git_guard.len();
            git_guard.retain(|k, _| k.session_id != session_id);
            if git_guard.len() != before {
                self.remote_git_rev.fetch_add(1, Ordering::Release);
            }
        }
        if self.remote_histories.write().remove(&session_id).is_some() {
            self.remote_history_rev.fetch_add(1, Ordering::Release);
        }
    }

    /// Tears down all remote IntelliSense state across all sessions (called on plugin deactivate).
    pub fn clear_all(&self) {
        self.clear_path_cache();
        self.clear_all_remote_history();
        self.sftp_slots.lock().clear();
        self.sftp_backoff.lock().clear();
        self.session_cwds.write().clear();
        self.session_homes.write().clear();
        self.cd_seen_without_cwd.lock().clear();
        self.in_flight_env_probes.lock().clear();
        self.env_probe_backoff.lock().clear();
        self.in_flight_git.lock().clear();
        let mut git_guard = self.remote_git_cache.write();
        if !git_guard.is_empty() {
            git_guard.clear();
            self.remote_git_rev.fetch_add(1, Ordering::Release);
        }
    }
}

/// Returns `true` when any command segment in `line` invokes `cd`, `pushd`, `popd`, or `chdir`.
fn command_changes_directory(line: &str) -> bool {
    for seg in line.split([';', '&', '|']) {
        let first = seg
            .split_whitespace()
            .find(|tok| !tok.contains('='))
            .unwrap_or("");
        if matches!(first, "cd" | "pushd" | "popd" | "chdir") {
            return true;
        }
    }
    false
}

fn normalize_remote_history_command(raw: &str) -> String {
    if !raw.contains(['\n', '\r']) {
        return raw.trim().to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.trim().chars() {
        if ch == '\n' || ch == '\r' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = ch == ' ';
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ssh::RemoteShellKind;
    use std::sync::atomic::AtomicUsize;

    fn entry(name: &str, is_dir: bool) -> RemoteCachedEntry {
        RemoteCachedEntry {
            is_hidden: name.starts_with('.'),
            name: name.to_string(),
            is_dir,
            is_symlink: false,
        }
    }

    fn comp_entry(name: &str, full_path: &str, is_dir: bool) -> RemoteCompletionEntry {
        RemoteCompletionEntry {
            name: name.to_string(),
            full_path: full_path.to_string(),
            is_dir,
            is_symlink: false,
            is_hidden: name.starts_with('.'),
            size: 0,
            permissions: if is_dir { 0o755 } else { 0o644 },
        }
    }

    #[test]
    fn remote_posix_path_splitting_handles_relative_absolute_and_tilde_paths() {
        // Absolute paths work even without remote CWD
        assert_eq!(
            split_remote_path_token("/etc/ng", None, None),
            Some(RemotePathSplit {
                remote_dir: "/etc".to_string(),
                display_prefix: "/etc/".to_string(),
                query_segment: "ng".to_string(),
            })
        );
        assert_eq!(
            split_remote_path_token("/", None, None),
            Some(RemotePathSplit {
                remote_dir: "/".to_string(),
                display_prefix: "/".to_string(),
                query_segment: String::new(),
            })
        );
        assert_eq!(
            split_remote_path_token("/var/log/../lib/sy", None, None),
            Some(RemotePathSplit {
                remote_dir: "/var/lib".to_string(),
                display_prefix: "/var/log/../lib/".to_string(),
                query_segment: "sy".to_string(),
            })
        );

        // Tilde paths work with and without resolved remote home
        assert_eq!(
            split_remote_path_token("~", None, None),
            Some(RemotePathSplit {
                remote_dir: "~".to_string(),
                display_prefix: "~/".to_string(),
                query_segment: String::new(),
            })
        );
        assert_eq!(
            split_remote_path_token("~/proj/sr", None, None),
            Some(RemotePathSplit {
                remote_dir: "~/proj".to_string(),
                display_prefix: "~/proj/".to_string(),
                query_segment: "sr".to_string(),
            })
        );
        assert_eq!(
            split_remote_path_token("~/proj/sr", None, Some("/home/ops")),
            Some(RemotePathSplit {
                remote_dir: "/home/ops/proj".to_string(),
                display_prefix: "~/proj/".to_string(),
                query_segment: "sr".to_string(),
            })
        );

        // Relative paths resolve against remote CWD and reject missing or Windows CWD
        assert_eq!(
            split_remote_path_token("./src/ma", Some("/srv/app"), None),
            Some(RemotePathSplit {
                remote_dir: "/srv/app/src".to_string(),
                display_prefix: "./src/".to_string(),
                query_segment: "ma".to_string(),
            })
        );
        assert_eq!(
            split_remote_path_token("../lo", Some("/srv/app"), None),
            Some(RemotePathSplit {
                remote_dir: "/srv".to_string(),
                display_prefix: "../".to_string(),
                query_segment: "lo".to_string(),
            })
        );
        assert_eq!(
            split_remote_path_token("", Some("/srv/app"), None),
            Some(RemotePathSplit {
                remote_dir: "/srv/app".to_string(),
                display_prefix: String::new(),
                query_segment: String::new(),
            })
        );
        assert_eq!(split_remote_path_token("./src", None, None), None);
        assert_eq!(
            split_remote_path_token("foo", Some("C:\\Users\\Temp"), None),
            None
        );

        // Path detection rejects flags, URLs, scp specs, and Windows drive prefixes
        assert!(should_suggest_remote_paths("/etc/", false));
        assert!(should_suggest_remote_paths("~/app", false));
        assert!(should_suggest_remote_paths("./src", false));
        assert!(should_suggest_remote_paths("foo", true));
        assert!(!should_suggest_remote_paths("--flag", true));
        assert!(!should_suggest_remote_paths("C:\\Users", false));
        assert!(!should_suggest_remote_paths("user@host:/srv", false));
        assert!(!should_suggest_remote_paths("https://example.com", false));
    }

    #[test]
    fn remote_path_cache_enforces_ttl_lru_eviction_staleness_and_session_cleanup() {
        let cache = RemotePathCache::new(2);
        let s1 = SessionId::new();
        let s2 = SessionId::new();
        let ttl = Duration::from_secs(8);
        let t0 = Instant::now();

        // Insert 2 entries -> both fresh at t0 + 4s
        cache.insert_at(s1, "/a".to_string(), vec![entry("alpha", true)], ttl, t0);
        cache.insert_at(s1, "/b".to_string(), vec![entry("beta", false)], ttl, t0);
        assert_eq!(cache.len(), 2);

        // Access `/a` so `/b` becomes least-recently-used
        let t1 = t0 + Duration::from_secs(4);
        assert!(matches!(
            cache.lookup_at(s1, "/a", ttl, t1),
            CacheLookup::Fresh(_)
        ));

        // Inserting `/c` for session 2 evicts LRU `/b`, keeping `/a` and `/c`
        cache.insert_at(s2, "/c".to_string(), vec![entry("gamma", true)], ttl, t1);
        assert_eq!(cache.len(), 2);
        assert!(matches!(
            cache.lookup_at(s1, "/a", ttl, t1),
            CacheLookup::Fresh(_)
        ));
        assert_eq!(cache.lookup_at(s1, "/b", ttl, t1), CacheLookup::Miss);
        assert!(matches!(
            cache.lookup_at(s2, "/c", ttl, t1),
            CacheLookup::Fresh(_)
        ));

        // CWD change marks session 1 stale without affecting session 2
        let rev_before = cache.revision();
        cache.mark_session_stale(s1);
        assert!(cache.revision() > rev_before);
        assert!(matches!(
            cache.lookup_at(s1, "/a", ttl, t1),
            CacheLookup::Stale(_)
        ));
        assert!(matches!(
            cache.lookup_at(s2, "/c", ttl, t1),
            CacheLookup::Fresh(_)
        ));

        // TTL expiration turns entries into Miss strictly past TTL
        let t_expired = t0 + Duration::from_secs(9);
        assert_eq!(cache.lookup_at(s1, "/a", ttl, t_expired), CacheLookup::Miss);
        assert!(matches!(
            cache.lookup_at(s2, "/c", ttl, t_expired),
            CacheLookup::Fresh(_)
        ));

        // Session cleanup evicts only that session's entries
        cache.insert_at(
            s1,
            "/d".to_string(),
            vec![entry("delta", false)],
            ttl,
            t_expired,
        );
        cache.remove_session(s2);
        assert_eq!(cache.lookup_at(s2, "/c", ttl, t_expired), CacheLookup::Miss);
        assert!(matches!(
            cache.lookup_at(s1, "/d", ttl, t_expired),
            CacheLookup::Fresh(_)
        ));
    }

    #[tokio::test]
    async fn debounced_fetch_deduplicates_same_dir_and_cancels_superseded_dir() {
        let reg = Arc::new(SshSessionRegistry::new());
        let provider = Arc::new(RemoteIntelliSenseProvider::with_options(
            reg,
            16,
            Duration::from_millis(35),
        ));
        provider.set_runtime_handle(tokio::runtime::Handle::current());

        let sid = SessionId::new();
        let notify = Arc::new(tokio::sync::Notify::new());
        let ttl = Duration::from_secs(8);
        let calls_var = Arc::new(AtomicUsize::new(0));
        let calls_etc = Arc::new(AtomicUsize::new(0));

        // 1. Schedule `/var` twice rapidly -> second call deduplicated (returns false)
        let c1 = Arc::clone(&calls_var);
        assert!(provider.schedule_dir_fetch_with_loader(
            sid,
            "/var".to_string(),
            ttl,
            Some(Arc::clone(&notify)),
            move |dir, _cancel| async move {
                c1.fetch_add(1, Ordering::SeqCst);
                Ok(RemoteDirListing {
                    dir_path: dir,
                    entries: vec![comp_entry("log", "/var/log", true)],
                    truncated: false,
                })
            },
        ));
        let c1_dup = Arc::clone(&calls_var);
        assert!(!provider.schedule_dir_fetch_with_loader(
            sid,
            "/var".to_string(),
            ttl,
            Some(Arc::clone(&notify)),
            move |dir, _cancel| async move {
                c1_dup.fetch_add(1, Ordering::SeqCst);
                Ok(RemoteDirListing {
                    dir_path: dir,
                    entries: Vec::new(),
                    truncated: false,
                })
            },
        ));
        assert_eq!(provider.in_flight_dir(sid).as_deref(), Some("/var"));

        // 2. Rapidly switch to `/etc` before debounce elapses -> cancels `/var`!
        let c2 = Arc::clone(&calls_etc);
        assert!(provider.schedule_dir_fetch_with_loader(
            sid,
            "/etc".to_string(),
            ttl,
            Some(Arc::clone(&notify)),
            move |dir, _cancel| async move {
                c2.fetch_add(1, Ordering::SeqCst);
                Ok(RemoteDirListing {
                    dir_path: dir,
                    entries: vec![
                        comp_entry("nginx", "/etc/nginx", true),
                        comp_entry("hosts", "/etc/hosts", false),
                    ],
                    truncated: false,
                })
            },
        ));
        assert_eq!(provider.in_flight_dir(sid).as_deref(), Some("/etc"));

        tokio::time::timeout(Duration::from_secs(2), notify.notified())
            .await
            .expect("bg_ready_notify should fire after debounced remote fetch completes");

        assert_eq!(calls_var.load(Ordering::SeqCst), 0);
        assert_eq!(calls_etc.load(Ordering::SeqCst), 1);
        assert_eq!(provider.in_flight_dir(sid), None);

        let cached = provider.path_cache().lookup(sid, "/etc", ttl);
        match cached {
            CacheLookup::Fresh(entries) => {
                assert_eq!(entries.len(), 2);
                assert_eq!(entries[0].name, "nginx");
                assert!(entries[0].is_dir);
                assert_eq!(entries[1].name, "hosts");
                assert!(!entries[1].is_dir);
            }
            other => panic!("expected Fresh cache entry for /etc, got {other:?}"),
        }
    }

    #[test]
    fn remote_history_ingestion_preserves_recency_isolation_and_cleans_up_on_close() {
        let provider = RemoteIntelliSenseProvider::new();
        let host_a = SessionId::new();
        let host_b = SessionId::new();

        // Newest-first entries as returned by `pawsh_ssh::load_remote_shell_history`
        let entries_a = vec![
            RemoteHistoryEntry {
                command: "systemctl restart nginx".to_string(),
                timestamp: Some(1_700_000_200),
                shell: RemoteShellKind::Zsh,
            },
            RemoteHistoryEntry {
                command: "echo line1\nline2".to_string(),
                timestamp: Some(1_700_000_100),
                shell: RemoteShellKind::Fish,
            },
        ];
        let entries_b = vec![RemoteHistoryEntry {
            command: "journalctl -u postgres -f".to_string(),
            timestamp: Some(1_700_000_300),
            shell: RemoteShellKind::Bash,
        }];

        provider.ingest_remote_history_entries(host_a, &entries_a);
        provider.ingest_remote_history_entries(host_b, &entries_b);

        assert_eq!(provider.session_history_len(host_a), 2);
        assert_eq!(provider.session_history_len(host_b), 1);
        assert_eq!(provider.total_remote_history_count(), 3);

        // Verify newest entry (`systemctl restart nginx`) received higher `last_used_seq`
        provider.with_session_history(host_a, |store| {
            let nginx = store
                .entries()
                .iter()
                .find(|e| e.command == "systemctl restart nginx")
                .expect("nginx entry");
            let echo = store
                .entries()
                .iter()
                .find(|e| e.command == "echo line1 line2")
                .expect("multiline fish entry normalized to single line");
            assert!(nginx.last_used_seq > echo.last_used_seq);
        });

        // Closing host A clears ONLY host A's history, CWD, and path cache
        provider.update_session_cwd(host_a, "/srv/a");
        provider.update_session_cwd(host_b, "/srv/b");
        provider.handle_session_closed(host_a);

        assert_eq!(provider.session_history_len(host_a), 0);
        assert_eq!(provider.session_cwd(host_a), None);
        assert_eq!(provider.session_history_len(host_b), 1);
        assert_eq!(provider.session_cwd(host_b).as_deref(), Some("/srv/b"));
    }

    #[tokio::test]
    async fn session_close_cancels_in_flight_remote_fetch_and_tilde_caches_resolved_home() {
        let reg = Arc::new(SshSessionRegistry::new());
        let provider = Arc::new(RemoteIntelliSenseProvider::with_options(
            reg,
            16,
            Duration::from_millis(5),
        ));
        provider.set_runtime_handle(tokio::runtime::Handle::current());

        let sid = SessionId::new();
        let ttl = Duration::from_secs(8);
        let notify = Arc::new(tokio::sync::Notify::new());

        // 1. Listing `~` resolves remote home `/home/deploy` and caches under both `~` and `/home/deploy`
        assert!(provider.schedule_dir_fetch_with_loader(
            sid,
            "~".to_string(),
            ttl,
            Some(Arc::clone(&notify)),
            |_dir, _cancel| async move {
                Ok(RemoteDirListing {
                    dir_path: "/home/deploy".to_string(),
                    entries: vec![comp_entry("apps", "/home/deploy/apps", true)],
                    truncated: false,
                })
            },
        ));
        tokio::time::timeout(Duration::from_secs(2), notify.notified())
            .await
            .expect("tilde listing notified");
        assert_eq!(provider.session_home(sid).as_deref(), Some("/home/deploy"));
        assert!(matches!(
            provider.path_cache().lookup(sid, "~", ttl),
            CacheLookup::Fresh(_)
        ));
        assert!(matches!(
            provider.path_cache().lookup(sid, "/home/deploy", ttl),
            CacheLookup::Fresh(_)
        ));

        // 2. Closing session cancels an active in-progress loader via TransferCancelToken
        let started = Arc::new(tokio::sync::Notify::new());
        let observed_cancel = Arc::new(tokio::sync::Notify::new());
        let started_c = Arc::clone(&started);
        let observed_c = Arc::clone(&observed_cancel);

        assert!(provider.schedule_dir_fetch_with_loader(
            sid,
            "/opt".to_string(),
            ttl,
            None,
            move |dir, cancel| async move {
                started_c.notify_one();
                for _ in 0..100 {
                    if cancel.is_cancelled() {
                        observed_c.notify_one();
                        return Err(SftpError::Cancelled);
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Ok(RemoteDirListing {
                    dir_path: dir,
                    entries: Vec::new(),
                    truncated: false,
                })
            },
        ));

        tokio::time::timeout(Duration::from_secs(2), started.notified())
            .await
            .expect("loader started");
        provider.handle_session_closed(sid);
        tokio::time::timeout(Duration::from_secs(2), observed_cancel.notified())
            .await
            .expect("TransferCancelToken observed cancellation after SessionClosed");
        assert!(provider.path_cache().is_empty());
        assert_eq!(provider.session_home(sid), None);
    }

    #[tokio::test]
    async fn store_listing_infers_home_from_tilde_subdir_and_cd_retires_initial_home_fallback() {
        let reg = Arc::new(SshSessionRegistry::new());
        let provider = Arc::new(RemoteIntelliSenseProvider::with_options(
            reg,
            16,
            Duration::from_millis(5),
        ));
        provider.set_runtime_handle(tokio::runtime::Handle::current());

        let sid = SessionId::new();
        let ttl = Duration::from_secs(8);
        let notify = Arc::new(tokio::sync::Notify::new());

        // Listing `~/projects` infers remote `$HOME = "/home/ops"`
        assert!(provider.schedule_dir_fetch_with_loader(
            sid,
            "~/projects".to_string(),
            ttl,
            Some(Arc::clone(&notify)),
            |_dir, _cancel| async move {
                Ok(RemoteDirListing {
                    dir_path: "/home/ops/projects".to_string(),
                    entries: vec![comp_entry("pawsh", "/home/ops/projects/pawsh", true)],
                    truncated: false,
                })
            },
        ));
        tokio::time::timeout(Duration::from_secs(2), notify.notified())
            .await
            .expect("tilde subdir listing notified");
        assert_eq!(provider.session_home(sid).as_deref(), Some("/home/ops"));

        // `cd` command detection retires initial fallback; OSC 7 CWD update re-enables tracking
        assert!(command_changes_directory("cd /var/log"));
        assert!(command_changes_directory("ls && cd .."));
        assert!(!command_changes_directory("git status"));
        provider.note_remote_command_submitted(sid, "cd /var/log");
        assert!(provider.cd_seen_without_cwd.lock().contains(&sid));
        provider.update_session_cwd(sid, "/var/log");
        assert!(!provider.cd_seen_without_cwd.lock().contains(&sid));
    }

    struct MockRemoteRunner {
        supported: SessionId,
        last_cmd: Mutex<Option<String>>,
        response: Mutex<String>,
    }

    impl MockRemoteRunner {
        fn new(supported: SessionId, response: &str) -> Self {
            Self {
                supported,
                last_cmd: Mutex::new(None),
                response: Mutex::new(response.to_string()),
            }
        }

        fn last_command(&self) -> Option<String> {
            self.last_cmd.lock().clone()
        }
    }

    impl RemoteCommandRunner for MockRemoteRunner {
        fn supports_session(&self, session_id: SessionId) -> bool {
            session_id == self.supported
        }

        fn exec<'a>(
            &'a self,
            session_id: SessionId,
            command: &'a str,
            _timeout: Duration,
        ) -> std::pin::Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>>
        {
            Box::pin(async move {
                if session_id != self.supported {
                    return Err(TransportError::Unsupported("session unsupported".to_string()));
                }
                *self.last_cmd.lock() = Some(command.to_string());
                Ok(self.response.lock().clone())
            })
        }
    }

    #[test]
    fn remote_probe_quoting_and_output_parsers_prevent_injection_and_parse_cleanly() {
        // Strict single-quote escaping neutralizes all shell metacharacters.
        assert_eq!(escape_posix_single_quote("/srv/app"), "'/srv/app'");
        assert_eq!(
            escape_posix_single_quote("/tmp/it's $(rm -rf /); `id`"),
            "'/tmp/it'\\''s $(rm -rf /); `id`'"
        );

        // Tilde expressions safely expand `$HOME` without allowing injection in the suffix.
        assert_eq!(build_posix_path_expr("~"), "\"$HOME\"");
        assert_eq!(
            build_posix_path_expr("~/my 'dir'/$(whoami)"),
            "\"$HOME\"/'my '\\''dir'\\''/$(whoami)'"
        );

        // Remote ls command uses `--` option terminator and quotes paths.
        let ls_cmd = build_remote_ls_command("/srv/-weird/a'b");
        assert!(ls_cmd.starts_with("ls -1ApL -- '/srv/-weird/a'\\''b' "));

        // Remote ls parser classifies dirs/files/hidden and sorts dirs first, non-hidden first.
        let parsed_ls = parse_remote_ls_output(".git/\n.env\nREADME.md\nsrc/\nbin/\n.\n..\n");
        let names: Vec<(&str, bool, bool)> = parsed_ls
            .iter()
            .map(|e| (e.name.as_str(), e.is_dir, e.is_hidden))
            .collect();
        assert_eq!(
            names,
            vec![
                ("bin", true, false),
                ("src", true, false),
                (".git", true, true),
                ("README.md", false, false),
                (".env", false, true),
            ]
        );

        // Remote git refs parser supports full tab-delimited format and plain short format.
        let git_out = "\
refs/heads/main\tmain\t \n\
refs/heads/feat/ssh\tfeat/ssh\t*\n\
refs/tags/v2.0.0\tv2.0.0\t \n";
        let refs = parse_remote_git_refs_output(git_out);
        assert_eq!(refs.len(), 3);
        assert_eq!(
            refs[0],
            RemoteGitRef {
                name: "feat/ssh".to_string(),
                is_tag: false,
                is_head: true,
            }
        );
        assert_eq!(
            refs[1],
            RemoteGitRef {
                name: "main".to_string(),
                is_tag: false,
                is_head: false,
            }
        );
        assert_eq!(
            refs[2],
            RemoteGitRef {
                name: "v2.0.0".to_string(),
                is_tag: true,
                is_head: false,
            }
        );

        let plain_refs = parse_remote_git_refs_output("main\ndev\n");
        assert_eq!(plain_refs.len(), 2);
        assert_eq!(plain_refs[0].name, "dev");
        assert_eq!(plain_refs[1].name, "main");

        // Env probe script runs inside POSIX `sh -c '...'` with zero inner single quotes
        // (so remote zsh, fish, and csh/tcsh login shells all parse and split `$PATH` cleanly).
        assert!(REMOTE_ENV_PROBE_SCRIPT.starts_with("sh -c '"));
        assert!(REMOTE_ENV_PROBE_SCRIPT.ends_with('\''));
        let inner = &REMOTE_ENV_PROBE_SCRIPT["sh -c '".len()..REMOTE_ENV_PROBE_SCRIPT.len() - 1];
        assert!(
            !inner.contains('\''),
            "REMOTE_ENV_PROBE_SCRIPT must contain zero inner single quotes"
        );
        assert!(REMOTE_ENV_PROBE_SCRIPT.contains("__PAWSH_SHELL__="));
        assert!(REMOTE_ENV_PROBE_SCRIPT.contains("__PAWSH_HOME__="));
        assert!(REMOTE_ENV_PROBE_SCRIPT.contains("__PAWSH_PATH__="));
        assert!(REMOTE_ENV_PROBE_SCRIPT.contains("__PAWSH_BINS__"));
        assert_eq!(
            parse_remote_env_home("Linux\n__PAWSH_HOME__=/home/ops/\n__PAWSH_BINS__\n"),
            Some("/home/ops".to_string())
        );
    }

    #[tokio::test]
    async fn remote_command_runner_exec_probes_populate_env_home_dirs_and_git_cache() {
        let reg = Arc::new(SshSessionRegistry::new());
        let provider = Arc::new(RemoteIntelliSenseProvider::with_options(
            reg,
            16,
            Duration::from_millis(5),
        ));
        provider.set_runtime_handle(tokio::runtime::Handle::current());

        let sid = SessionId::new();

        // 1. Env probe delivers raw stdout and updates `session_home`.
        let env_runner = Arc::new(MockRemoteRunner::new(
            sid,
            "Linux\nID=arch\n__PAWSH_SHELL__=/usr/bin/zsh\n__PAWSH_HOME__=/home/archops\n__PAWSH_PATH__=/usr/bin\n__PAWSH_BINS__\npacman\ngit\n",
        ));
        let notify = Arc::new(tokio::sync::Notify::new());
        let captured = Arc::new(Mutex::new(String::new()));
        let captured_c = Arc::clone(&captured);
        assert!(provider.schedule_remote_env_probe(
            sid,
            Some(env_runner.clone()),
            Some(Arc::clone(&notify)),
            move |stdout| {
                *captured_c.lock() = stdout;
            },
        ));
        tokio::time::timeout(Duration::from_secs(2), notify.notified())
            .await
            .expect("env probe notified");
        assert_eq!(provider.session_home(sid).as_deref(), Some("/home/archops"));
        assert!(captured.lock().contains("ID=arch"));
        assert_eq!(
            env_runner.last_command().as_deref(),
            Some(REMOTE_ENV_PROBE_SCRIPT)
        );

        // 2. Exec dir listing populates RemotePathCache without SFTP.
        let ls_runner = Arc::new(MockRemoteRunner::new(sid, "etc/\nvar/\nhosts\n"));
        let ttl = Duration::from_secs(8);
        assert!(provider.schedule_exec_dir_fetch(
            sid,
            "/srv/it's".to_string(),
            ttl,
            Some(ls_runner.clone()),
            Some(Arc::clone(&notify)),
        ));
        tokio::time::timeout(Duration::from_secs(2), notify.notified())
            .await
            .expect("exec ls notified");
        assert!(
            ls_runner
                .last_command()
                .is_some_and(|c| c.contains("'/srv/it'\\''s'"))
        );
        match provider.path_cache().lookup(sid, "/srv/it's", ttl) {
            CacheLookup::Fresh(entries) => {
                assert_eq!(entries.len(), 3);
                assert_eq!(entries[0].name, "etc");
                assert!(entries[0].is_dir);
                assert_eq!(entries[2].name, "hosts");
                assert!(!entries[2].is_dir);
            }
            other => panic!("expected Fresh exec dir listing, got {other:?}"),
        }

        // 3. Remote git refs probe populates 10s TTL cache and cleans up on session close.
        let git_runner = Arc::new(MockRemoteRunner::new(
            sid,
            "refs/heads/main\tmain\t*\nrefs/tags/v1.0\tv1.0\t \n",
        ));
        provider.set_command_runner(git_runner);
        let (initial, loading) =
            provider.lookup_remote_git_refs(sid, Some("/srv/app"), true, Some(&notify));
        assert!(initial.is_empty());
        assert!(loading);
        tokio::time::timeout(Duration::from_secs(2), notify.notified())
            .await
            .expect("git probe notified");

        let (cached_refs, loading2) =
            provider.lookup_remote_git_refs(sid, Some("/srv/app"), true, None);
        assert!(!loading2);
        assert_eq!(cached_refs.len(), 2);
        assert_eq!(cached_refs[0].name, "main");
        assert!(cached_refs[0].is_head);
        assert_eq!(cached_refs[1].name, "v1.0");
        assert!(cached_refs[1].is_tag);

        provider.handle_session_closed(sid);
        let (after_close, _) =
            provider.lookup_remote_git_refs(sid, Some("/srv/app"), false, None);
        assert!(after_close.is_empty());
    }
}
