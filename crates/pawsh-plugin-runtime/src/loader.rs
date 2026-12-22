//! External plugin directory discovery and pure-std debounced mtime + SHA-256 hot-reload watcher
//! monitoring `<config_dir>/plugins/external/<plugin_dir>/`.

use crate::manifest::ExternalPluginManifest;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Safety window for filesystem `mtime` granularity (analogous to Git's racy-stat check).
/// Once every file in a plugin directory is strictly older than this window, matching
/// `(mtime, len)` skips reading `plugin.toml`, parsing TOML, and SHA-256 hashing `.wasm`/`.lua`.
const RACY_MTIME_WINDOW: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileMetaStamp {
    modified: Option<SystemTime>,
    len: u64,
}

impl FileMetaStamp {
    fn from_metadata(meta: &std::fs::Metadata) -> Self {
        Self {
            modified: meta.modified().ok(),
            len: meta.len(),
        }
    }
}

fn read_file_meta_stamp(path: &Path) -> Option<FileMetaStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileMetaStamp::from_metadata(&meta))
}

fn is_stamp_clean(stamp: FileMetaStamp, read_started: SystemTime) -> bool {
    stamp
        .modified
        .and_then(|mtime| read_started.duration_since(mtime).ok())
        .is_some_and(|age| age >= RACY_MTIME_WINDOW)
}

fn read_file_with_stamp(path: &Path) -> Option<(Vec<u8>, FileMetaStamp, bool)> {
    let read_started = SystemTime::now();
    let mut file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let stamp = FileMetaStamp::from_metadata(&meta);
    let mut bytes = Vec::with_capacity(meta.len().min(8 * 1024 * 1024) as usize);
    file.read_to_end(&mut bytes).ok()?;
    let stat_clean = is_stamp_clean(stamp, read_started) && bytes.len() as u64 == stamp.len;
    Some((bytes, stamp, stat_clean))
}

#[derive(Clone, Debug)]
struct CachedDirFingerprint {
    fingerprint: PluginDirFingerprint,
    files: Vec<(PathBuf, FileMetaStamp)>,
    stat_clean: bool,
}

impl CachedDirFingerprint {
    fn matches_metadata(&self) -> bool {
        if !self.stat_clean || self.files.is_empty() {
            return false;
        }
        self.files
            .iter()
            .all(|(path, expected)| read_file_meta_stamp(path) == Some(*expected))
    }
}

/// Subdirectory relative to Pawsh's `<config_dir>` where third-party external plugins live.
pub const EXTERNAL_PLUGINS_REL_DIR: &str = "plugins/external";

/// Standard manifest filename inside every external plugin directory.
pub const PLUGIN_MANIFEST_FILENAME: &str = "plugin.toml";

/// Tuning parameters for the debounced external plugin hot-reload watcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalWatchOptions {
    /// Polling cadence for background watcher threads (default `300ms`).
    pub poll_interval: Duration,
    /// Quiet period required after the latest observed change before emitting reload events
    /// (default `250ms`).
    pub debounce: Duration,
}

impl Default for ExternalWatchOptions {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_millis(300),
            debounce: Duration::from_millis(250),
        }
    }
}

/// Live filesystem change event emitted for an external plugin directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalReloadEvent {
    Added(PathBuf),
    Modified(PathBuf),
    Removed(PathBuf),
}

/// Resolves `<config_dir>/plugins/external`.
pub fn external_plugins_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("plugins").join("external")
}

/// Discovers every immediate child directory under `root` containing a `plugin.toml` file,
/// sorted deterministically by path.
pub fn discover_external_plugin_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && path.join(PLUGIN_MANIFEST_FILENAME).is_file() {
            dirs.push(path);
        }
    }
    dirs.sort();
    dirs
}

/// Fingerprint combining file mtime, size, and SHA-256 content hash for an external plugin directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginDirFingerprint {
    pub content_sha256: [u8; 32],
    pub latest_mtime_nanos: u128,
}

