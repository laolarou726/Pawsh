//! Upgraded local filesystem path completion provider.
//!
//! Features:
//! - Symlink-following directory classification (`ft.is_dir() || (ft.is_symlink() && path.is_dir())`)
//!   recording both `is_dir` and `is_symlink` on [`DirEntryInfo`].
//! - Scans up to [`MAX_SCAN_ENTRIES`] (4096) entries and sorts directories before files
//!   (non-hidden before hidden, case-insensitive alphabetical) BEFORE capping to
//!   [`MAX_CACHED_DIRS_PER_LISTING`] (512) dirs + [`MAX_CACHED_FILES_PER_LISTING`] (1024) files.
//! - True LRU directory cache ([`MAX_LRU_DIRS`] = 128, [`DIR_CACHE_TTL`] = 5s) so the active CWD
//!   is never evicted by a bulk cache clear.
//! - Coalesced latest-wins background scanner thread (cancels superseded pending directories,
//!   bumps `AtomicU64` revision, and signals `bg_ready_notify`).
//! - Fast micro-budgeted synchronous fallback ([`FAST_SYNC_ENTRY_BUDGET`] = 128 entries /
//!   [`FAST_SYNC_TIME_BUDGET`] = 2ms) on local non-UNC misses so `cd ` returns live folders on the
//!   very first frame while huge/slow directories hand off to the background worker seamlessly.
//! - Full Windows backslash, drive letter, UNC, MSYS `/c/...`, and POSIX `~`/`..` path support
//!   with quote-aware shell escaping via [`crate::parser::escape_for_shell`].

use crate::parser::{QuoteState, escape_for_shell};
use crate::types::{CompletionItem, CompletionKind, ShellDialect};
use parking_lot::{Condvar, Mutex, RwLock};
use std::cmp::Ordering as CmpOrdering;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Maximum raw entries inspected from any single `fs::read_dir` scan before sorting.
pub const MAX_SCAN_ENTRIES: usize = 4096;
/// Maximum sorted directories retained per cached directory listing.
pub const MAX_CACHED_DIRS_PER_LISTING: usize = 512;
/// Maximum sorted files retained per cached directory listing.
pub const MAX_CACHED_FILES_PER_LISTING: usize = 1024;
/// Maximum distinct directories retained in the LRU cache.
pub const MAX_LRU_DIRS: usize = 128;
/// Fresh cache entry lifetime before triggering a background refresh.
pub const DIR_CACHE_TTL: Duration = Duration::from_secs(5);
/// Stale-while-revalidate window during which cached entries remain immediately servable.
pub const DIR_CACHE_STALE_TTL: Duration = Duration::from_secs(30);
/// Maximum entries scanned synchronously on an interactive cache miss before deferring to bg.
pub const FAST_SYNC_ENTRY_BUDGET: usize = 128;
/// Maximum wall-clock time spent scanning synchronously on an interactive cache miss.
pub const FAST_SYNC_TIME_BUDGET: Duration = Duration::from_millis(2);

/// Metadata for a single local directory entry stored in [`PathProvider`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntryInfo {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
}

/// Options controlling [`PathProvider::complete_paths_v2`].
#[derive(Clone, Debug)]
pub struct PathCompleteOptions<'a> {
    pub dirs_only: bool,
    pub extensions: &'a [&'a str],
    pub dialect: ShellDialect,
    pub quote_state: QuoteState,
    pub allow_sync_fs: bool,
    pub allow_fast_sync_fallback: bool,
    pub include_dot_navigation: bool,
}

impl Default for PathCompleteOptions<'_> {
    fn default() -> Self {
        Self {
            dirs_only: false,
            extensions: &[],
            dialect: ShellDialect::Posix,
            quote_state: QuoteState::None,
            allow_sync_fs: false,
            allow_fast_sync_fallback: true,
            include_dot_navigation: true,
        }
    }
}

/// Rich completion output returned by [`PathProvider::complete_paths_v2`].
#[derive(Clone, Debug)]
pub struct PathCompletionV2 {
    pub query_segment: String,
    pub display_prefix: String,
    pub resolved_dir: PathBuf,
    pub sep: char,
    pub items: Vec<CompletionItem>,
    pub loading: bool,
}

/// Zero-clone lookup result returned by [`PathProvider::lookup_dir_entries`] and
/// [`PathProvider::lookup_dir_entries_v2`].
#[derive(Clone, Debug)]
pub struct DirLookup {
    pub display_prefix: String,
    pub query_segment: String,
    pub resolved_dir: PathBuf,
    pub sep: char,
    pub entries: Arc<[DirEntryInfo]>,
}

#[derive(Debug)]
struct CachedDir {
    fetched_at: Instant,
    stale: bool,
    last_access: AtomicU64,
    entries: Arc<[DirEntryInfo]>,
}

#[derive(Debug)]
struct PendingBgScan {
    dir: PathBuf,
    notify: Option<Arc<tokio::sync::Notify>>,
}

#[derive(Debug, Default)]
struct BgWorkerQueue {
    /// Latest-wins pending scan slot; overwrites superseded directories immediately.
    pending: Option<PendingBgScan>,
    /// Directory currently being scanned by the background thread.
    active_dir: Option<PathBuf>,
    /// Optional notify attached to the currently running scan if a duplicate request arrived.
    active_notify: Option<Arc<tokio::sync::Notify>>,
    closed: bool,
}

