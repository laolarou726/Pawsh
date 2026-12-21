use crate::app_config::{AppConfig, migrate_legacy_v0_table};
use crate::workspace::{WorkspaceState, WorkspaceStore};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use thiserror::Error;

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Errors returned while loading or persisting Pawsh configuration files.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse TOML configuration: {0}")]
    TomlDeserialize(#[from] toml::de::Error),
    #[error("failed to serialize TOML configuration: {0}")]
    TomlSerialize(#[from] toml::ser::Error),
    #[error("failed to parse/serialize JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Events emitted by Pawsh's external configuration & theme hot-reload watcher.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum ConfigWatchEvent {
    /// `config.toml` changed externally and parsed into a valid, clamped [`AppConfig`].
    ConfigReloaded(AppConfig),
    /// `config.toml` changed externally but failed to read or parse; the watcher preserves
    /// the last-known-good [`AppConfig`].
    ReloadFailed { path: PathBuf, error: String },
    /// One or more `themes/*.toml` files were added, modified, or removed externally.
    ThemesChanged(Vec<PathBuf>),
}

/// Tuning parameters for external configuration and custom theme watching.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigWatchOptions {
    /// Polling cadence for checking `config.toml` and `themes/*.toml` (default `250ms`).
    pub poll_interval: Duration,
    /// Quiet period required after the latest observed edit before emitting a reload event
    /// (default `300ms`).
    pub debounce: Duration,
    /// Whether to watch `<config_root>/themes/*.toml` alongside `config.toml` (default `true`).
    pub watch_themes: bool,
}

impl Default for ConfigWatchOptions {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_millis(250),
            debounce: Duration::from_millis(300),
            watch_themes: true,
        }
    }
}

#[derive(Debug, Default)]
struct SelfWriteTracker {
    config_write_generation: u64,
    last_config_hash: Option<[u8; 32]>,
    theme_write_generation: u64,
    known_theme_hashes: BTreeMap<PathBuf, ([u8; 32], u64)>,
}

/// Manages disk persistence for `config.toml`, `workspace.json`, `themes/*.toml`,
/// plugin-scoped data directories, and self-write-aware external hot-reload watching.
#[derive(Clone, Debug)]
pub struct ConfigStore {
    root_dir: PathBuf,
    self_writes: Arc<Mutex<SelfWriteTracker>>,
}

