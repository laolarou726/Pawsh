//! Bounded, stale-while-revalidate cached local filesystem path completion provider.
//!
//! Completes relative and absolute directory & file entries using `ActiveCursorContext.cwd`,
//! serving cached directory listings with zero allocations (`Arc<[CachedEntry]>`) and refreshing
//! misses/stale directories on a lazy background worker thread in interactive UI mode so typing
//! never blocks on `fs::read_dir`.

use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Maximum entries read from any single directory to prevent stalls on huge folders.
const MAX_DIR_ENTRIES: usize = 256;
/// Maximum distinct directories held in the short-lived cache.
const MAX_CACHED_DIRS: usize = 64;
/// Fresh cache entry lifetime before triggering a refresh.
const DIR_CACHE_TTL: Duration = Duration::from_secs(8);
/// Stale-while-revalidate window during which existing entries are returned immediately.
const DIR_CACHE_STALE_TTL: Duration = Duration::from_secs(30);

/// A single filesystem completion entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathCandidate {
    /// Display name (e.g. `src/` or `Cargo.toml`).
    pub display_name: String,
    /// Full replacement token preserving the user's prefix style (e.g. `./src/` or `~/Downloads/`).
    pub insert_text: String,
    /// Filename / stem portion matched against the user's query segment.
    pub match_text: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CachedEntry {
    pub(crate) name: String,
    pub(crate) is_dir: bool,
}

#[derive(Clone, Debug)]
struct CachedDir {
    fetched_at: Instant,
    entries: Arc<[CachedEntry]>,
}

/// Zero-clone lookup result returned by [`PathProvider::lookup_dir_entries`].
#[derive(Clone, Debug)]
pub(crate) struct DirLookup {
    pub(crate) display_prefix: String,
    pub(crate) query_segment: String,
    pub(crate) sep: char,
    pub(crate) entries: Arc<[CachedEntry]>,
}

type BgRequest = (PathBuf, Option<Arc<tokio::sync::Notify>>);

/// Concurrent stale-while-revalidate filesystem reader for responsive path IntelliSense.
#[derive(Debug)]
pub struct PathProvider {
    cache: Arc<RwLock<HashMap<PathBuf, CachedDir>>>,
    in_flight: Arc<Mutex<HashSet<PathBuf>>>,
    revision: Arc<AtomicU64>,
    bg_tx: Option<mpsc::Sender<BgRequest>>,
}

impl Default for PathProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl PathProvider {
    pub fn new() -> Self {
        Self {
            cache: Arc::new(RwLock::new(HashMap::new())),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            revision: Arc::new(AtomicU64::new(0)),
            bg_tx: None,
        }
    }

    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn clear_cache(&mut self) {
        self.cache.write().clear();
        self.in_flight.lock().clear();
        self.revision.fetch_add(1, Ordering::Release);
    }

    /// Marks all cached directories stale so interactive callers keep instant results while
    /// refreshing asynchronously in the background.
    pub fn mark_all_stale(&mut self) {
        let stale_ts = Instant::now()
            .checked_sub(DIR_CACHE_TTL + Duration::from_secs(1))
            .unwrap_or_else(Instant::now);
        let mut cache = self.cache.write();
        if !cache.is_empty() {
            for entry in cache.values_mut() {
                entry.fetched_at = stale_ts;
            }
            self.revision.fetch_add(1, Ordering::Release);
        }
    }

    /// Returns `true` when `token` explicitly looks like a filesystem path (or `expect_path_arg`
    /// is set for path-taking commands like `cd`, `ls`, `cat`, `scp`, `tar`).
    pub fn should_suggest_paths(token: &str, expect_path_arg: bool) -> bool {
        if token.starts_with('-')
            || token.contains("://")
            || (token.contains('@') && token.contains(':'))
            || token.starts_with('[')
            || token.starts_with('(')
        {
            return false;
        }
        if token.starts_with("./")
            || token.starts_with("../")
            || token.starts_with(".\\")
            || token.starts_with("..\\")
            || token.starts_with('/')
            || token.starts_with("~/")
            || token.starts_with("~\\")
            || token == "~"
            || token == "."
            || token == ".."
            || has_windows_drive_prefix(token)
        {
            return true;
        }
        if (token.contains('/') || token.contains('\\'))
            && !token.contains(['?', '*', '[', ']', '<', '>', '|'])
        {
            return true;
        }
        expect_path_arg
    }