#[derive(Debug)]
struct BgWorkerShared {
    queue: Mutex<BgWorkerQueue>,
    condvar: Condvar,
}

enum FastScanOutcome {
    Complete(Arc<[DirEntryInfo]>),
    Partial(Arc<[DirEntryInfo]>),
}

/// Concurrent LRU stale-while-revalidate filesystem reader for responsive path IntelliSense.
#[derive(Debug)]
pub struct PathProvider {
    max_dirs: usize,
    cache: Arc<RwLock<HashMap<PathBuf, CachedDir>>>,
    access_clock: Arc<AtomicU64>,
    revision: Arc<AtomicU64>,
    bg_shared: Arc<BgWorkerShared>,
    bg_thread: Option<JoinHandle<()>>,
}

impl Default for PathProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PathProvider {
    fn drop(&mut self) {
        {
            let mut q = self.bg_shared.queue.lock();
            q.closed = true;
            q.pending = None;
        }
        self.bg_shared.condvar.notify_all();
        // Detach without blocking UI teardown if a slow directory read is in flight.
        let _ = self.bg_thread.take();
    }
}

impl PathProvider {
    pub fn new() -> Self {
        Self::with_capacity(MAX_LRU_DIRS)
    }

    /// Creates a [`PathProvider`] with an explicit LRU directory capacity (ideal for tests).
    pub fn with_capacity(max_dirs: usize) -> Self {
        Self {
            max_dirs: max_dirs.max(1),
            cache: Arc::new(RwLock::new(HashMap::new())),
            access_clock: Arc::new(AtomicU64::new(0)),
            revision: Arc::new(AtomicU64::new(0)),
            bg_shared: Arc::new(BgWorkerShared {
                queue: Mutex::new(BgWorkerQueue::default()),
                condvar: Condvar::new(),
            }),
            bg_thread: None,
        }
    }

    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    #[inline]
    pub fn cached_dir_count(&self) -> usize {
        self.cache.read().len()
    }

    /// Returns `true` if `dir` is currently present in the LRU cache.
    pub fn contains_cached_dir(&self, dir: &Path) -> bool {
        self.cache.read().contains_key(dir)
    }

    pub fn clear_cache(&mut self) {
        self.cache.write().clear();
        {
            let mut q = self.bg_shared.queue.lock();
            q.pending = None;
        }
        self.revision.fetch_add(1, Ordering::Release);
    }

    /// Marks all cached directories stale so interactive callers keep instant results while
    /// refreshing asynchronously in the background.
    pub fn mark_all_stale(&mut self) {
        let mut cache = self.cache.write();
        if !cache.is_empty() {
            let mut touched = false;
            for entry in cache.values_mut() {
                if !entry.stale {
                    entry.stale = true;
                    touched = true;
                }
            }
            if touched {
                self.revision.fetch_add(1, Ordering::Release);
            }
        }
    }

    /// Proactively warms the LRU cache for `dir` on the background worker if missing or stale.
    pub fn prefetch_dir(&mut self, dir: &str, notify: Option<&Arc<tokio::sync::Notify>>) {
        let Some(resolved) = resolve_cwd_path(Some(dir)) else {
            return;
        };
        let now = Instant::now();
        let is_fresh = {
            let guard = self.cache.read();
            guard
                .get(&resolved)
                .is_some_and(|c| !c.stale && now.duration_since(c.fetched_at) <= DIR_CACHE_TTL)
        };
        if !is_fresh {
            self.schedule_bg_refresh(&resolved, notify);
        }
    }

    /// Returns `true` when `token` explicitly looks like a filesystem path (or `expect_path_arg`
    /// is set for path-taking commands like `cd`, `ls`, `cat`, `scp`, `tar`).
    pub fn should_suggest_paths(token: &str, expect_path_arg: bool) -> bool {
        Self::should_suggest_paths_in_context(token, expect_path_arg, false)
    }