impl ConfigStore {
    /// Creates a store rooted at `<os_config_dir>/pawsh` (with fallback to `~/.config/pawsh`).
    pub fn default_location() -> Self {
        let base = dirs::config_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            root_dir: base.join("pawsh"),
            self_writes: Arc::new(Mutex::new(SelfWriteTracker::default())),
        }
    }

    /// Creates a store rooted at an explicit directory (useful for isolated tests).
    pub fn at_dir(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
            self_writes: Arc::new(Mutex::new(SelfWriteTracker::default())),
        }
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn config_path(&self) -> PathBuf {
        self.root_dir.join("config.toml")
    }

    pub fn themes_dir(&self) -> PathBuf {
        self.root_dir.join("themes")
    }

    pub fn workspace_path(&self) -> PathBuf {
        self.root_dir.join("workspace.json")
    }

    /// Returns a [`WorkspaceStore`] backed by `<root_dir>/workspace.json`.
    pub fn workspace_store(&self) -> WorkspaceStore {
        WorkspaceStore::in_config_dir(&self.root_dir)
    }

    /// Loads persisted [`WorkspaceState`] if `<root_dir>/workspace.json` exists.
    pub fn load_workspace_state(&self) -> Result<Option<WorkspaceState>, ConfigError> {
        self.workspace_store().load()
    }

    /// Atomically persists [`WorkspaceState`] to `<root_dir>/workspace.json`.
    pub fn save_workspace_state(&self, state: &WorkspaceState) -> Result<(), ConfigError> {
        self.workspace_store().save(state)
    }

    /// Removes `<root_dir>/workspace.json` if present.
    pub fn clear_workspace_state(&self) -> Result<(), ConfigError> {
        self.workspace_store().clear()
    }

    /// Returns a plugin-scoped data subdirectory under `<root_dir>/plugins/<sanitized_id>`.
    pub fn plugin_data_dir(&self, plugin_id: &str) -> PathBuf {
        let safe: String = plugin_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.root_dir.join("plugins").join(safe)
    }

    /// Loads `config.toml` if present, automatically migrating any legacy v0 top-level fields
    /// into `[plugins.settings.*]`. If missing, initializes it cleanly with [`AppConfig::default()`].
    pub fn load_config(&self) -> Result<AppConfig, ConfigError> {
        let path = self.config_path();
        if !path.exists() {
            let defaults = AppConfig::default();
            if let Err(err) = self.save_config(&defaults) {
                tracing::warn!(
                    ?err,
                    path = %path.display(),
                    "failed to write initial default config.toml; continuing with in-memory defaults"
                );
            }
            return Ok(defaults);
        }

        let (clamped, migrated) = parse_config_file(&path)?;

        if migrated {
            tracing::info!(
                path = %path.display(),
                "migrated legacy v0 config.toml keys into [plugins.settings.*]"
            );
            if let Err(err) = self.save_config(&clamped) {
                tracing::warn!(?err, "failed to persist migrated config.toml");
            }
        }

        Ok(clamped)
    }

    /// Loads and validates `config.toml` without creating or rewriting the file on disk.
    ///
    /// Used by the hot-reload watcher so inspecting external edits never writes back to disk.
    pub fn load_config_readonly(&self) -> Result<AppConfig, ConfigError> {
        let path = self.config_path();
        let (clamped, _) = parse_config_file(&path)?;
        Ok(clamped)
    }

    /// Loads `config.toml` and falls back to [`AppConfig::default()`] on any I/O or parse error.
    pub fn load_config_or_default(&self) -> AppConfig {
        match self.load_config() {
            Ok(cfg) => cfg,
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %self.config_path().display(),
                    "falling back to default Pawsh configuration"
                );
                AppConfig::default()
            }
        }
    }

    /// Atomically persists `config.toml` using write-temp-and-rename and records the content
    /// SHA-256 hash so any active hot-reload watcher ignores Pawsh's own write.
    pub fn save_config(&self, config: &AppConfig) -> Result<(), ConfigError> {
        let path = self.config_path();
        let sanitized = config.clamped();
        let serialized = toml::to_string_pretty(&sanitized)?;
        let bytes = serialized.as_bytes();
        let digest = sha256_bytes(bytes);

        let previous = {
            let mut tracker = lock_unpoisoned(&self.self_writes);
            let prev = (tracker.config_write_generation, tracker.last_config_hash);
            tracker.config_write_generation = tracker.config_write_generation.wrapping_add(1);
            tracker.last_config_hash = Some(digest);
            prev
        };

        if let Err(err) = atomic_write(&path, bytes) {
            let mut tracker = lock_unpoisoned(&self.self_writes);
            tracker.config_write_generation = previous.0;
            tracker.last_config_hash = previous.1;
            return Err(err);
        }

        Ok(())
    }

    /// Atomically persists a custom theme TOML file under `<root_dir>/themes/<file_name>` and
    /// records its SHA-256 hash so any active hot-reload watcher suppresses Pawsh's own write.
    pub fn save_theme_file(&self, file_name: &str, bytes: &[u8]) -> Result<PathBuf, ConfigError> {
        let target = self.themes_dir().join(file_name);
        let digest = sha256_bytes(bytes);
        let prev = {
            let mut tracker = lock_unpoisoned(&self.self_writes);
            let prev_gen = tracker.theme_write_generation;
            let next_gen = prev_gen.wrapping_add(1);
            tracker.theme_write_generation = next_gen;
            let prev_entry = tracker
                .known_theme_hashes
                .insert(target.clone(), (digest, next_gen));
            (prev_gen, prev_entry)
        };

        if let Err(err) = atomic_write(&target, bytes) {
            let mut tracker = lock_unpoisoned(&self.self_writes);
            tracker.theme_write_generation = prev.0;
            if let Some(old_entry) = prev.1 {
                tracker.known_theme_hashes.insert(target, old_entry);
            } else {
                tracker.known_theme_hashes.remove(&target);
            }
            return Err(err);
        }

        Ok(target)
    }

    /// Records raw bytes written internally to `config.toml` (e.g. by cloud sync) so any active
    /// hot-reload watcher suppresses duplicate self-write notifications.
    pub fn record_internal_config_bytes(&self, bytes: &[u8]) {
        let digest = sha256_bytes(bytes);
        let mut tracker = lock_unpoisoned(&self.self_writes);
        tracker.config_write_generation = tracker.config_write_generation.wrapping_add(1);
        tracker.last_config_hash = Some(digest);
    }

    /// Records raw bytes written internally to a theme file under `themes/*.toml` so any active
    /// hot-reload watcher suppresses duplicate self-write notifications.
    pub fn record_internal_theme_bytes(&self, path: impl Into<PathBuf>, bytes: &[u8]) {
        let digest = sha256_bytes(bytes);
        let mut tracker = lock_unpoisoned(&self.self_writes);
        let next_gen = tracker.theme_write_generation.wrapping_add(1);
        tracker.theme_write_generation = next_gen;
        tracker
            .known_theme_hashes
            .insert(path.into(), (digest, next_gen));
    }

    /// Spawns a zero-external-dependency debounced background watcher monitoring `config.toml`
    /// and (optionally) `themes/*.toml` for external edits.
    ///
    /// Dropping the returned [`ConfigWatcherHandle`] cleanly stops the background thread.
    pub fn watch_config(
        &self,
        initial_config: &AppConfig,
        options: ConfigWatchOptions,
    ) -> Result<(ConfigWatcherHandle, mpsc::Receiver<ConfigWatchEvent>), ConfigError> {
        ConfigWatcherHandle::spawn(self.clone(), initial_config, options)
    }

    /// Exposes atomic file writes for plugin stores (e.g. `themes/*.toml`).
    pub fn atomic_write_file(target: &Path, bytes: &[u8]) -> Result<(), ConfigError> {
        atomic_write(target, bytes)
    }
}

