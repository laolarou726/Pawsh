//! External plugin directory discovery and pure-std debounced mtime + SHA-256 hot-reload watcher
//! monitoring `<config_dir>/plugins/external/<plugin_dir>/`.

use crate::manifest::ExternalPluginManifest;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, UNIX_EPOCH};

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
    let manifest_path = dir.join(PLUGIN_MANIFEST_FILENAME);
    let manifest_bytes = std::fs::read(&manifest_path).ok()?;

    let mut hasher = Sha256::new();
    let mut latest_mtime = file_mtime_nanos(&manifest_path);

    hasher.update(b"manifest:");
    hasher.update((manifest_bytes.len() as u64).to_le_bytes());
    hasher.update(&manifest_bytes);

    let mut watched_files: Vec<PathBuf> = Vec::new();
    if let Ok(text) = std::str::from_utf8(&manifest_bytes)
        && let Ok(parsed) = ExternalPluginManifest::parse_toml(text)
        && let Ok(valid) = parsed.validate()
    {
        let entry_path = dir.join(&valid.entry_relative);
        if entry_path.is_file() {
            watched_files.push(entry_path);
        }
    }

    // Fallback scan for immediate `.lua` / `.wasm` files so partial edits still trigger reload.
    if watched_files.is_empty()
        && let Ok(rd) = std::fs::read_dir(dir)
    {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file() && matches!(p.extension().and_then(|e| e.to_str()), Some("lua" | "wasm"))
            {
                watched_files.push(p);
            }
        }
        watched_files.sort();
    }

    for path in watched_files {
        let mt = file_mtime_nanos(&path);
        if mt > latest_mtime {
            latest_mtime = mt;
        }
        hasher.update(b"entry:");
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            hasher.update(name.as_bytes());
        }
        hasher.update(b":");
        if let Ok(bytes) = std::fs::read(&path) {
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(&bytes);
        }
    }

    let digest: [u8; 32] = hasher.finalize().into();
    Some(PluginDirFingerprint {
        content_sha256: digest,
        latest_mtime_nanos: latest_mtime,
    })
}

fn file_mtime_nanos(path: &Path) -> u128 {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

fn scan_all_fingerprints(root: &Path) -> BTreeMap<PathBuf, PluginDirFingerprint> {
    let mut map = BTreeMap::new();
    for dir in discover_external_plugin_dirs(root) {
        if let Some(fp) = fingerprint_plugin_dir(&dir) {
            map.insert(dir, fp);
        }
    }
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
    pending: Option<(BTreeMap<PathBuf, PluginDirFingerprint>, Instant)>,
}

impl ExternalPluginWatchState {
    /// Captures the current directory fingerprints under `root_dir` as the baseline.
    pub fn new(root_dir: PathBuf, options: ExternalWatchOptions) -> Self {
        let committed = scan_all_fingerprints(&root_dir);
        Self {
            root_dir,
            options,
            committed,
            pending: None,
        }
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Executes one poll step at timestamp `now`, returning debounced [`ExternalReloadEvent`]s.
    pub fn poll_once(&mut self, now: Instant) -> Vec<ExternalReloadEvent> {
        let current = scan_all_fingerprints(&self.root_dir);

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

/// Background thread handle running [`ExternalPluginWatchState`] and pushing debounced
/// [`ExternalReloadEvent`] batches over an `mpsc::Receiver`. Stops cleanly when dropped.
pub struct ExternalPluginWatcherHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl ExternalPluginWatcherHandle {
    pub fn spawn(
        root_dir: PathBuf,
        options: ExternalWatchOptions,
    ) -> Result<(Self, mpsc::Receiver<Vec<ExternalReloadEvent>>), std::io::Error> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let (tx, rx) = mpsc::channel();
        let mut state = ExternalPluginWatchState::new(root_dir, options);
        let interval = options.poll_interval.max(Duration::from_millis(20));

        let join = std::thread::Builder::new()
            .name("pawsh-ext-plugin-watch".to_string())
            .spawn(move || {
                while !stop_bg.load(Ordering::Acquire) {
                    std::thread::sleep(interval);
                    if stop_bg.load(Ordering::Acquire) {
                        break;
                    }
                    let events = state.poll_once(Instant::now());
                    if !events.is_empty() && tx.send(events).is_err() {
                        break;
                    }
                }
            })?;

        Ok((
            Self {
                stop,
                join: Some(join),
            },
            rx,
        ))
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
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