    /// Resolves candidate path entries for `token` relative to `cwd` synchronously.
    ///
    /// Returns `(query_segment, candidates)` where `query_segment` is the trailing filename prefix
    /// that should be fuzzy-matched against each candidate's `match_text`.
    pub fn candidates(&mut self, token: &str, cwd: Option<&str>) -> (String, Vec<PathCandidate>) {
        self.candidates_filtered(token, cwd, false)
    }

    /// Resolves candidate path entries for `token` relative to `cwd` synchronously, optionally
    /// keeping only directories (used for `cd`, `pushd`, `rmdir`).
    pub fn candidates_filtered(
        &mut self,
        token: &str,
        cwd: Option<&str>,
        dirs_only: bool,
    ) -> (String, Vec<PathCandidate>) {
        let Some(lookup) = self.lookup_dir_entries(token, cwd, true, None) else {
            return (String::new(), Vec::new());
        };
        let show_hidden = lookup.query_segment.starts_with('.');
        let mut out = Vec::with_capacity(lookup.entries.len());

        for entry in lookup.entries.iter() {
            if dirs_only && !entry.is_dir {
                continue;
            }
            if !show_hidden && entry.name.starts_with('.') {
                continue;
            }
            let display_name = if entry.is_dir {
                format!("{}{}", entry.name, lookup.sep)
            } else {
                entry.name.clone()
            };
            let raw_joined = format!("{}{}", lookup.display_prefix, display_name);
            let insert_text = escape_path_if_needed(&raw_joined);
            out.push(PathCandidate {
                display_name,
                insert_text,
                match_text: entry.name.clone(),
                is_dir: entry.is_dir,
            });
        }

        (lookup.query_segment, out)
    }

    /// Zero-clone cached directory lookup. When `allow_sync_fs == false`, misses and stale
    /// refreshes are dispatched to a single lazy background thread and never block GPUI.
    pub(crate) fn lookup_dir_entries(
        &mut self,
        token: &str,
        cwd: Option<&str>,
        allow_sync_fs: bool,
        notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> Option<DirLookup> {
        let (dir_path, display_prefix, query_segment, sep) = split_path_token(token, cwd)?;
        let entries = if allow_sync_fs {
            self.read_dir_sync_cached(&dir_path)
        } else {
            self.read_dir_nonblocking(&dir_path, notify)
        };
        Some(DirLookup {
            display_prefix,
            query_segment,
            sep,
            entries,
        })
    }

    fn read_dir_sync_cached(&self, dir: &Path) -> Arc<[CachedEntry]> {
        let now = Instant::now();
        if let Some(cached) = self.cache.read().get(dir)
            && now.duration_since(cached.fetched_at) <= DIR_CACHE_TTL
        {
            return Arc::clone(&cached.entries);
        }

        let entries = scan_dir_entries(dir);
        store_cached_dir(&self.cache, &self.revision, dir, Arc::clone(&entries), now);
        entries
    }

    fn read_dir_nonblocking(
        &mut self,
        dir: &Path,
        notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> Arc<[CachedEntry]> {
        let now = Instant::now();
        let (cached_entries, needs_refresh) = {
            let guard = self.cache.read();
            if let Some(cached) = guard.get(dir) {
                let age = now.duration_since(cached.fetched_at);
                if age <= DIR_CACHE_TTL {
                    return Arc::clone(&cached.entries);
                }
                if age <= DIR_CACHE_STALE_TTL {
                    (Arc::clone(&cached.entries), true)
                } else {
                    (Arc::from([]), true)
                }
            } else {
                (Arc::from([]), true)
            }
        };

        if needs_refresh {
            self.spawn_bg_refresh(dir, notify);
        }
        cached_entries
    }

    fn ensure_bg_worker(&mut self) -> &mpsc::Sender<BgRequest> {
        if self.bg_tx.is_none() {
            let (tx, rx) = mpsc::channel::<BgRequest>();
            let cache = Arc::clone(&self.cache);
            let in_flight = Arc::clone(&self.in_flight);
            let revision = Arc::clone(&self.revision);
            let _ = std::thread::Builder::new()
                .name("pawsh-intellisense-paths".to_string())
                .spawn(move || {
                    while let Ok((dir, notify)) = rx.recv() {
                        let entries = scan_dir_entries(&dir);
                        let now = Instant::now();
                        store_cached_dir(&cache, &revision, &dir, entries, now);
                        in_flight.lock().remove(&dir);
                        if let Some(n) = notify {
                            n.notify_one();
                        }
                    }
                });
            self.bg_tx = Some(tx);
        }
        self.bg_tx.as_ref().expect("worker channel initialized")
    }

    fn spawn_bg_refresh(&mut self, dir: &Path, notify: Option<&Arc<tokio::sync::Notify>>) {
        let should_send = self.in_flight.lock().insert(dir.to_path_buf());
        if !should_send {
            return;
        }
        let tx = self.ensure_bg_worker();
        if tx.send((dir.to_path_buf(), notify.cloned())).is_err() {
            self.in_flight.lock().remove(dir);
        }
    }
}

fn scan_dir_entries(dir: &Path) -> Arc<[CachedEntry]> {
    let mut entries = Vec::new();
    if let Ok(read_dir) = fs::read_dir(dir) {
        for item in read_dir.take(MAX_DIR_ENTRIES).flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let is_dir = item.file_type().is_ok_and(|ft| ft.is_dir());
            entries.push(CachedEntry { name, is_dir });
        }
    }
    // Sort directories before files, then alphabetically (case-insensitive).
    entries.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
    Arc::from(entries)
}

fn store_cached_dir(
    cache: &Arc<RwLock<HashMap<PathBuf, CachedDir>>>,
    revision: &Arc<AtomicU64>,
    dir: &Path,
    entries: Arc<[CachedEntry]>,
    now: Instant,
) {
    let mut guard = cache.write();
    if guard.len() >= MAX_CACHED_DIRS {
        guard.retain(|_, v| now.duration_since(v.fetched_at) <= DIR_CACHE_STALE_TTL);
        if guard.len() >= MAX_CACHED_DIRS {
            guard.clear();
        }
    }
    let unchanged = guard.get(dir).is_some_and(|prev| prev.entries == entries);
    guard.insert(
        dir.to_path_buf(),
        CachedDir {
            fetched_at: now,
            entries,
        },
    );
    if !unchanged {
        revision.fetch_add(1, Ordering::Release);
    }
}

fn has_windows_drive_prefix(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/')
}

fn resolve_cwd_path(cwd: Option<&str>) -> Option<PathBuf> {
    let raw = cwd?.trim();
    if raw.is_empty() {
        return None;
    }
    if raw == "~" {
        return dirs::home_dir();
    }
    if let Some(after_tilde) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        let home = dirs::home_dir()?;
        return Some(if after_tilde.is_empty() {
            home
        } else {
            home.join(after_tilde)
        });
    }
    Some(PathBuf::from(raw))
}