fn parse_config_file(path: &Path) -> Result<(AppConfig, bool), ConfigError> {
    let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    parse_config_str(&raw)
}

fn parse_config_str(raw: &str) -> Result<(AppConfig, bool), ConfigError> {
    let mut table: toml::Table = toml::from_str(raw)?;
    let migrated = migrate_legacy_v0_table(&mut table);
    let cfg: AppConfig = toml::Value::Table(table).try_into()?;
    Ok((cfg.clamped(), migrated))
}

/// Deterministic, synchronous polling & debounce state machine backing external hot-reload.
///
/// Can be driven directly via [`Self::poll_once`] (e.g. from custom schedulers or deterministic
/// unit tests) or hosted on a background thread via [`ConfigWatcherHandle`].
pub struct ConfigWatchState {
    store: ConfigStore,
    options: ConfigWatchOptions,
    last_known_good: AppConfig,
    last_known_good_revision: u64,
    last_seen_config_hash: Option<[u8; 32]>,
    seen_config_write_gen: u64,
    pending_config: Option<(Option<[u8; 32]>, Instant)>,
    last_seen_themes: BTreeMap<PathBuf, [u8; 32]>,
    seen_theme_write_gens: BTreeMap<PathBuf, u64>,
    pending_themes: Option<(BTreeMap<PathBuf, [u8; 32]>, Instant)>,
}

impl ConfigWatchState {
    /// Initializes watcher state by capturing the current disk digest of `config.toml` and
    /// `themes/*.toml` alongside the store's current self-write generation counters.
    pub fn new(
        store: ConfigStore,
        initial_config: &AppConfig,
        options: ConfigWatchOptions,
    ) -> Self {
        let last_seen_config_hash = read_file_digest(&store.config_path());
        let last_seen_themes = if options.watch_themes {
            scan_theme_digests(&store.themes_dir())
        } else {
            BTreeMap::new()
        };
        let (seen_config_write_gen, seen_theme_write_gens) = {
            let tracker = lock_unpoisoned(&store.self_writes);
            // Only mark a tracked theme write as already seen if its expected digest is already
            // present on disk; any in-flight write stays pending until observed on disk.
            let seen_themes = tracker
                .known_theme_hashes
                .iter()
                .filter(|(path, (expected_hash, _))| {
                    last_seen_themes.get(*path) == Some(expected_hash)
                })
                .map(|(path, &(_, write_gen))| (path.clone(), write_gen))
                .collect();
            let seen_config = if tracker.last_config_hash.is_none()
                || last_seen_config_hash == tracker.last_config_hash
            {
                tracker.config_write_generation
            } else {
                tracker.config_write_generation.wrapping_sub(1)
            };
            (seen_config, seen_themes)
        };

        Self {
            store,
            options,
            last_known_good: initial_config.clamped(),
            last_known_good_revision: 0,
            last_seen_config_hash,
            seen_config_write_gen,
            pending_config: None,
            last_seen_themes,
            seen_theme_write_gens,
            pending_themes: None,
        }
    }

    /// Returns the most recent valid [`AppConfig`] (preserved unchanged across invalid edits).
    pub fn last_known_good(&self) -> &AppConfig {
        &self.last_known_good
    }

    /// Monotonic counter incremented whenever [`Self::last_known_good`] updates (either from an
    /// external reload or a silently-consumed internal save).
    #[inline]
    pub const fn last_known_good_revision(&self) -> u64 {
        self.last_known_good_revision
    }

    /// Executes one poll step at timestamp `now`, returning any debounced [`ConfigWatchEvent`]s.
    pub fn poll_once(&mut self, now: Instant) -> Vec<ConfigWatchEvent> {
        let mut events = Vec::new();
        self.poll_config(now, &mut events);
        if self.options.watch_themes {
            self.poll_themes(now, &mut events);
        }
        events
    }