    /// Variant of [`Self::should_suggest_paths`] allowing dash-prefixed filenames after `--`.
    pub fn should_suggest_paths_in_context(
        token: &str,
        expect_path_arg: bool,
        after_double_dash: bool,
    ) -> bool {
        if (!after_double_dash && token.starts_with('-'))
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
            || token.starts_with("\\\\")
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

    /// Rich Wave 2/3 path completion API emitting [`crate::types::CompletionItem`]s with distinct
    /// [`CompletionKind::Directory`] vs [`CompletionKind::File`], symlink metadata, extension
    /// filtering, Windows/POSIX/MSYS support, and quote-aware shell escaping.
    pub fn complete_paths_v2(
        &mut self,
        token: &str,
        cwd: Option<&str>,
        opts: &PathCompleteOptions<'_>,
        notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> Option<PathCompletionV2> {
        let (lookup, loading) = self.lookup_dir_entries_v2(
            token,
            cwd,
            opts.dialect,
            opts.allow_sync_fs,
            opts.allow_fast_sync_fallback,
            notify,
        )?;

        let show_hidden = lookup.query_segment.starts_with('.');
        let mut items = Vec::with_capacity(lookup.entries.len().min(256) + 1);

        if opts.include_dot_navigation && (token == "." || token == "..") {
            let nav_label = format!("{token}{}", lookup.sep);
            let insert_text = escape_for_shell(&nav_label, opts.dialect, opts.quote_state, true);
            items.push(
                CompletionItem::new(nav_label, insert_text, CompletionKind::Directory)
                    .with_description("Directory")
                    .with_source_tag("Path")
                    .with_append_space(false)
                    .with_chains_next(true),
            );
        }

        for entry in lookup.entries.iter() {
            if !entry_matches_filters(entry, opts.dirs_only, show_hidden, opts.extensions) {
                continue;
            }
            items.push(format_entry_item(
                entry,
                &lookup.display_prefix,
                lookup.sep,
                opts.dialect,
                opts.quote_state,
            ));
        }

        Some(PathCompletionV2 {
            query_segment: lookup.query_segment,
            display_prefix: lookup.display_prefix,
            resolved_dir: lookup.resolved_dir,
            sep: lookup.sep,
            items,
            loading,
        })
    }

    /// Zero-clone cached directory lookup returning `(DirLookup, loading)` with dialect-aware
    /// path separator selection and optional micro-budgeted fast-sync fallback.
    pub fn lookup_dir_entries_v2(
        &mut self,
        token: &str,
        cwd: Option<&str>,
        dialect: ShellDialect,
        allow_sync_fs: bool,
        allow_fast_sync_fallback: bool,
        notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> Option<(DirLookup, bool)> {
        let (resolved_dir, display_prefix, query_segment, sep) =
            split_path_token_for_dialect(token, cwd, Some(dialect))?;
        let (entries, loading) = if allow_sync_fs {
            (self.read_dir_sync_cached(&resolved_dir), false)
        } else {
            self.read_dir_nonblocking(&resolved_dir, allow_fast_sync_fallback, notify)
        };
        Some((
            DirLookup {
                display_prefix,
                query_segment,
                resolved_dir,
                sep,
                entries,
            },
            loading,
        ))
    }

    fn read_dir_sync_cached(&self, dir: &Path) -> Arc<[DirEntryInfo]> {
        let now = Instant::now();
        if let Some(cached) = self.cache.read().get(dir)
            && !cached.stale
            && now.duration_since(cached.fetched_at) <= DIR_CACHE_TTL
        {
            let tick = self.access_clock.fetch_add(1, Ordering::Relaxed) + 1;
            cached.last_access.store(tick, Ordering::Relaxed);
            return Arc::clone(&cached.entries);
        }

        let entries = scan_dir_entries(dir);
        store_cached_dir(
            &self.cache,
            &self.access_clock,
            &self.revision,
            self.max_dirs,
            dir,
            Arc::clone(&entries),
            now,
        );
        entries
    }

    fn read_dir_nonblocking(
        &mut self,
        dir: &Path,
        allow_fast_sync_fallback: bool,
        notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> (Arc<[DirEntryInfo]>, bool) {
        let now = Instant::now();
        let (cached_entries, needs_refresh, is_miss) = {
            let guard = self.cache.read();
            if let Some(cached) = guard.get(dir) {
                let tick = self.access_clock.fetch_add(1, Ordering::Relaxed) + 1;
                cached.last_access.store(tick, Ordering::Relaxed);
                let age = now.duration_since(cached.fetched_at);
                if !cached.stale && age <= DIR_CACHE_TTL {
                    return (Arc::clone(&cached.entries), false);
                }
                if age <= DIR_CACHE_STALE_TTL {
                    (Arc::clone(&cached.entries), true, false)
                } else {
                    (Arc::from([]), true, true)
                }
            } else {
                (Arc::from([]), true, true)
            }
        };

        // Fast micro-budgeted sync fallback for uncached local (non-UNC) directories so typing
        // `cd ` returns live folders on the very first frame without blocking on huge/slow dirs.
        if is_miss && allow_fast_sync_fallback && !is_unc_path(dir) {
            match try_fast_sync_scan(dir) {
                FastScanOutcome::Complete(entries) => {
                    store_cached_dir(
                        &self.cache,
                        &self.access_clock,
                        &self.revision,
                        self.max_dirs,
                        dir,
                        Arc::clone(&entries),
                        Instant::now(),
                    );
                    return (entries, false);
                }
                FastScanOutcome::Partial(partial_entries) => {
                    self.schedule_bg_refresh(dir, notify);
                    return (partial_entries, true);
                }
            }
        }

        if needs_refresh {
            self.schedule_bg_refresh(dir, notify);
        }
        (cached_entries, needs_refresh)
    }

    fn ensure_bg_worker(&mut self) {
        if self.bg_thread.is_some() {
            return;
        }
        let cache = Arc::clone(&self.cache);
        let access_clock = Arc::clone(&self.access_clock);
        let revision = Arc::clone(&self.revision);
        let shared = Arc::clone(&self.bg_shared);
        let max_dirs = self.max_dirs;

        if let Ok(handle) = std::thread::Builder::new()
            .name("pawsh-intellisense-paths".to_string())
            .spawn(move || {
                loop {
                    let req = {
                        let mut q = shared.queue.lock();
                        while q.pending.is_none() && !q.closed {
                            shared.condvar.wait(&mut q);
                        }
                        if q.closed && q.pending.is_none() {
                            break;
                        }
                        let Some(next) = q.pending.take() else {
                            continue;
                        };
                        q.active_dir = Some(next.dir.clone());
                        q.active_notify.clone_from(&next.notify);
                        next
                    };

                    let entries = scan_dir_entries(&req.dir);
                    let now = Instant::now();
                    store_cached_dir(
                        &cache,
                        &access_clock,
                        &revision,
                        max_dirs,
                        &req.dir,
                        entries,
                        now,
                    );

                    let extra_notify = {
                        let mut q = shared.queue.lock();
                        q.active_dir = None;
                        q.active_notify.take()
                    };

                    if let Some(n) = req.notify {
                        n.notify_one();
                    }
                    if let Some(n) = extra_notify {
                        n.notify_one();
                    }
                }
            })
        {
            self.bg_thread = Some(handle);
        }
    }

    fn schedule_bg_refresh(&mut self, dir: &Path, notify: Option<&Arc<tokio::sync::Notify>>) {
        self.ensure_bg_worker();
        let mut q = self.bg_shared.queue.lock();
        if q.closed {
            return;
        }
        // If this exact directory is already being scanned right now, attach notify without
        // queuing a redundant scan.
        if q.active_dir.as_deref() == Some(dir) {
            if let Some(n) = notify {
                q.active_notify = Some(Arc::clone(n));
            }
            return;
        }
        // Latest-wins coalescing: overwrite any superseded pending directory immediately!
        q.pending = Some(PendingBgScan {
            dir: dir.to_path_buf(),
            notify: notify.cloned(),
        });
        self.bg_shared.condvar.notify_one();
    }
}

/// Checks whether `entry` passes `dirs_only`, hidden-file, and optional extension filters.
pub fn entry_matches_filters(
    entry: &DirEntryInfo,
    dirs_only: bool,
    show_hidden: bool,
    extensions: &[&str],
) -> bool {
    if dirs_only && !entry.is_dir {
        return false;
    }
    if !show_hidden && entry.is_hidden {
        return false;
    }
    if !entry.is_dir && !extensions.is_empty() {
        return filename_matches_extensions(&entry.name, extensions);
    }
    true
}

/// Formats a [`DirEntryInfo`] into a rich [`CompletionItem`] using quote-aware shell escaping.
pub fn format_entry_item(
    entry: &DirEntryInfo,
    display_prefix: &str,
    sep: char,
    dialect: ShellDialect,
    quote_state: QuoteState,
) -> CompletionItem {
    let display_name = if entry.is_dir {
        format!("{}{sep}", entry.name)
    } else {
        entry.name.clone()
    };
    let raw_joined = format!("{display_prefix}{display_name}");
    let insert_text = escape_for_shell(&raw_joined, dialect, quote_state, entry.is_dir);

    let (kind, description) = match (entry.is_dir, entry.is_symlink) {
        (true, true) => (CompletionKind::Directory, "Symlink directory"),
        (true, false) => (CompletionKind::Directory, "Directory"),
        (false, true) => (CompletionKind::File, "Symlink"),
        (false, false) => (CompletionKind::File, "File"),
    };

    let mut item = CompletionItem::new(display_name, insert_text, kind)
        .with_description(description)
        .with_source_tag("Path")
        .with_append_space(!entry.is_dir)
        .with_chains_next(entry.is_dir);
    if entry.is_symlink {
        item = item.with_detail("symlink");
    }
    item
}

fn filename_matches_extensions(name: &str, extensions: &[&str]) -> bool {
    let Some(ext) = Path::new(name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    extensions.iter().any(|allowed| {
        let trimmed = allowed.trim_start_matches('.');
        !trimmed.is_empty() && ext.eq_ignore_ascii_case(trimmed)
    })
}

fn inspect_dir_entry(item: &fs::DirEntry) -> DirEntryInfo {
    let name = item.file_name().to_string_lossy().into_owned();
    let is_hidden = name.starts_with('.');
    let ft = item.file_type().ok();
    let is_symlink = ft.as_ref().is_some_and(fs::FileType::is_symlink);
    let is_dir =
        ft.as_ref().is_some_and(fs::FileType::is_dir) || (is_symlink && item.path().is_dir());
    DirEntryInfo {
        name,
        is_dir,
        is_symlink,
        is_hidden,
    }
}

fn sort_and_cap_entries(mut entries: Vec<DirEntryInfo>) -> Arc<[DirEntryInfo]> {
    // Sort BEFORE capping: directories first, non-hidden before hidden, case-insensitive alpha.
    entries.sort_unstable_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.is_hidden.cmp(&b.is_hidden))
            .then_with(|| cmp_ascii_ci(&a.name, &b.name))
            .then_with(|| a.name.cmp(&b.name))
    });

    if entries.len() <= MAX_CACHED_DIRS_PER_LISTING {
        return Arc::from(entries);
    }

    let mut dir_count = 0usize;
    let mut file_count = 0usize;
    entries.retain(|entry| {
        if entry.is_dir {
            if dir_count < MAX_CACHED_DIRS_PER_LISTING {
                dir_count += 1;
                true
            } else {
                false
            }
        } else if file_count < MAX_CACHED_FILES_PER_LISTING {
            file_count += 1;
            true
        } else {
            false
        }
    });
    Arc::from(entries)
}

fn scan_dir_entries(dir: &Path) -> Arc<[DirEntryInfo]> {
    let mut entries = Vec::new();
    if let Ok(read_dir) = fs::read_dir(dir) {
        for item in read_dir.take(MAX_SCAN_ENTRIES).flatten() {
            entries.push(inspect_dir_entry(&item));
        }
    }
    sort_and_cap_entries(entries)
}

fn try_fast_sync_scan(dir: &Path) -> FastScanOutcome {
    let started = Instant::now();
    let Ok(read_dir) = fs::read_dir(dir) else {
        return FastScanOutcome::Complete(Arc::from([]));
    };

    let mut entries = Vec::with_capacity(64);
    for (idx, item_res) in read_dir.enumerate() {
        if idx >= FAST_SYNC_ENTRY_BUDGET {
            return FastScanOutcome::Partial(sort_and_cap_entries(entries));
        }
        if idx > 0 && idx.is_multiple_of(16) && started.elapsed() >= FAST_SYNC_TIME_BUDGET {
            return FastScanOutcome::Partial(sort_and_cap_entries(entries));
        }
        if let Ok(item) = item_res {
            entries.push(inspect_dir_entry(&item));
        }
    }

    FastScanOutcome::Complete(sort_and_cap_entries(entries))
}

fn store_cached_dir(
    cache: &Arc<RwLock<HashMap<PathBuf, CachedDir>>>,
    access_clock: &Arc<AtomicU64>,
    revision: &Arc<AtomicU64>,
    max_dirs: usize,
    dir: &Path,
    entries: Arc<[DirEntryInfo]>,
    now: Instant,
) {
    let tick = access_clock.fetch_add(1, Ordering::Relaxed) + 1;
    let mut guard = cache.write();

    if !guard.contains_key(dir) && guard.len() >= max_dirs {
        // First prune entries strictly older than the stale-while-revalidate window.
        guard.retain(|_, v| now.duration_since(v.fetched_at) <= DIR_CACHE_STALE_TTL);
        // True LRU eviction: evict only the least-recently-accessed directory so active CWD stays hot.
        while guard.len() >= max_dirs {
            let lru_key = guard
                .iter()
                .min_by_key(|(_, v)| v.last_access.load(Ordering::Relaxed))
                .map(|(k, _)| k.clone());
            if let Some(evict_key) = lru_key {
                guard.remove(&evict_key);
            } else {
                break;
            }
        }
    }

    let unchanged = guard
        .get(dir)
        .is_some_and(|prev| !prev.stale && prev.entries == entries);
    guard.insert(
        dir.to_path_buf(),
        CachedDir {
            fetched_at: now,
            stale: false,
            last_access: AtomicU64::new(tick),
            entries,
        },
    );
    if !unchanged {
        revision.fetch_add(1, Ordering::Release);
    }
}

fn cmp_ascii_ci(a: &str, b: &str) -> CmpOrdering {
    a.bytes()
        .map(|x| x.to_ascii_lowercase())
        .cmp(b.bytes().map(|x| x.to_ascii_lowercase()))
}

fn is_unc_path(dir: &Path) -> bool {
    let s = dir.to_string_lossy();
    s.starts_with("\\\\") || s.starts_with("//")
}

fn has_windows_drive_prefix(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/')
}

/// Translates an MSYS/Git-Bash drive path (`/c/...` or `/c`) into a Windows [`PathBuf`] (`C:\...`).
pub(crate) fn translate_msys_path(path: &str) -> Option<PathBuf> {
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b'/' {
        let drive = (bytes[1] as char).to_ascii_uppercase();
        let rest = &path[3..];
        let mut out = format!("{drive}:\\");
        if !rest.is_empty() {
            out.push_str(&rest.replace('/', "\\"));
        }
        return Some(PathBuf::from(out));
    }
    if bytes.len() == 2 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() {
        let drive = (bytes[1] as char).to_ascii_uppercase();
        return Some(PathBuf::from(format!("{drive}:\\")));
    }
    None
}

fn join_host_relative_path(base: &Path, rel: &str, dialect: Option<ShellDialect>) -> PathBuf {
    #[cfg(not(windows))]
    if rel.contains('\\')
        && (dialect.is_some_and(ShellDialect::is_windows_shell) || !base.join(rel).exists())
    {
        return base.join(rel.replace('\\', "/"));
    }
    #[cfg(windows)]
    let _ = dialect;
    base.join(rel)
}

pub(crate) fn resolve_cwd_path(cwd: Option<&str>) -> Option<PathBuf> {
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
            join_host_relative_path(&home, after_tilde, None)
        });
    }
    if cfg!(target_os = "windows")
        && let Some(msys) = translate_msys_path(raw)
    {
        return Some(msys);
    }
    Some(PathBuf::from(raw))
}