/// Splits a user-typed path token into:
/// `(resolved_directory_to_read, user_prefix_before_basename, basename_query, preferred_separator)`.
fn split_path_token(token: &str, cwd: Option<&str>) -> Option<(PathBuf, String, String, char)> {
    let preferred_sep = if !token.contains('/')
        && (token.contains('\\')
            || (cfg!(target_os = "windows") && has_windows_drive_prefix(token)))
    {
        '\\'
    } else {
        '/'
    };

    if token.is_empty() {
        return Some((
            resolve_cwd_path(cwd)?,
            String::new(),
            String::new(),
            preferred_sep,
        ));
    }

    // Bare Windows drive prefix (e.g. `C:`) resolves to drive root `C:\`.
    if token.len() == 2 && token.as_bytes()[0].is_ascii_alphabetic() && token.as_bytes()[1] == b':'
    {
        let root = format!("{token}\\");
        return Some((PathBuf::from(&root), root, String::new(), '\\'));
    }

    if token == "~" {
        let home = dirs::home_dir()?;
        return Some((
            home,
            format!("~{preferred_sep}"),
            String::new(),
            preferred_sep,
        ));
    }

    if let Some(after_tilde) = token
        .strip_prefix("~/")
        .or_else(|| token.strip_prefix("~\\"))
    {
        let home = dirs::home_dir()?;
        let sep_char = token.chars().nth(1).unwrap_or(preferred_sep);
        let (dir_rel, query) = split_dir_and_query(after_tilde);
        let resolved = if dir_rel.is_empty() {
            home
        } else {
            home.join(dir_rel)
        };
        let display_prefix = format!("~{sep_char}{dir_rel}");
        return Some((resolved, display_prefix, query.to_string(), sep_char));
    }

    let (dir_part, query) = split_dir_and_query(token);
    let resolved = if dir_part.is_empty() {
        resolve_cwd_path(cwd)?
    } else {
        let candidate_path = Path::new(dir_part);
        if candidate_path.is_absolute() || has_windows_drive_prefix(dir_part) {
            candidate_path.to_path_buf()
        } else {
            resolve_cwd_path(cwd)?.join(candidate_path)
        }
    };

    Some((
        resolved,
        dir_part.to_string(),
        query.to_string(),
        preferred_sep,
    ))
}