    fn poll_config(&mut self, now: Instant, events: &mut Vec<ConfigWatchEvent>) {
        let path = self.store.config_path();
        let current_bytes = std::fs::read(&path).ok();
        let current_hash = current_bytes.as_deref().map(sha256_bytes);

        // Suppress Pawsh's own atomic writes cleanly using write generation + SHA-256 digest.
        if self.try_consume_self_config_write(current_hash, current_bytes.as_deref()) {
            return;
        }

        if current_hash == self.last_seen_config_hash {
            self.pending_config = None;
            return;
        }

        match self.pending_config {
            Some((pending_hash, _)) if pending_hash == current_hash => {}
            _ => {
                self.pending_config = Some((current_hash, now));
            }
        }

        let Some((pending_hash, since)) = self.pending_config else {
            return;
        };
        if now.saturating_duration_since(since) < self.options.debounce {
            return;
        }

        self.pending_config = None;

        // Re-check self-write right as debounce matures in case an internal save just completed.
        if self.try_consume_self_config_write(pending_hash, current_bytes.as_deref()) {
            return;
        }

        if let Some(bytes) = current_bytes {
            match std::str::from_utf8(&bytes) {
                Ok(raw) => match parse_config_str(raw) {
                    Ok((cfg, _)) => {
                        self.last_known_good = cfg.clone();
                        self.last_known_good_revision =
                            self.last_known_good_revision.wrapping_add(1);
                        self.last_seen_config_hash = pending_hash;
                        events.push(ConfigWatchEvent::ConfigReloaded(cfg));
                    }
                    Err(err) => {
                        self.last_seen_config_hash = pending_hash;
                        events.push(ConfigWatchEvent::ReloadFailed {
                            path,
                            error: err.to_string(),
                        });
                    }
                },
                Err(err) => {
                    self.last_seen_config_hash = pending_hash;
                    events.push(ConfigWatchEvent::ReloadFailed {
                        path,
                        error: format!("invalid UTF-8 in config.toml: {err}"),
                    });
                }
            }
        } else {
            self.last_seen_config_hash = None;
            events.push(ConfigWatchEvent::ReloadFailed {
                path,
                error: "config.toml could not be read or was removed".to_string(),
            });
        }
    }

    fn try_consume_self_config_write(
        &mut self,
        current_hash: Option<[u8; 32]>,
        current_bytes: Option<&[u8]>,
    ) -> bool {
        let (write_gen, last_hash) = {
            let tracker = lock_unpoisoned(&self.store.self_writes);
            (tracker.config_write_generation, tracker.last_config_hash)
        };
        if write_gen != self.seen_config_write_gen
            && current_hash.is_some()
            && current_hash == last_hash
        {
            self.seen_config_write_gen = write_gen;
            self.last_seen_config_hash = current_hash;
            self.pending_config = None;
            if let Some(bytes) = current_bytes
                && let Ok(raw) = std::str::from_utf8(bytes)
                && let Ok((cfg, _)) = parse_config_str(raw)
            {
                self.last_known_good = cfg;
                self.last_known_good_revision = self.last_known_good_revision.wrapping_add(1);
            }
            return true;
        }
        false
    }

    fn consume_self_theme_writes(&mut self, current: &BTreeMap<PathBuf, [u8; 32]>) {
        let tracker = lock_unpoisoned(&self.store.self_writes);
        for (path, &(expected_hash, write_gen)) in &tracker.known_theme_hashes {
            let seen_gen = self.seen_theme_write_gens.get(path).copied().unwrap_or(0);
            if write_gen != seen_gen && current.get(path) == Some(&expected_hash) {
                self.seen_theme_write_gens.insert(path.clone(), write_gen);
                self.last_seen_themes.insert(path.clone(), expected_hash);
            }
        }
    }

    fn poll_themes(&mut self, now: Instant, events: &mut Vec<ConfigWatchEvent>) {
        let current = scan_theme_digests(&self.store.themes_dir());

        // Suppress theme files written internally by Pawsh (`save_theme_file` / `record_internal_theme_bytes`),
        // keeping in-flight entries pending until their expected digest actually appears on disk.
        self.consume_self_theme_writes(&current);

        if current == self.last_seen_themes {
            self.pending_themes = None;
            return;
        }

        match &self.pending_themes {
            Some((pending_map, _)) if pending_map == &current => {}
            _ => {
                self.pending_themes = Some((current, now));
            }
        }

        let ready = self.pending_themes.as_ref().is_some_and(|(_, since)| {
            now.saturating_duration_since(*since) >= self.options.debounce
        });
        if !ready {
            return;
        }

        let Some((snapshot, _)) = self.pending_themes.take() else {
            return;
        };
        // Re-check internal theme writes right as debounce matures (matching `poll_config`).
        self.consume_self_theme_writes(&snapshot);
        let changed = diff_theme_digests(&self.last_seen_themes, &snapshot);
        self.last_seen_themes = snapshot;
        if !changed.is_empty() {
            events.push(ConfigWatchEvent::ThemesChanged(changed));
        }
    }
}

/// Handle owning a background thread watching `config.toml` and `themes/*.toml` for external edits.
///
/// Stopping or dropping this handle terminates the background thread cleanly.
pub struct ConfigWatcherHandle {
    stop: Arc<AtomicBool>,
    last_known_good: Arc<RwLock<AppConfig>>,
    thread: Option<JoinHandle<()>>,
}