/// Computes a deterministic SHA-256 + mtime fingerprint covering `plugin.toml` and its entrypoint
/// (plus any `.lua`/`.wasm` files in `dir` as fallback when `plugin.toml` is mid-edit).
pub fn fingerprint_plugin_dir(dir: &Path) -> Option<PluginDirFingerprint> {
    fingerprint_plugin_dir_cached(dir).map(|c| c.fingerprint)
}

fn fingerprint_plugin_dir_cached(dir: &Path) -> Option<CachedDirFingerprint> {
    let manifest_path = dir.join(PLUGIN_MANIFEST_FILENAME);
    let (manifest_bytes, manifest_stamp, manifest_clean) = read_file_with_stamp(&manifest_path)?;

    let mut hasher = Sha256::new();
    let mut latest_mtime = stamp_mtime_nanos(manifest_stamp);
    let mut tracked_files = vec![(manifest_path, manifest_stamp)];
    let mut all_clean = manifest_clean;

    hasher.update(b"manifest:");
    hasher.update((manifest_bytes.len() as u64).to_le_bytes());
    hasher.update(&manifest_bytes);

    let mut watched_files: Vec<PathBuf> = Vec::new();
    let mut resolved_entry = false;
    if let Ok(text) = std::str::from_utf8(&manifest_bytes)
        && let Ok(parsed) = ExternalPluginManifest::parse_toml(text)
        && let Ok(valid) = parsed.validate()
    {
        let entry_path = dir.join(&valid.entry_relative);
        if entry_path.is_file() {
            watched_files.push(entry_path);
            resolved_entry = true;
        }
    }

    // Fallback scan for immediate `.lua` / `.wasm` files so partial edits still trigger reload.
    if watched_files.is_empty() {
        // Without a validated explicit entrypoint, a new `.lua`/`.wasm` file could appear in
        // `dir` later without modifying `plugin.toml`, so keep `all_clean = false`.
        all_clean = false;
        if let Ok(rd) = std::fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_file()
                    && matches!(p.extension().and_then(|e| e.to_str()), Some("lua" | "wasm"))
                {
                    watched_files.push(p);
                }
            }
            watched_files.sort();
        }
    }

    for path in watched_files {
        hasher.update(b"entry:");
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            hasher.update(name.as_bytes());
        }
        hasher.update(b":");
        if let Some((bytes, stamp, clean)) = read_file_with_stamp(&path) {
            let mt = stamp_mtime_nanos(stamp);
            if mt > latest_mtime {
                latest_mtime = mt;
            }
            all_clean &= clean;
            tracked_files.push((path, stamp));
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(&bytes);
        } else {
            all_clean = false;
        }
    }

    let digest: [u8; 32] = hasher.finalize().into();
    Some(CachedDirFingerprint {
        fingerprint: PluginDirFingerprint {
            content_sha256: digest,
            latest_mtime_nanos: latest_mtime,
        },
        files: tracked_files,
        stat_clean: resolved_entry && all_clean,
    })
}