fn split_dir_and_query(s: &str) -> (&str, &str) {
    if let Some(pos) = s.rfind(['/', '\\']) {
        (&s[..=pos], &s[pos + 1..])
    } else {
        ("", s)
    }
}

pub(crate) fn escape_path_if_needed(path: &str) -> String {
    if path.contains(' ') {
        format!("\"{path}\"")
    } else {
        path.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_path_tokens_and_lists_temp_directory() {
        assert!(PathProvider::should_suggest_paths("./src", false));
        assert!(PathProvider::should_suggest_paths("../Cargo", false));
        assert!(PathProvider::should_suggest_paths("~/Docs", false));
        assert!(PathProvider::should_suggest_paths("C:\\Users", false));
        assert!(PathProvider::should_suggest_paths("foo", true));
        assert!(!PathProvider::should_suggest_paths("--flag", true));
        assert!(!PathProvider::should_suggest_paths("status", false));

        let uniq = format!(
            "pawsh_intellisense_path_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        fs::create_dir_all(root.join("alpha_dir")).unwrap();
        fs::write(root.join("beta.txt"), b"hi").unwrap();
        fs::write(root.join(".hidden"), b"secret").unwrap();

        let mut provider = PathProvider::new();
        let (query, entries) = provider.candidates("./al", Some(root.to_str().unwrap()));
        assert_eq!(query, "al");
        assert!(
            entries
                .iter()
                .any(|e| e.display_name == "alpha_dir/" && e.is_dir)
        );
        assert!(
            entries
                .iter()
                .any(|e| e.display_name == "beta.txt" && !e.is_dir)
        );
        // Hidden files omitted when query doesn't start with '.'
        assert!(!entries.iter().any(|e| e.match_text == ".hidden"));

        // Hidden files included when query starts with '.'
        let (q_hidden, hidden_entries) = provider.candidates("./.", Some(root.to_str().unwrap()));
        assert_eq!(q_hidden, ".");
        assert!(hidden_entries.iter().any(|e| e.match_text == ".hidden"));

        // Non-path tokens must be rejected.
        assert!(!PathProvider::should_suggest_paths("[Y/n]", true));
        assert!(!PathProvider::should_suggest_paths(
            "https://example.com/a",
            false
        ));
        assert!(!PathProvider::should_suggest_paths("user@host:/tmp", false));

        // Unknown CWD must never fall back to Pawsh's process current_dir().
        let (_, no_cwd_entries) = provider.candidates("", None);
        assert_eq!(no_cwd_entries, []);

        // dirs_only filters out files cleanly.
        let (_, dir_entries) = provider.candidates_filtered("", Some(root.to_str().unwrap()), true);
        assert!(dir_entries.iter().any(|e| e.display_name == "alpha_dir/"));
        assert!(!dir_entries.iter().any(|e| e.display_name == "beta.txt"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn bare_windows_drive_and_nonblocking_stale_cache_behave_cleanly() {
        let (dir, prefix, query, sep) = split_path_token("C:", None).unwrap();
        assert_eq!(dir, PathBuf::from("C:\\"));
        assert_eq!(prefix, "C:\\");
        assert_eq!(query, "");
        assert_eq!(sep, '\\');

        let uniq = format!(
            "pawsh_intellisense_path_nb_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        fs::create_dir_all(root.join("alpha")).unwrap();
        let mut provider = PathProvider::new();

        // Warm sync cache, then mark stale -> non-blocking lookup still returns cached entries immediately.
        let initial = provider
            .lookup_dir_entries("", root.to_str(), true, None)
            .unwrap();
        assert!(initial.entries.iter().any(|e| e.name == "alpha"));
        provider.mark_all_stale();
        let stale = provider
            .lookup_dir_entries("", root.to_str(), false, None)
            .unwrap();
        assert!(stale.entries.iter().any(|e| e.name == "alpha"));

        let _ = fs::remove_dir_all(&root);
    }
}