impl ConfigWatcherHandle {
    /// Spawns a background hot-reload watcher thread and returns its handle + event receiver.
    pub fn spawn(
        store: ConfigStore,
        initial_config: &AppConfig,
        options: ConfigWatchOptions,
    ) -> Result<(Self, mpsc::Receiver<ConfigWatchEvent>), ConfigError> {
        let clamped_initial = initial_config.clamped();
        let config_path = store.config_path();
        let stop = Arc::new(AtomicBool::new(false));
        let last_known_good = Arc::new(RwLock::new(clamped_initial.clone()));
        let (tx, rx) = mpsc::channel();

        let stop_bg = Arc::clone(&stop);
        let lkg_bg = Arc::clone(&last_known_good);
        let poll_interval = options.poll_interval.max(Duration::from_millis(10));
        let mut state = ConfigWatchState::new(store, &clamped_initial, options);

        let handle = std::thread::Builder::new()
            .name("pawsh-config-watch".to_string())
            .spawn(move || {
                let slice = Duration::from_millis(25);
                while !stop_bg.load(Ordering::Acquire) {
                    let prev_lkg_rev = state.last_known_good_revision();
                    let events = state.poll_once(Instant::now());
                    if state.last_known_good_revision() != prev_lkg_rev {
                        let mut guard = match lkg_bg.write() {
                            Ok(g) => g,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        *guard = state.last_known_good().clone();
                    }
                    for event in events {
                        if tx.send(event).is_err() {
                            return;
                        }
                    }

                    // Sleep in small slices so `stop()` / `Drop` wakes quickly.
                    let mut remaining = poll_interval;
                    while !remaining.is_zero() && !stop_bg.load(Ordering::Acquire) {
                        let step = remaining.min(slice);
                        std::thread::sleep(step);
                        remaining = remaining.saturating_sub(step);
                    }
                }
            })
            .map_err(|source| ConfigError::Io {
                path: config_path,
                source,
            })?;

        Ok((
            Self {
                stop,
                last_known_good,
                thread: Some(handle),
            },
            rx,
        ))
    }

    /// Returns a clone of the most recent valid [`AppConfig`] preserved by this watcher.
    pub fn last_known_good(&self) -> AppConfig {
        match self.last_known_good.read() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Stops the background watcher thread and waits for it to exit cleanly.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ConfigWatcherHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn read_file_digest(path: &Path) -> Option<[u8; 32]> {
    let bytes = std::fs::read(path).ok()?;
    Some(sha256_bytes(&bytes))
}

fn scan_theme_digests(themes_dir: &Path) -> BTreeMap<PathBuf, [u8; 32]> {
    let mut map = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(themes_dir) else {
        return map;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let is_toml = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"));
        if !is_toml {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&path) {
            map.insert(path, sha256_bytes(&bytes));
        }
    }
    map
}

fn diff_theme_digests(
    before: &BTreeMap<PathBuf, [u8; 32]>,
    after: &BTreeMap<PathBuf, [u8; 32]>,
) -> Vec<PathBuf> {
    let mut changed = BTreeSet::new();
    for (path, hash) in after {
        if before.get(path) != Some(hash) {
            changed.insert(path.clone());
        }
    }
    for path in before.keys() {
        if !after.contains_key(path) {
            changed.insert(path.clone());
        }
    }
    changed.into_iter().collect()
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Computes a pure-Rust FIPS 180-4 SHA-256 digest of `data` with zero external dependencies.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];

    let mut state: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut out = [0u8; 32];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Atomically writes `bytes` to `target` by creating a unique sibling temp file,
/// flushing with `sync_all`, and renaming it into place.
pub fn atomic_write(target: &Path, bytes: &[u8]) -> Result<(), ConfigError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
        path: parent.to_path_buf(),
        source,
    })?;

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let pid = std::process::id();
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{pid}.{seq}"));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(source) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(ConfigError::Io {
            path: tmp_path,
            source,
        });
    }

    if let Err(err) = rename_replacing(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(ConfigError::Io {
            path: target.to_path_buf(),
            source: err,
        });
    }

    Ok(())
}