/// Splits a user-typed path token into:
/// `(resolved_directory_to_read, user_prefix_before_basename, basename_query, preferred_separator)`.
fn split_path_token_for_dialect(
    token: &str,
    cwd: Option<&str>,
    dialect: Option<ShellDialect>,
) -> Option<(PathBuf, String, String, char)> {
    let preferred_sep = if token.contains('/') {
        '/'
    } else if token.contains('\\')
        || has_windows_drive_prefix(token)
        || dialect.is_some_and(ShellDialect::is_windows_shell)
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
            join_host_relative_path(&home, dir_rel, dialect)
        };
        let display_prefix = format!("~{sep_char}{dir_rel}");
        return Some((resolved, display_prefix, query.to_string(), sep_char));
    }

    let (dir_part, query) = split_dir_and_query(token);
    let resolved = if dir_part.is_empty() {
        resolve_cwd_path(cwd)?
    } else if cfg!(target_os = "windows")
        && let Some(msys) = translate_msys_path(dir_part)
    {
        msys
    } else {
        let candidate_path = Path::new(dir_part);
        if candidate_path.is_absolute() || has_windows_drive_prefix(dir_part) {
            candidate_path.to_path_buf()
        } else {
            join_host_relative_path(&resolve_cwd_path(cwd)?, dir_part, dialect)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static TEST_DIR_SEQ: AtomicUsize = AtomicUsize::new(0);

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let path =
                std::env::temp_dir().join(format!("pawsh_path_test_{tag}_{pid}_{seq}_{nanos}"));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn str_path(&self) -> &str {
            self.path.to_str().expect("temp dir UTF-8")
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn detects_path_tokens_and_lists_temp_directory() {
        assert!(PathProvider::should_suggest_paths("./src", false));
        assert!(PathProvider::should_suggest_paths("../Cargo", false));
        assert!(PathProvider::should_suggest_paths("~/Docs", false));
        assert!(PathProvider::should_suggest_paths("C:\\Users", false));
        assert!(PathProvider::should_suggest_paths("foo", true));
        assert!(!PathProvider::should_suggest_paths("--flag", true));
        assert!(!PathProvider::should_suggest_paths("status", false));
        assert!(!PathProvider::should_suggest_paths("[Y/n]", true));
        assert!(!PathProvider::should_suggest_paths(
            "https://example.com/a",
            false
        ));
        assert!(!PathProvider::should_suggest_paths("user@host:/tmp", false));

        let temp = TempDirGuard::new("basic");
        fs::create_dir_all(temp.path().join("alpha_dir")).expect("mkdir alpha_dir");
        fs::write(temp.path().join("beta.txt"), b"hi").expect("write beta.txt");
        fs::write(temp.path().join(".hidden"), b"secret").expect("write .hidden");

        let mut provider = PathProvider::new();
        let sync_opts = PathCompleteOptions {
            allow_sync_fs: true,
            dialect: ShellDialect::Posix,
            ..PathCompleteOptions::default()
        };
        let res = provider
            .complete_paths_v2("./al", Some(temp.str_path()), &sync_opts, None)
            .expect("list ./al");
        assert_eq!(res.query_segment, "al");
        assert!(
            res.items
                .iter()
                .any(|e| e.label == "alpha_dir/" && e.kind == CompletionKind::Directory)
        );
        assert!(
            res.items
                .iter()
                .any(|e| e.label == "beta.txt" && e.kind == CompletionKind::File)
        );
        assert!(!res.items.iter().any(|e| e.label == ".hidden"));

        let hidden_res = provider
            .complete_paths_v2("./.", Some(temp.str_path()), &sync_opts, None)
            .expect("list ./.");
        assert_eq!(hidden_res.query_segment, ".");
        assert!(hidden_res.items.iter().any(|e| e.label == ".hidden"));

        // Unknown CWD must never fall back to Pawsh's process current_dir().
        assert!(
            provider
                .complete_paths_v2("", None, &sync_opts, None)
                .is_none()
        );

        // dirs_only filters out files cleanly.
        let dirs_opts = PathCompleteOptions {
            dirs_only: true,
            ..sync_opts
        };
        let dir_res = provider
            .complete_paths_v2("", Some(temp.str_path()), &dirs_opts, None)
            .expect("list dirs only");
        assert!(dir_res.items.iter().any(|e| e.label == "alpha_dir/"));
        assert!(!dir_res.items.iter().any(|e| e.label == "beta.txt"));
    }

    #[test]
    fn large_directory_sorts_folders_before_truncating() {
        let temp = TempDirGuard::new("large_dir");
        // Create 320 files and 15 directories (names starting with `z_` so they come late
        // alphabetically and likely late in inode order too).
        for i in 0..320 {
            fs::write(temp.path().join(format!("file_{i:04}.txt")), b"").expect("create file");
        }
        for i in 0..15 {
            fs::create_dir_all(temp.path().join(format!("z_folder_{i:02}"))).expect("create dir");
        }
        fs::create_dir_all(temp.path().join(".hidden_dir")).expect("create hidden dir");

        let mut provider = PathProvider::new();
        let opts = PathCompleteOptions {
            dirs_only: true,
            allow_sync_fs: true,
            ..PathCompleteOptions::default()
        };
        let res = provider
            .complete_paths_v2("", Some(temp.str_path()), &opts, None)
            .expect("complete_paths_v2");

        // All 15 non-hidden folders MUST be present (no 256 pre-sort truncation!).
        for i in 0..15 {
            let expected = format!("z_folder_{i:02}/");
            assert!(
                res.items
                    .iter()
                    .any(|it| it.label == expected && it.kind == CompletionKind::Directory),
                "missing folder {expected}"
            );
        }
        assert!(
            res.items
                .iter()
                .all(|it| it.kind == CompletionKind::Directory)
        );
    }

    #[test]
    fn lru_eviction_preserves_active_cwd_and_evicts_cold_dirs() {
        let d1 = TempDirGuard::new("lru1");
        let d2 = TempDirGuard::new("lru2");
        let d3 = TempDirGuard::new("lru3");
        fs::create_dir_all(d1.path().join("in_d1")).expect("d1 subdir");
        fs::create_dir_all(d2.path().join("in_d2")).expect("d2 subdir");
        fs::create_dir_all(d3.path().join("in_d3")).expect("d3 subdir");

        let mut provider = PathProvider::with_capacity(2);
        let opts = PathCompleteOptions {
            allow_sync_fs: true,
            dialect: ShellDialect::Posix,
            ..PathCompleteOptions::default()
        };

        // Load d1 and d2 into capacity-2 LRU cache.
        let _ = provider.complete_paths_v2("", Some(d1.str_path()), &opts, None);
        let _ = provider.complete_paths_v2("", Some(d2.str_path()), &opts, None);
        assert_eq!(provider.cached_dir_count(), 2);

        // Touch d1 (active CWD) so d2 becomes least-recently-used.
        let _ = provider.complete_paths_v2("", Some(d1.str_path()), &opts, None);

        // Loading d3 must evict cold d2, NEVER active d1!
        let _ = provider.complete_paths_v2("", Some(d3.str_path()), &opts, None);
        assert_eq!(provider.cached_dir_count(), 2);
        assert!(provider.contains_cached_dir(d1.path()));
        assert!(!provider.contains_cached_dir(d2.path()));
        assert!(provider.contains_cached_dir(d3.path()));
    }

    #[test]
    fn v2_completion_distinguishes_directory_vs_file_filters_extensions_and_quotes() {
        let temp = TempDirGuard::new("v2_kinds");
        fs::create_dir_all(temp.path().join("My Docs")).expect("mkdir My Docs");
        fs::write(temp.path().join("main.rs"), b"fn main() {}").expect("write main.rs");
        fs::write(temp.path().join("notes.md"), b"# notes").expect("write notes.md");
        fs::write(temp.path().join("My File.rs"), b"").expect("write My File.rs");

        let mut provider = PathProvider::new();
        let opts = PathCompleteOptions {
            dirs_only: false,
            extensions: &["rs"],
            dialect: ShellDialect::Posix,
            quote_state: QuoteState::None,
            allow_sync_fs: true,
            ..PathCompleteOptions::default()
        };
        let res = provider
            .complete_paths_v2("", Some(temp.str_path()), &opts, None)
            .expect("v2 result");

        // Directory is kept even when extension filter is active, with CompletionKind::Directory.
        let dir_item = res
            .items
            .iter()
            .find(|i| i.label == "My Docs/")
            .expect("My Docs/ dir");
        assert_eq!(dir_item.kind, CompletionKind::Directory);
        assert!(!dir_item.append_space);
        assert!(dir_item.chains_next);
        assert_eq!(dir_item.insert_text, r"My\ Docs/");

        // `.rs` files kept with CompletionKind::File; `.md` filtered out.
        let rs_item = res
            .items
            .iter()
            .find(|i| i.label == "main.rs")
            .expect("main.rs");
        assert_eq!(rs_item.kind, CompletionKind::File);
        assert!(rs_item.append_space);
        assert!(!rs_item.chains_next);
        assert!(!res.items.iter().any(|i| i.label == "notes.md"));

        // Open double quote keeps quote open for directory chaining and closes for files!
        let quoted_opts = PathCompleteOptions {
            dirs_only: false,
            extensions: &[],
            dialect: ShellDialect::Posix,
            quote_state: QuoteState::Double,
            allow_sync_fs: true,
            ..PathCompleteOptions::default()
        };
        let quoted_res = provider
            .complete_paths_v2("My ", Some(temp.str_path()), &quoted_opts, None)
            .expect("quoted result");
        let q_dir = quoted_res
            .items
            .iter()
            .find(|i| i.label == "My Docs/")
            .expect("quoted dir");
        assert_eq!(q_dir.insert_text, "\"My Docs/");
        let q_file = quoted_res
            .items
            .iter()
            .find(|i| i.label == "My File.rs")
            .expect("quoted file");
        assert_eq!(q_file.insert_text, "\"My File.rs\"");
    }

    #[test]
    fn windows_backslash_msys_and_fast_sync_first_frame_work() {
        let (dir, prefix, query, sep) =
            split_path_token_for_dialect("C:", None, Some(ShellDialect::PowerShell))
                .expect("drive C:");
        assert_eq!(dir, PathBuf::from("C:\\"));
        assert_eq!(prefix, "C:\\");
        assert_eq!(query, "");
        assert_eq!(sep, '\\');

        let (_, rel_prefix, rel_query, rel_sep) = split_path_token_for_dialect(
            r".\src\ma",
            Some(r"C:\repo"),
            Some(ShellDialect::PowerShell),
        )
        .expect("relative backslash path");
        assert_eq!(rel_prefix, r".\src\");
        assert_eq!(rel_query, "ma");
        assert_eq!(rel_sep, '\\');

        assert_eq!(
            translate_msys_path("/c/Users/dev"),
            Some(PathBuf::from(r"C:\Users\dev"))
        );
        assert_eq!(translate_msys_path("/d"), Some(PathBuf::from(r"D:\")));
        assert_eq!(translate_msys_path("/etc/hosts"), None);

        // First-frame interactive lookup (`allow_sync_fs = false`) on a normal local directory
        // returns live folders immediately via micro-budgeted fast-sync fallback!
        let temp = TempDirGuard::new("fast_sync");
        fs::create_dir_all(temp.path().join("docs")).expect("mkdir docs");
        fs::create_dir_all(temp.path().join("src").join("nested")).expect("mkdir src/nested");

        let mut provider = PathProvider::new();
        let opts = PathCompleteOptions {
            dirs_only: true,
            allow_sync_fs: false,
            allow_fast_sync_fallback: true,
            dialect: ShellDialect::Posix,
            ..PathCompleteOptions::default()
        };
        let first_frame = provider
            .complete_paths_v2("", Some(temp.str_path()), &opts, None)
            .expect("first frame");
        assert!(!first_frame.loading);
        assert!(first_frame.items.iter().any(|i| i.label == "docs/"));
        assert!(first_frame.items.iter().any(|i| i.label == "src/"));

        // Mark stale -> nonblocking lookup still serves cached entries immediately.
        provider.mark_all_stale();
        let (stale, _loading) = provider
            .lookup_dir_entries_v2(
                "",
                Some(temp.str_path()),
                ShellDialect::Posix,
                false,
                true,
                None,
            )
            .expect("stale hit");
        assert!(stale.entries.iter().any(|e| e.name == "docs"));

        // Relative Windows backslash paths resolve cleanly on Windows, Linux, and macOS while
        // preserving the user's `\` separator in `insert_text`.
        let mut ps_provider = PathProvider::new();
        let ps_opts = PathCompleteOptions {
            dirs_only: true,
            allow_sync_fs: true,
            dialect: ShellDialect::PowerShell,
            ..PathCompleteOptions::default()
        };
        let ps_rel = ps_provider
            .complete_paths_v2(r".\sr", Some(temp.str_path()), &ps_opts, None)
            .expect("PowerShell relative backslash path");
        assert_eq!(ps_rel.query_segment, "sr");
        assert!(
            ps_rel
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::Directory && i.insert_text == r".\src\"),
            "expected .\\src\\ completion on all host OSes, got: {:?}",
            ps_rel.items
        );
        let ps_nested = ps_provider
            .complete_paths_v2(r".\src\ne", Some(temp.str_path()), &ps_opts, None)
            .expect("PowerShell nested backslash path");
        assert_eq!(ps_nested.query_segment, "ne");
        assert!(
            ps_nested
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::Directory && i.insert_text == r".\src\nested\"),
            "expected .\\src\\nested\\ completion on all host OSes, got: {:?}",
            ps_nested.items
        );
    }

    #[test]
    fn symlink_to_directory_is_included_in_dirs_only_when_supported() {
        let temp = TempDirGuard::new("symlink_dir");
        let target_dir = temp.path().join("real_target");
        fs::create_dir_all(&target_dir).expect("mkdir real_target");
        let link_path = temp.path().join("linked_dir");

        #[cfg(unix)]
        let link_res = std::os::unix::fs::symlink(&target_dir, &link_path);
        #[cfg(windows)]
        let link_res = std::os::windows::fs::symlink_dir(&target_dir, &link_path);

        // On Windows without Developer Mode / Administrator privilege, `symlink_dir` returns
        // ERROR_PRIVILEGE_NOT_HELD (1314); skip gracefully only if symlink creation is denied.
        if link_res.is_err() {
            return;
        }

        let mut provider = PathProvider::new();
        let opts = PathCompleteOptions {
            dirs_only: true,
            allow_sync_fs: true,
            ..PathCompleteOptions::default()
        };
        let res = provider
            .complete_paths_v2("", Some(temp.str_path()), &opts, None)
            .expect("v2 symlink dir");
        let linked = res
            .items
            .iter()
            .find(|i| i.label == "linked_dir/")
            .expect("symlinked directory must appear in dirs_only");
        assert_eq!(linked.kind, CompletionKind::Directory);
        assert_eq!(linked.detail.as_deref(), Some("symlink"));
    }

    #[tokio::test]
    async fn background_prefetch_populates_cache_bumps_revision_and_notifies() {
        let temp = TempDirGuard::new("bg_prefetch");
        fs::create_dir_all(temp.path().join("alpha")).expect("mkdir alpha");
        fs::write(temp.path().join("readme.md"), b"hi").expect("write readme");

        let mut provider = PathProvider::new();
        let rev_before = provider.revision();
        let notify = Arc::new(tokio::sync::Notify::new());

        // Nonblocking miss with fast-sync disabled forces background worker path + notify.
        let opts = PathCompleteOptions {
            allow_sync_fs: false,
            allow_fast_sync_fallback: false,
            ..PathCompleteOptions::default()
        };
        let miss = provider
            .complete_paths_v2("", Some(temp.str_path()), &opts, Some(&notify))
            .expect("miss lookup");
        assert!(miss.loading);
        assert_eq!(miss.items.len(), 0);

        tokio::time::timeout(Duration::from_secs(2), notify.notified())
            .await
            .expect("bg scan should notify on completion");
        assert!(provider.revision() > rev_before);

        let hit = provider
            .complete_paths_v2("", Some(temp.str_path()), &opts, None)
            .expect("cached hit");
        assert!(!hit.loading);
        assert!(
            hit.items
                .iter()
                .any(|i| i.label == "alpha/" && i.kind == CompletionKind::Directory)
        );
        assert!(
            hit.items
                .iter()
                .any(|i| i.label == "readme.md" && i.kind == CompletionKind::File)
        );
    }
}