fn stamp_mtime_nanos(stamp: FileMetaStamp) -> u128 {
    stamp
        .modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

fn scan_all_fingerprints_cached(
    root: &Path,
    cache: &mut BTreeMap<PathBuf, CachedDirFingerprint>,
    mut hash_counter: Option<&mut u64>,
) -> BTreeMap<PathBuf, PluginDirFingerprint> {
    let dirs = discover_external_plugin_dirs(root);
    let mut map = BTreeMap::new();
    for dir in dirs {
        if let Some(cached) = cache.get(&dir)
            && cached.matches_metadata()
        {
            map.insert(dir, cached.fingerprint);
            continue;
        }
        if let Some(fresh) = fingerprint_plugin_dir_cached(&dir) {
            if let Some(counter) = hash_counter.as_deref_mut() {
                *counter += 1;
            }
            let fp = fresh.fingerprint;
            cache.insert(dir.clone(), fresh);
            map.insert(dir, fp);
        }
    }
    cache.retain(|dir, _| map.contains_key(dir));
    map
}

/// Deterministic, synchronous debounced polling state machine for external plugin hot-reload.
///
/// Can be driven directly via [`Self::poll_once`] (ideal for unit tests and host tick loops)
/// or hosted on a background thread via [`ExternalPluginWatcherHandle`].
pub struct ExternalPluginWatchState {
    root_dir: PathBuf,
    options: ExternalWatchOptions,
    committed: BTreeMap<PathBuf, PluginDirFingerprint>,
    dir_cache: BTreeMap<PathBuf, CachedDirFingerprint>,
    pending: Option<(BTreeMap<PathBuf, PluginDirFingerprint>, Instant)>,
    #[cfg(test)]
    hash_count: u64,
}

impl ExternalPluginWatchState {
    /// Captures the current directory fingerprints under `root_dir` as the baseline.
    pub fn new(root_dir: PathBuf, options: ExternalWatchOptions) -> Self {
        let mut dir_cache = BTreeMap::new();
        let committed = scan_all_fingerprints_cached(&root_dir, &mut dir_cache, None);
        Self {
            root_dir,
            options,
            committed,
            dir_cache,
            pending: None,
            #[cfg(test)]
            hash_count: 0,
        }
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Returns `true` when no external plugins are tracked and no debounced change is pending.
    pub fn is_idle_empty(&self) -> bool {
        self.committed.is_empty() && self.pending.is_none()
    }

    /// Executes one poll step at timestamp `now`, returning debounced [`ExternalReloadEvent`]s.
    pub fn poll_once(&mut self, now: Instant) -> Vec<ExternalReloadEvent> {
        // Fast path: when `plugins/external/` does not exist (the default for most users) and
        // we have no tracked plugins or pending debounce, skip all allocations and hashing.
        let Ok(entries) = std::fs::read_dir(&self.root_dir) else {
            if self.committed.is_empty() && self.pending.is_none() {
                self.dir_cache.clear();
                return Vec::new();
            }
            return self.apply_polled_snapshot(BTreeMap::new(), now);
        };

        // Fast metadata-only scan when no debounce is pending: if every discovered directory
        // matches its stat-clean `(mtime, len)` cache and the count matches `committed`, skip
        // reading `plugin.toml`, TOML parsing, SHA-256 hashing, and `BTreeMap` allocation.
        if self.pending.is_none() {
            let mut seen_count = 0usize;
            let mut all_clean_hits = true;
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() || !path.join(PLUGIN_MANIFEST_FILENAME).is_file() {
                    continue;
                }
                seen_count += 1;
                let Some(cached) = self.dir_cache.get(&path) else {
                    all_clean_hits = false;
                    break;
                };
                if !cached.matches_metadata()
                    || self.committed.get(&path) != Some(&cached.fingerprint)
                {
                    all_clean_hits = false;
                    break;
                }
            }
            if all_clean_hits && seen_count == self.committed.len() {
                return Vec::new();
            }
        }

        #[cfg(test)]
        let counter = Some(&mut self.hash_count);
        #[cfg(not(test))]
        let counter = None;
        let current = scan_all_fingerprints_cached(&self.root_dir, &mut self.dir_cache, counter);
        self.apply_polled_snapshot(current, now)
    }

    fn apply_polled_snapshot(
        &mut self,
        current: BTreeMap<PathBuf, PluginDirFingerprint>,
        now: Instant,
    ) -> Vec<ExternalReloadEvent> {
        if current == self.committed {
            self.pending = None;
            return Vec::new();
        }

        match &mut self.pending {
            Some((pending_snap, last_change)) => {
                if *pending_snap != current {
                    *pending_snap = current;
                    *last_change = now;
                    return Vec::new();
                }
                if now.saturating_duration_since(*last_change) < self.options.debounce {
                    return Vec::new();
                }
            }
            None => {
                if !self.options.debounce.is_zero() {
                    self.pending = Some((current, now));
                    return Vec::new();
                }
            }
        }

        let next = self.pending.take().map_or(current, |(snap, _)| snap);
        let events = diff_snapshots(&self.committed, &next);
        self.committed = next;
        events
    }
}

fn diff_snapshots(
    prev: &BTreeMap<PathBuf, PluginDirFingerprint>,
    next: &BTreeMap<PathBuf, PluginDirFingerprint>,
) -> Vec<ExternalReloadEvent> {
    let mut events = Vec::new();
    for dir in prev.keys() {
        if !next.contains_key(dir) {
            events.push(ExternalReloadEvent::Removed(dir.clone()));
        }
    }
    for (dir, fp) in next {
        match prev.get(dir) {
            None => events.push(ExternalReloadEvent::Added(dir.clone())),
            Some(old_fp) if old_fp.content_sha256 != fp.content_sha256 => {
                events.push(ExternalReloadEvent::Modified(dir.clone()));
            }
            Some(_) => {}
        }
    }
    events
}

#[derive(Debug, Default)]
struct StopSignal {
    stopped: Mutex<bool>,
    condvar: Condvar,
}

impl StopSignal {
    fn lock_unpoisoned(&self) -> std::sync::MutexGuard<'_, bool> {
        match self.stopped.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn is_stopped(&self) -> bool {
        *self.lock_unpoisoned()
    }

    fn signal_stop(&self) {
        let mut stopped = self.lock_unpoisoned();
        *stopped = true;
        self.condvar.notify_all();
    }

    fn wait_timeout(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut stopped = self.lock_unpoisoned();
        while !*stopped {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let remaining = deadline.saturating_duration_since(now);
            let (guard, result) = match self.condvar.wait_timeout(stopped, remaining) {
                Ok(pair) => pair,
                Err(poisoned) => poisoned.into_inner(),
            };
            stopped = guard;
            if result.timed_out() {
                return *stopped;
            }
        }
        true
    }
}

/// Background thread handle running [`ExternalPluginWatchState`] and pushing debounced
/// [`ExternalReloadEvent`] batches via callback or `mpsc::Receiver`.
///
/// Uses a `Condvar` wait loop so stopping or dropping wakes and joins the thread immediately.
pub struct ExternalPluginWatcherHandle {
    stop: Arc<StopSignal>,
    join: Option<JoinHandle<()>>,
}

impl ExternalPluginWatcherHandle {
    /// Spawns a background watcher thread delivering event batches over an `mpsc::Receiver`.
    pub fn spawn(
        root_dir: PathBuf,
        options: ExternalWatchOptions,
    ) -> Result<(Self, mpsc::Receiver<Vec<ExternalReloadEvent>>), std::io::Error> {
        let (tx, rx) = mpsc::channel();
        let handle =
            Self::spawn_with_callback(root_dir, options, move |events| tx.send(events).is_ok())?;
        Ok((handle, rx))
    }

    /// Spawns a background watcher thread invoking `on_events` directly on the watcher thread
    /// without an intermediate bridge thread or channel.
    ///
    /// Returning `false` from `on_events` signals that the consumer closed and terminates the
    /// watcher thread cleanly.
    pub fn spawn_with_callback<F>(
        root_dir: PathBuf,
        options: ExternalWatchOptions,
        mut on_events: F,
    ) -> Result<Self, std::io::Error>
    where
        F: FnMut(Vec<ExternalReloadEvent>) -> bool + Send + 'static,
    {
        let stop = Arc::new(StopSignal::default());
        let stop_bg = Arc::clone(&stop);
        let mut state = ExternalPluginWatchState::new(root_dir, options);
        let base_interval = options.poll_interval.max(Duration::from_millis(20));

        let join = std::thread::Builder::new()
            .name("pawsh-ext-plugin-watch".to_string())
            .spawn(move || {
                while !stop_bg.is_stopped() {
                    // When `plugins/external/` does not exist on disk and a normal (non-test)
                    // poll interval is configured, back off to ~1.5s to minimize idle wakeups.
                    let sleep_interval = if state.is_idle_empty()
                        && base_interval >= Duration::from_millis(200)
                        && !state.root_dir().exists()
                    {
                        (base_interval * 5).min(Duration::from_secs(2))
                    } else {
                        base_interval
                    };
                    if stop_bg.wait_timeout(sleep_interval) {
                        break;
                    }
                    let events = state.poll_once(Instant::now());
                    if !events.is_empty() && !on_events(events) {
                        break;
                    }
                }
            })?;

        Ok(Self {
            stop,
            join: Some(join),
        })
    }

    /// Signals the background thread immediately via `Condvar` and joins it cleanly.
    pub fn stop(&mut self) {
        self.stop.signal_stop();
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ExternalPluginWatcherHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;

    fn make_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pawsh-ext-loader-{label}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn external_watcher_skips_hashing_when_metadata_unchanged_and_handles_missing_root() {
        let root = make_temp_dir("meta-precheck");
        let missing = root.join("does-not-exist");
        let mut missing_watch =
            ExternalPluginWatchState::new(missing, ExternalWatchOptions::default());
        assert!(missing_watch.is_idle_empty());
        assert_eq!(missing_watch.poll_once(Instant::now()), Vec::new());
        assert_eq!(missing_watch.hash_count, 0);

        let p1 = root.join("plugin-a");
        let p2 = root.join("plugin-b");
        std::fs::create_dir_all(&p1).unwrap();
        std::fs::create_dir_all(&p2).unwrap();
        for (dir, id) in [(&p1, "com.test.a"), (&p2, "com.test.b")] {
            std::fs::write(
                dir.join(PLUGIN_MANIFEST_FILENAME),
                format!(
                    "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\nentry = \"init.lua\"\n"
                ),
            )
            .unwrap();
            std::fs::write(dir.join("init.lua"), "local x = 1\n").unwrap();
        }

        // Backdate mtimes beyond RACY_MTIME_WINDOW so baseline marks both directories stat-clean.
        let past = SystemTime::now() - Duration::from_secs(10);
        for path in [
            p1.join(PLUGIN_MANIFEST_FILENAME),
            p1.join("init.lua"),
            p2.join(PLUGIN_MANIFEST_FILENAME),
            p2.join("init.lua"),
        ] {
            let f = OpenOptions::new().write(true).open(&path).unwrap();
            f.set_modified(past).unwrap();
        }

        let mut watcher = ExternalPluginWatchState::new(
            root.clone(),
            ExternalWatchOptions {
                poll_interval: Duration::from_millis(20),
                debounce: Duration::from_millis(80),
            },
        );
        let t0 = Instant::now();
        for step in 0..5 {
            assert_eq!(
                watcher.poll_once(t0 + Duration::from_millis(step * 40)),
                Vec::new()
            );
        }
        assert_eq!(
            watcher.hash_count, 0,
            "unchanged stat-clean plugin dirs must perform zero reads/hashes"
        );

        // Modifying only plugin-a hashes ONLY plugin-a (plugin-b hits metadata cache).
        std::fs::write(p1.join("init.lua"), "local x = 2 -- changed\n").unwrap();
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t1), Vec::new());
        assert_eq!(watcher.hash_count, 1);

        let events = watcher.poll_once(t1 + Duration::from_millis(120));
        assert_eq!(events, vec![ExternalReloadEvent::Modified(p1)]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn external_watcher_callback_stops_immediately_via_condvar() {
        let root = make_temp_dir("condvar-stop");
        let mut handle = ExternalPluginWatcherHandle::spawn_with_callback(
            root.clone(),
            ExternalWatchOptions {
                poll_interval: Duration::from_secs(30),
                debounce: Duration::from_millis(50),
            },
            |_| true,
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let start = Instant::now();
        handle.stop();
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "Condvar stop took {:?}",
            start.elapsed()
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