fn rename_replacing(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) if to.exists() => {
            std::fs::remove_file(to)?;
            std::fs::rename(from, to)
        }
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::CursorStyle;
    use tempfile::TempDir;

    fn hex_digest(bytes: &[u8]) -> String {
        use std::fmt::Write as _;
        let mut s = String::with_capacity(64);
        for b in sha256_bytes(bytes) {
            let _ = write!(s, "{b:02x}");
        }
        s
    }

    #[test]
    fn sha256_matches_fips_180_4_test_vectors() {
        assert_eq!(
            hex_digest(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex_digest(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex_digest(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn missing_config_gracefully_creates_default_file() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        assert!(!store.config_path().exists());

        let loaded = store.load_config().unwrap();
        assert_eq!(loaded, AppConfig::default());
        assert!(store.config_path().exists());

        let reloaded = store.load_config().unwrap();
        assert_eq!(reloaded, AppConfig::default());
    }

    #[test]
    fn config_store_atomic_save_and_reload_leaves_no_temp_files() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());

        let mut cfg = AppConfig::default();
        cfg.terminal.cursor_style = CursorStyle::Beam;
        cfg.terminal.bold_as_bright = false;
        cfg.plugins.set_enabled("pawsh.ssh", false);
        cfg.plugins.set_raw(
            "pawsh.themes",
            toml::Value::Table(toml::Table::from_iter([(
                "active_theme".to_string(),
                toml::Value::String("rose-pine".to_string()),
            )])),
        );

        store.save_config(&cfg).unwrap();
        let loaded = store.load_config().unwrap();
        assert_eq!(loaded, cfg);

        let entries: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        assert_eq!(entries, vec!["config.toml".to_string()]);
    }

    #[test]
    fn load_config_clamps_out_of_range_and_migrates_legacy_v0() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        std::fs::write(
            store.config_path(),
            r#"
active_theme = "nord"
sidebar_open = false

[acrylic]
backdrop_mode = "acrylic"
window_opacity = 0.80
show_status_bar = true

[terminal]
font_size = 2.0
scrollback_lines = 10
"#,
        )
        .unwrap();

        let loaded = store.load_config().unwrap();
        assert_eq!(loaded.terminal.font_size, 9.0);
        assert_eq!(loaded.terminal.scrollback_lines, 500);
        assert_eq!(
            loaded
                .plugins
                .raw_settings("pawsh.themes")
                .and_then(|v| v.get("active_theme"))
                .and_then(|v| v.as_str()),
            Some("nord")
        );
        assert_eq!(
            loaded
                .plugins
                .raw_settings("pawsh.ssh")
                .and_then(|v| v.get("sidebar_open"))
                .and_then(toml::Value::as_bool),
            Some(false)
        );
    }

    #[test]
    fn config_store_preserves_font_fallback_chain() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());

        std::fs::write(
            store.config_path(),
            r#"
[terminal]
font_family = "SF Mono"
font_size = 13.5
"#,
        )
        .unwrap();

        let mut loaded = store.load_config().unwrap();
        assert_eq!(loaded.terminal.font_family, "SF Mono");
        assert_ne!(loaded.terminal.font_fallbacks, [] as [String; 0]);

        loaded.terminal.set_font_chain(vec![
            "Symbols Nerd Font Mono".to_string(),
            "JetBrains Mono".to_string(),
            "PingFang SC".to_string(),
        ]);
        store.save_config(&loaded).unwrap();

        let reloaded = store.load_config().unwrap();
        assert_eq!(
            reloaded.terminal.font_chain(),
            vec![
                "Symbols Nerd Font Mono".to_string(),
                "JetBrains Mono".to_string(),
                "PingFang SC".to_string(),
            ]
        );
    }

    #[test]
    fn watcher_suppresses_self_writes_debounces_external_edits_and_preserves_last_known_good() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        let initial = store.load_config().unwrap();

        let opts = ConfigWatchOptions {
            poll_interval: Duration::from_millis(20),
            debounce: Duration::from_millis(200),
            watch_themes: true,
        };
        let mut watcher = ConfigWatchState::new(store.clone(), &initial, opts);
        let t0 = Instant::now();

        // 1. Pawsh's own atomic save is cleanly ignored (even after debounce elapses).
        let mut internal_cfg = initial;
        internal_cfg.terminal.font_size = 15.0;
        store.save_config(&internal_cfg).unwrap();
        assert_eq!(watcher.poll_once(t0), Vec::new());
        assert_eq!(
            watcher.poll_once(t0 + Duration::from_millis(500)),
            Vec::new()
        );
        assert_eq!(watcher.last_known_good().terminal.font_size, 15.0);

        // 2. External edit triggers reload ONLY after debounce settles.
        std::fs::write(store.config_path(), "[terminal]\nfont_size = 18.0\n").unwrap();
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t1), Vec::new());
        assert_eq!(
            watcher.poll_once(t1 + Duration::from_millis(100)),
            Vec::new()
        );
        let events = watcher.poll_once(t1 + Duration::from_millis(210));
        assert_eq!(events.len(), 1);
        match &events[0] {
            ConfigWatchEvent::ConfigReloaded(cfg) => {
                assert_eq!(cfg.terminal.font_size, 18.0);
            }
            other => panic!("expected ConfigReloaded, got {other:?}"),
        }
        assert_eq!(watcher.last_known_good().terminal.font_size, 18.0);

        // 3. Invalid external TOML emits ReloadFailed and preserves last-known-good (18.0).
        std::fs::write(store.config_path(), "[terminal\nbroken = [[\n").unwrap();
        let t2 = t1 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t2), Vec::new());
        let bad_events = watcher.poll_once(t2 + Duration::from_millis(250));
        assert_eq!(bad_events.len(), 1);
        assert!(matches!(
            &bad_events[0],
            ConfigWatchEvent::ReloadFailed { path, error }
            if path == &store.config_path() && !error.is_empty()
        ));
        assert_eq!(watcher.last_known_good().terminal.font_size, 18.0);

        // Subsequent polls while broken file is unchanged must NOT spam ReloadFailed.
        assert_eq!(
            watcher.poll_once(t2 + Duration::from_millis(600)),
            Vec::new()
        );

        // 4. Fixing the file externally triggers ConfigReloaded cleanly (even reverting to 15.0!).
        let revert_toml = toml::to_string_pretty(&internal_cfg).unwrap();
        std::fs::write(store.config_path(), revert_toml).unwrap();
        let t3 = t2 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t3), Vec::new());
        let fixed_events = watcher.poll_once(t3 + Duration::from_millis(250));
        assert_eq!(fixed_events.len(), 1);
        match &fixed_events[0] {
            ConfigWatchEvent::ConfigReloaded(cfg) => {
                assert_eq!(cfg.terminal.font_size, 15.0);
            }
            other => panic!("expected ConfigReloaded after fix, got {other:?}"),
        }
    }

    #[test]
    fn watcher_tracks_themes_directory_and_suppresses_internal_theme_saves() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        let initial = store.load_config().unwrap();
        let opts = ConfigWatchOptions {
            poll_interval: Duration::from_millis(20),
            debounce: Duration::from_millis(100),
            watch_themes: true,
        };
        let mut watcher = ConfigWatchState::new(store.clone(), &initial, opts);
        let t0 = Instant::now();

        // Internal theme write via ConfigStore::save_theme_file is suppressed.
        let internal_path = store
            .save_theme_file("internal.toml", b"id = \"internal\"\n")
            .unwrap();
        assert_eq!(watcher.poll_once(t0), Vec::new());
        assert_eq!(
            watcher.poll_once(t0 + Duration::from_millis(200)),
            Vec::new()
        );

        // Hidden temp files are ignored.
        let hidden = store.themes_dir().join(".scratch.toml.tmp");
        std::fs::write(&hidden, b"tmp").unwrap();
        assert_eq!(
            watcher.poll_once(t0 + Duration::from_millis(400)),
            Vec::new()
        );
        let _ = std::fs::remove_file(&hidden);

        // External theme file addition triggers ThemesChanged after debounce.
        let ext_path = store.themes_dir().join("solarized.toml");
        std::fs::write(&ext_path, b"id = \"solarized\"\n").unwrap();
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t1), Vec::new());
        let added = watcher.poll_once(t1 + Duration::from_millis(120));
        assert_eq!(
            added,
            vec![ConfigWatchEvent::ThemesChanged(vec![ext_path.clone()])]
        );

        // External deletion also triggers ThemesChanged.
        std::fs::remove_file(&ext_path).unwrap();
        let t2 = t1 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t2), Vec::new());
        let removed = watcher.poll_once(t2 + Duration::from_millis(120));
        assert_eq!(
            removed,
            vec![ConfigWatchEvent::ThemesChanged(vec![ext_path])]
        );
        assert!(internal_path.exists());
    }

    #[test]
    fn background_watcher_thread_delivers_events_and_stops_cleanly() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        let initial = store.load_config().unwrap();

        let (mut handle, rx) = store
            .watch_config(
                &initial,
                ConfigWatchOptions {
                    poll_interval: Duration::from_millis(15),
                    debounce: Duration::from_millis(40),
                    watch_themes: true,
                },
            )
            .unwrap();

        // External edit -> ConfigReloaded delivered over channel.
        std::fs::write(store.config_path(), "[terminal]\nfont_size = 19.5\n").unwrap();
        let ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        match ev {
            ConfigWatchEvent::ConfigReloaded(cfg) => assert_eq!(cfg.terminal.font_size, 19.5),
            other => panic!("expected ConfigReloaded, got {other:?}"),
        }
        assert_eq!(handle.last_known_good().terminal.font_size, 19.5);

        // Invalid TOML over background thread -> ReloadFailed, last_known_good stays 19.5.
        std::fs::write(store.config_path(), "[terminal\nbad = !!\n").unwrap();
        let err_ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(err_ev, ConfigWatchEvent::ReloadFailed { .. }));
        assert_eq!(handle.last_known_good().terminal.font_size, 19.5);

        handle.stop();
    }

    #[test]
    fn watcher_coalesces_rapid_burst_edits_within_debounce_window() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        let initial = store.load_config().unwrap();
        let opts = ConfigWatchOptions {
            poll_interval: Duration::from_millis(20),
            debounce: Duration::from_millis(200),
            watch_themes: false,
        };
        let mut watcher = ConfigWatchState::new(store.clone(), &initial, opts);
        let t0 = Instant::now();

        // First edit observed at t0
        std::fs::write(store.config_path(), "[terminal]\nfont_size = 16.0\n").unwrap();
        assert_eq!(watcher.poll_once(t0), Vec::new());

        // Second edit observed at t0 + 100ms resets debounce timer
        std::fs::write(store.config_path(), "[terminal]\nfont_size = 21.0\n").unwrap();
        assert_eq!(
            watcher.poll_once(t0 + Duration::from_millis(100)),
            Vec::new()
        );

        // At t0 + 250ms only 150ms elapsed since second edit -> still quiet
        assert_eq!(
            watcher.poll_once(t0 + Duration::from_millis(250)),
            Vec::new()
        );

        // At t0 + 310ms (>= 200ms after second edit) -> single coalesced ConfigReloaded(21.0)
        let events = watcher.poll_once(t0 + Duration::from_millis(310));
        assert_eq!(events.len(), 1);
        match &events[0] {
            ConfigWatchEvent::ConfigReloaded(cfg) => assert_eq!(cfg.terminal.font_size, 21.0),
            other => panic!("expected ConfigReloaded, got {other:?}"),
        }
    }

    #[test]
    fn watcher_suppresses_mid_write_internal_theme_save_and_rechecks_at_debounce() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        let initial = store.load_config().unwrap();
        std::fs::create_dir_all(store.themes_dir()).unwrap();

        let opts = ConfigWatchOptions {
            poll_interval: Duration::from_millis(20),
            debounce: Duration::from_millis(100),
            watch_themes: true,
        };
        let mut watcher = ConfigWatchState::new(store.clone(), &initial, opts);
        let t0 = Instant::now();

        // 1. Mid-write race: internal write is recorded BEFORE the file lands on disk.
        let theme_path = store.themes_dir().join("in-flight.toml");
        let theme_bytes = b"id = \"in-flight\"\n";
        store.record_internal_theme_bytes(&theme_path, theme_bytes);

        // Background poll lands while atomic_write hasn't renamed the file yet.
        assert_eq!(watcher.poll_once(t0), Vec::new());

        // Atomic write finishes on disk; subsequent polls must still suppress the self-write.
        std::fs::write(&theme_path, theme_bytes).unwrap();
        let t1 = t0 + Duration::from_millis(30);
        assert_eq!(watcher.poll_once(t1), Vec::new());
        assert_eq!(
            watcher.poll_once(t1 + Duration::from_millis(150)),
            Vec::new()
        );

        // 2. Subsequent external edit + revert back to `theme_bytes` MUST still be detected.
        let ext_bytes = b"id = \"in-flight\"\n# edited\n";
        std::fs::write(&theme_path, ext_bytes).unwrap();
        let t2 = t1 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t2), Vec::new());
        assert_eq!(
            watcher.poll_once(t2 + Duration::from_millis(120)),
            vec![ConfigWatchEvent::ThemesChanged(vec![theme_path.clone()])]
        );

        std::fs::write(&theme_path, theme_bytes).unwrap();
        let t3 = t2 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t3), Vec::new());
        assert_eq!(
            watcher.poll_once(t3 + Duration::from_millis(120)),
            vec![ConfigWatchEvent::ThemesChanged(vec![theme_path.clone()])]
        );

        // 3. Re-check at debounce maturity: write observed first, marked internal before debounce fires.
        let late_bytes = b"id = \"late-internal\"\n";
        std::fs::write(&theme_path, late_bytes).unwrap();
        let t4 = t3 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t4), Vec::new());
        store.record_internal_theme_bytes(&theme_path, late_bytes);
        assert_eq!(
            watcher.poll_once(t4 + Duration::from_millis(120)),
            Vec::new()
        );
    }

    #[test]
    fn background_watcher_syncs_last_known_good_on_internal_save_without_emitting_event() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        let initial = store.load_config().unwrap();

        let (mut handle, rx) = store
            .watch_config(
                &initial,
                ConfigWatchOptions {
                    poll_interval: Duration::from_millis(15),
                    debounce: Duration::from_millis(40),
                    watch_themes: false,
                },
            )
            .unwrap();

        let mut internal_cfg = initial;
        internal_cfg.terminal.font_size = 17.5;
        store.save_config(&internal_cfg).unwrap();

        // Wait until the background thread consumes the internal save cleanly.
        let deadline = Instant::now() + Duration::from_secs(2);
        while (handle.last_known_good().terminal.font_size - 17.5).abs() > f32::EPSILON
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(handle.last_known_good().terminal.font_size, 17.5);
        // Must NOT have emitted a spurious ConfigReloaded event for the self-write.
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));

        // Subsequent invalid external edit preserves the internal-saved last-known-good (17.5).
        std::fs::write(store.config_path(), "[terminal\ninvalid = !!!\n").unwrap();
        let err_ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(err_ev, ConfigWatchEvent::ReloadFailed { .. }));
        assert_eq!(handle.last_known_good().terminal.font_size, 17.5);

        handle.stop();
    }
}
