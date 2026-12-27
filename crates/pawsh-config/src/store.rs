use crate::app_config::AppConfig;
use crate::launch_configs::{
    LAUNCH_CONFIGS_FILENAME, LaunchConfigStore, LaunchConfigsFile, WORKSPACE_TRUST_FILENAME,
    WorkspaceTrustFile, WorkspaceTrustStore,
};
use crate::migrations::{
    CURRENT_CONFIG_VERSION, MigrationOutcome, backup_pre_migration_bytes, migrate_config_table,
};
use crate::recent_workspaces::{RecentWorkspacesState, RecentWorkspacesStore};
use crate::recovery::{
    ConfigRecoveryState, RecoveryTracker, extract_toml_error_details, extract_utf8_error_details,
};
use crate::schema::{ensure_schema_directive, extract_schema_directive};
use crate::unknown_keys::{ConfigLoadReport, UnknownKeysReport, detect_unknown_keys};
use crate::workspace::{WorkspaceState, WorkspaceStore};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, RwLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use thiserror::Error;

/// Safety window for filesystem `mtime` granularity (analogous to Git's racy-stat check).
///
/// While a file's modification timestamp is newer than `SystemTime::now() - RACY_MTIME_WINDOW`,
/// rapid same-length writes can share the same coarse timestamp on some filesystems, so we
/// still read and hash to guarantee zero missed updates. Once `mtime` is strictly older than
/// this window, matching `(mtime, len)` skips both file reads and SHA-256 hashing.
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

#[derive(Clone, Copy, Debug)]
struct CachedFileDigest {
    stamp: FileMetaStamp,
    hash: [u8; 32],
    stat_clean: bool,
}

fn is_stamp_clean(stamp: FileMetaStamp, read_started: SystemTime) -> bool {
    stamp
        .modified
        .and_then(|mtime| read_started.duration_since(mtime).ok())
        .is_some_and(|age| age >= RACY_MTIME_WINDOW)
}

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
    #[error("config.toml is in read-only recovery mode ({path}): {reason}")]
    ReadOnlyRecovery {
        path: PathBuf,
        backup_path: Option<PathBuf>,
        reason: String,
    },
}

/// Events emitted by Pawsh's external configuration & theme hot-reload watcher.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "ConfigReloaded is the primary hot-reload event variant and boxing it would break the public enum API"
)]
pub enum ConfigWatchEvent {
    /// `config.toml` changed externally and parsed into a valid, clamped [`AppConfig`].
    ConfigReloaded(AppConfig),
    /// `config.toml` changed externally but failed to read or parse; the watcher preserves
    /// the last-known-good [`AppConfig`], backs up the broken file, and enters recovery mode.
    ReloadFailed {
        path: PathBuf,
        error: String,
        recovery: ConfigRecoveryState,
    },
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
/// plugin-scoped data directories, read-only recovery protection, and self-write-aware
/// external hot-reload watching.
#[derive(Clone, Debug)]
pub struct ConfigStore {
    root_dir: PathBuf,
    self_writes: Arc<Mutex<SelfWriteTracker>>,
    recovery: RecoveryTracker,
    last_load_report: Arc<RwLock<ConfigLoadReport>>,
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
            recovery: RecoveryTracker::default(),
            last_load_report: Arc::new(RwLock::new(ConfigLoadReport {
                loaded_config_version: CURRENT_CONFIG_VERSION,
                ..ConfigLoadReport::default()
            })),
        }
    }

    /// Creates a store rooted at an explicit directory (useful for isolated tests).
    pub fn at_dir(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
            self_writes: Arc::new(Mutex::new(SelfWriteTracker::default())),
            recovery: RecoveryTracker::default(),
            last_load_report: Arc::new(RwLock::new(ConfigLoadReport {
                loaded_config_version: CURRENT_CONFIG_VERSION,
                ..ConfigLoadReport::default()
            })),
        }
    }

    /// Returns the most recent non-fatal diagnostics (unknown keys, migrations, future version)
    /// observed while loading or hot-reloading `config.toml`.
    #[must_use]
    pub fn last_load_report(&self) -> ConfigLoadReport {
        match self.last_load_report.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Returns the unknown keys discovered during the most recent successful `config.toml` load.
    #[must_use]
    pub fn unknown_keys(&self) -> UnknownKeysReport {
        self.last_load_report().unknown_keys
    }

    /// Updates the stored [`ConfigLoadReport`] after a successful load/reload/import/reset.
    pub(crate) fn set_last_load_report(&self, report: ConfigLoadReport) {
        let mut guard = match self.last_load_report.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = report;
    }

    /// Returns the active read-only recovery diagnostic state if `config.toml` failed to load.
    #[must_use]
    pub fn recovery_state(&self) -> Option<ConfigRecoveryState> {
        self.recovery.state()
    }

    /// Returns `true` while the store is in read-only recovery mode and refusing saves.
    #[must_use]
    pub fn is_in_recovery(&self) -> bool {
        self.recovery.is_active()
    }

    /// Exits read-only recovery mode without touching any preserved backup files on disk.
    pub fn clear_recovery_state(&self) {
        self.recovery.clear();
    }

    pub(crate) fn enter_recovery_from_bytes(
        &self,
        config_path: &Path,
        raw_bytes: &[u8],
        error_message: String,
        error_line: Option<usize>,
        error_column: Option<usize>,
    ) -> ConfigRecoveryState {
        self.recovery.enter_from_bytes(
            &self.root_dir,
            config_path,
            raw_bytes,
            sha256_bytes(raw_bytes),
            (error_message, error_line, error_column),
        )
    }

    pub(crate) fn enter_recovery_without_bytes(
        &self,
        config_path: &Path,
        error_message: String,
    ) -> ConfigRecoveryState {
        self.recovery
            .enter_without_bytes(config_path, error_message)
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

    pub fn recent_workspaces_path(&self) -> PathBuf {
        self.root_dir.join("recent_workspaces.json")
    }

    /// Returns a [`RecentWorkspacesStore`] backed by `<root_dir>/recent_workspaces.json`.
    pub fn recent_workspaces_store(&self) -> RecentWorkspacesStore {
        RecentWorkspacesStore::in_config_dir(&self.root_dir)
    }

    /// Loads persisted [`RecentWorkspacesState`] if `<root_dir>/recent_workspaces.json` exists.
    pub fn load_recent_workspaces(&self) -> Result<Option<RecentWorkspacesState>, ConfigError> {
        self.recent_workspaces_store().load()
    }

    /// Loads persisted [`RecentWorkspacesState`], falling back to an empty list on missing/invalid file.
    pub fn load_recent_workspaces_or_default(&self) -> RecentWorkspacesState {
        self.recent_workspaces_store().load_or_default()
    }

    /// Atomically persists [`RecentWorkspacesState`] to `<root_dir>/recent_workspaces.json`.
    pub fn save_recent_workspaces(&self, state: &RecentWorkspacesState) -> Result<(), ConfigError> {
        self.recent_workspaces_store().save(state)
    }

    pub fn launch_configs_path(&self) -> PathBuf {
        self.root_dir.join(LAUNCH_CONFIGS_FILENAME)
    }

    /// Returns a [`LaunchConfigStore`] backed by `<root_dir>/launch_configs.toml`.
    pub fn launch_config_store(&self) -> LaunchConfigStore {
        LaunchConfigStore::in_config_dir(&self.root_dir)
    }

    /// Loads persisted [`LaunchConfigsFile`], falling back to empty on missing/invalid file.
    pub fn load_launch_configs_or_default(&self) -> LaunchConfigsFile {
        self.launch_config_store().load_or_default()
    }

    /// Atomically persists [`LaunchConfigsFile`] to `<root_dir>/launch_configs.toml`.
    pub fn save_launch_configs(&self, file: &LaunchConfigsFile) -> Result<(), ConfigError> {
        self.launch_config_store().save(file)
    }

    pub fn workspace_trust_path(&self) -> PathBuf {
        self.root_dir.join(WORKSPACE_TRUST_FILENAME)
    }

    /// Returns a [`WorkspaceTrustStore`] backed by `<root_dir>/workspace_trust.json`.
    pub fn workspace_trust_store(&self) -> WorkspaceTrustStore {
        WorkspaceTrustStore::in_config_dir(&self.root_dir)
    }

    /// Loads persisted [`WorkspaceTrustFile`], failing closed to empty on missing/invalid file.
    pub fn load_workspace_trust_or_default(&self) -> WorkspaceTrustFile {
        self.workspace_trust_store().load_or_default()
    }

    /// Atomically persists [`WorkspaceTrustFile`] with `0o600` permissions on Unix.
    pub fn save_workspace_trust(&self, file: &WorkspaceTrustFile) -> Result<(), ConfigError> {
        self.workspace_trust_store().save(file)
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

    /// Loads `config.toml` if present, automatically migrating legacy configs through the
    /// versioned migration pipeline (`v0 -> v1 -> v2`) with an atomic pre-migration backup, and
    /// inspecting unknown keys against Pawsh's JSON Schema without failing forward-compatible files.
    ///
    /// If missing (and not in recovery mode), initializes it cleanly with [`AppConfig::default()`]
    /// and a `#:schema` hint header.
    ///
    /// On a parse or UTF-8 failure, copies the broken file to `config.toml.broken-<UTC>`
    /// (retaining the latest 5 backups) and places this store into read-only recovery mode so
    /// subsequent [`Self::save_config`] calls refuse to clobber the user's file.
    pub fn load_config(&self) -> Result<AppConfig, ConfigError> {
        self.load_config_with_report().map(|(cfg, _)| cfg)
    }

    /// Variant of [`Self::load_config`] returning both the clamped [`AppConfig`] and its
    /// [`ConfigLoadReport`] (unknown keys, migration metadata, future-version warning).
    pub fn load_config_with_report(&self) -> Result<(AppConfig, ConfigLoadReport), ConfigError> {
        let path = self.config_path();
        if !path.exists() {
            if self.is_in_recovery() {
                let source = std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "config.toml was removed while in recovery mode",
                );
                let _ = self.enter_recovery_without_bytes(&path, source.to_string());
                return Err(ConfigError::Io { path, source });
            }
            let defaults = AppConfig::default();
            match self.save_config(&defaults) {
                Ok(()) => {
                    tracing::info!(
                        path = %path.display(),
                        "created initial default config.toml"
                    );
                }
                Err(err) => {
                    tracing::warn!(
                        ?err,
                        path = %path.display(),
                        "failed to write initial default config.toml; continuing with in-memory defaults"
                    );
                }
            }
            let clean_report = ConfigLoadReport {
                loaded_config_version: defaults.config_version,
                ..ConfigLoadReport::default()
            };
            self.set_last_load_report(clean_report.clone());
            return Ok((defaults, clean_report));
        }

        self.load_existing_config_with_recovery(&path, false)
    }

    /// Re-reads and parses `config.toml` after the user edits it to resolve a recovery error.
    ///
    /// If valid, exits read-only recovery mode, synchronizes the self-write tracker so active
    /// hot-reload watchers stay aligned, and returns the clamped [`AppConfig`]. If still invalid,
    /// remains in recovery mode with updated error line/column metadata.
    pub fn reload_after_fix(&self) -> Result<AppConfig, ConfigError> {
        let path = self.config_path();
        self.load_existing_config_with_recovery(&path, true)
            .map(|(cfg, _)| cfg)
    }

    /// Explicitly resets `config.toml` to clean [`AppConfig::default()`] via atomic write
    /// (with `CURRENT_CONFIG_VERSION` and canonical `#:schema` header), exits read-only recovery
    /// mode, clears any unknown-key report, and preserves all `config.toml.broken-*` backup files.
    pub fn reset_to_defaults(&self) -> Result<AppConfig, ConfigError> {
        let defaults = AppConfig::default();
        self.write_config_unchecked(&defaults, false)?;
        self.clear_recovery_state();
        self.set_last_load_report(ConfigLoadReport {
            loaded_config_version: defaults.config_version,
            ..ConfigLoadReport::default()
        });
        tracing::info!(
            path = %self.config_path().display(),
            "reset config.toml to defaults and exited recovery mode"
        );
        Ok(defaults)
    }

    fn load_existing_config_with_recovery(
        &self,
        path: &Path,
        sync_watcher_on_success: bool,
    ) -> Result<(AppConfig, ConfigLoadReport), ConfigError> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(source) => {
                let _ = self.enter_recovery_without_bytes(path, source.to_string());
                return Err(ConfigError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };

        let raw = match std::str::from_utf8(&bytes) {
            Ok(raw) => raw,
            Err(utf8_err) => {
                let (msg, line, col) = extract_utf8_error_details(&bytes, &utf8_err);
                let _ = self.enter_recovery_from_bytes(path, &bytes, msg, line, col);
                return Err(ConfigError::Io {
                    path: path.to_path_buf(),
                    source: std::io::Error::new(std::io::ErrorKind::InvalidData, utf8_err),
                });
            }
        };

        match parse_config_str_detailed(raw) {
            Ok((clamped, mut report, migration)) => {
                self.clear_recovery_state();
                log_config_load_warnings(path, &report);

                if let MigrationOutcome::Migrated {
                    from_version,
                    to_version,
                    steps_applied,
                    ..
                } = migration
                {
                    match backup_pre_migration_bytes(
                        &self.root_dir,
                        &bytes,
                        from_version,
                        to_version,
                        SystemTime::now(),
                    ) {
                        Ok(backup_path) => {
                            report.pre_migration_backup = Some(backup_path);
                            tracing::info!(
                                path = %path.display(),
                                from_version,
                                to_version,
                                steps = ?steps_applied,
                                "migrated config.toml schema version"
                            );
                            if let Err(err) = self.save_config(&clamped) {
                                tracing::warn!(?err, "failed to persist migrated config.toml");
                            }
                        }
                        Err(err) => {
                            tracing::warn!(
                                ?err,
                                path = %path.display(),
                                from_version,
                                to_version,
                                "failed to create pre-migration config.toml backup; keeping migrated config in memory without modifying config.toml on disk"
                            );
                            if sync_watcher_on_success {
                                self.record_internal_config_bytes(&bytes);
                            }
                        }
                    }
                } else if sync_watcher_on_success {
                    self.record_internal_config_bytes(&bytes);
                }

                self.set_last_load_report(report.clone());
                Ok((clamped, report))
            }
            Err(ConfigError::TomlDeserialize(toml_err)) => {
                let (msg, line, col) = extract_toml_error_details(raw, &toml_err);
                let _ = self.enter_recovery_from_bytes(path, &bytes, msg, line, col);
                Err(ConfigError::TomlDeserialize(toml_err))
            }
            Err(other) => {
                let _ = self.enter_recovery_from_bytes(path, &bytes, other.to_string(), None, None);
                Err(other)
            }
        }
    }

    /// Loads and validates `config.toml` without creating or rewriting the file on disk.
    ///
    /// Used by the hot-reload watcher so inspecting external edits never writes back to disk.
    pub fn load_config_readonly(&self) -> Result<AppConfig, ConfigError> {
        let path = self.config_path();
        let (clamped, report, _) = parse_config_file_detailed(&path)?;
        log_config_load_warnings(&path, &report);
        self.set_last_load_report(report);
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

    /// Atomically persists `config.toml` using write-temp-and-rename (prepending a `#:schema`
    /// hint header for editor autocomplete/validation) and records the content SHA-256 hash so
    /// any active hot-reload watcher ignores Pawsh's own write.
    ///
    /// Returns [`ConfigError::ReadOnlyRecovery`] without modifying disk while this store is in
    /// read-only recovery mode.
    pub fn save_config(&self, config: &AppConfig) -> Result<(), ConfigError> {
        if let Some(state) = self.recovery.state() {
            return Err(ConfigError::ReadOnlyRecovery {
                path: state.config_path,
                backup_path: state.backup_path,
                reason: state.error_message,
            });
        }
        self.write_config_unchecked(config, true)
    }

    fn write_config_unchecked(
        &self,
        config: &AppConfig,
        preserve_existing_schema_directive: bool,
    ) -> Result<(), ConfigError> {
        let path = self.config_path();
        let existing_directive = if preserve_existing_schema_directive {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|raw| extract_schema_directive(&raw).map(str::to_string))
        } else {
            None
        };
        let sanitized = config.clamped();
        let raw_toml = toml::to_string_pretty(&sanitized)?;
        let serialized = ensure_schema_directive(&raw_toml, existing_directive.as_deref());
        let bytes = serialized.as_bytes();
        let digest = sha256_bytes(bytes);

        let previous = {
            let mut tracker = lock_unpoisoned(&self.self_writes);
            let prev = (tracker.config_write_generation, tracker.last_config_hash);
            tracker.config_write_generation = tracker.config_write_generation.wrapping_add(1);
            tracker.last_config_hash = Some(digest);
            prev
        };

        if let Err(err) =
            pawsh_core::fs::atomic_write(&path, bytes).map_err(|source| ConfigError::Io {
                path: path.clone(),
                source,
            })
        {
            tracing::error!(path = %path.display(), %err, "failed to write config.toml");
            let mut tracker = lock_unpoisoned(&self.self_writes);
            tracker.config_write_generation = previous.0;
            tracker.last_config_hash = previous.1;
            return Err(err);
        }

        tracing::debug!(path = %path.display(), bytes = bytes.len(), "saved config.toml");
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

        if let Err(err) =
            pawsh_core::fs::atomic_write(&target, bytes).map_err(|source| ConfigError::Io {
                path: target.clone(),
                source,
            })
        {
            tracing::error!(path = %target.display(), %err, "failed to write custom theme file");
            let mut tracker = lock_unpoisoned(&self.self_writes);
            tracker.theme_write_generation = prev.0;
            if let Some(old_entry) = prev.1 {
                tracker.known_theme_hashes.insert(target, old_entry);
            } else {
                tracker.known_theme_hashes.remove(&target);
            }
            return Err(err);
        }

        tracing::debug!(path = %target.display(), bytes = bytes.len(), "saved custom theme file");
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

    /// Spawns a debounced background watcher monitoring `config.toml` and (optionally)
    /// `themes/*.toml` for external edits, delivering events over an `mpsc::Receiver`.
    ///
    /// Dropping the returned [`ConfigWatcherHandle`] immediately wakes and stops the background
    /// thread cleanly.
    pub fn watch_config(
        &self,
        initial_config: &AppConfig,
        options: ConfigWatchOptions,
    ) -> Result<(ConfigWatcherHandle, mpsc::Receiver<ConfigWatchEvent>), ConfigError> {
        ConfigWatcherHandle::spawn(self.clone(), initial_config, options)
    }

    /// Spawns a debounced background watcher monitoring `config.toml` and (optionally)
    /// `themes/*.toml` for external edits, invoking `on_event` directly on the watcher thread.
    ///
    /// Returning `false` from `on_event` signals that the receiver has closed and exits the
    /// watcher thread cleanly. This avoids allocating an intermediate `std::sync::mpsc` channel
    /// and bridge thread when forwarding into an async runtime (e.g. `tokio::sync::mpsc`).
    pub fn watch_config_with_callback<F>(
        &self,
        initial_config: &AppConfig,
        options: ConfigWatchOptions,
        on_event: F,
    ) -> Result<ConfigWatcherHandle, ConfigError>
    where
        F: FnMut(ConfigWatchEvent) -> bool + Send + 'static,
    {
        ConfigWatcherHandle::spawn_with_callback(self.clone(), initial_config, options, on_event)
    }

    /// Exposes atomic file writes for plugin stores (e.g. `themes/*.toml`).
    pub fn atomic_write_file(target: &Path, bytes: &[u8]) -> Result<(), ConfigError> {
        pawsh_core::fs::atomic_write(target, bytes).map_err(|source| ConfigError::Io {
            path: target.to_path_buf(),
            source,
        })
    }
}

fn parse_config_file_detailed(
    path: &Path,
) -> Result<(AppConfig, ConfigLoadReport, MigrationOutcome), ConfigError> {
    let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    parse_config_str_detailed(&raw)
}

pub(crate) fn parse_config_str_detailed(
    raw: &str,
) -> Result<(AppConfig, ConfigLoadReport, MigrationOutcome), ConfigError> {
    let mut table: toml::Table = toml::from_str(raw)?;
    let migration = migrate_config_table(&mut table);
    let unknown_keys = detect_unknown_keys(&table);

    let cfg: AppConfig = if migration.was_migrated() {
        match toml::Value::Table(table).try_into::<AppConfig>() {
            Ok(cfg) => cfg,
            Err(migrated_err) => {
                // `toml::Value::try_into` drops original source byte spans; if direct parsing of
                // `raw` also fails with an exact span, surface that error so recovery mode points
                // the user to the exact 1-indexed line & column in `config.toml`.
                if migrated_err.span().is_none()
                    && let Err(raw_err) = toml::from_str::<AppConfig>(raw)
                    && raw_err.span().is_some()
                {
                    return Err(ConfigError::TomlDeserialize(raw_err));
                }
                return Err(ConfigError::TomlDeserialize(migrated_err));
            }
        }
    } else {
        toml::from_str(raw)?
    };
    let clamped = cfg.clamped();

    let (migrated_from_version, migrated_to_version) = match &migration {
        MigrationOutcome::Migrated {
            from_version,
            to_version,
            ..
        } => (Some(*from_version), Some(*to_version)),
        _ => (None, None),
    };

    let report = ConfigLoadReport {
        unknown_keys,
        migrated_from_version,
        migrated_to_version,
        pre_migration_backup: None,
        future_config_version: migration.future_version(),
        loaded_config_version: clamped.config_version,
    };

    Ok((clamped, report, migration))
}

fn log_config_load_warnings(path: &Path, report: &ConfigLoadReport) {
    if !report.unknown_keys.is_empty() {
        tracing::warn!(
            path = %path.display(),
            unknown_keys = ?report.unknown_keys.keys,
            total_unknown_keys = report.unknown_keys.total_count,
            "detected unknown keys in config.toml; ignoring for forward compatibility"
        );
    }
    if let Some(file_ver) = report.future_config_version {
        tracing::warn!(
            path = %path.display(),
            file_version = file_ver,
            supported_version = CURRENT_CONFIG_VERSION,
            "config.toml was saved by a newer version of Pawsh; loading best-effort without downgrading"
        );
    }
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
    cached_config_digest: Option<CachedFileDigest>,
    seen_config_write_gen: u64,
    pending_config: Option<(Option<[u8; 32]>, Instant)>,
    last_seen_themes: BTreeMap<PathBuf, [u8; 32]>,
    cached_theme_digests: BTreeMap<PathBuf, CachedFileDigest>,
    seen_theme_write_gens: BTreeMap<PathBuf, u64>,
    pending_themes: Option<(BTreeMap<PathBuf, [u8; 32]>, Instant)>,
    #[cfg(test)]
    config_read_count: u64,
    #[cfg(test)]
    theme_read_count: u64,
}

impl ConfigWatchState {
    /// Initializes watcher state by capturing the current disk digest of `config.toml` and
    /// `themes/*.toml` alongside the store's current self-write generation counters.
    pub fn new(
        store: ConfigStore,
        initial_config: &AppConfig,
        options: ConfigWatchOptions,
    ) -> Self {
        let cached_config_digest = read_file_digest_cached(&store.config_path());
        let last_seen_config_hash = cached_config_digest.map(|entry| entry.hash);
        let mut cached_theme_digests = BTreeMap::new();
        let last_seen_themes = if options.watch_themes {
            scan_theme_digests(&store.themes_dir(), &mut cached_theme_digests, None)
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
            cached_config_digest,
            seen_config_write_gen,
            pending_config: None,
            last_seen_themes,
            cached_theme_digests,
            seen_theme_write_gens,
            pending_themes: None,
            #[cfg(test)]
            config_read_count: 0,
            #[cfg(test)]
            theme_read_count: 0,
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
        let self_write_pending = {
            let tracker = lock_unpoisoned(&self.store.self_writes);
            tracker.config_write_generation != self.seen_config_write_gen
        };

        // Pre-check `(mtime, len)` metadata before opening, reading, and hashing `config.toml`.
        let meta_stamp = read_file_meta_stamp(&path);
        if !self_write_pending {
            match meta_stamp {
                None => {
                    if self.last_seen_config_hash.is_none() && self.pending_config.is_none() {
                        self.cached_config_digest = None;
                        return;
                    }
                }
                Some(stamp) => {
                    if let Some(cached) = self.cached_config_digest
                        && cached.stat_clean
                        && cached.stamp == stamp
                    {
                        if self.pending_config.is_none()
                            && self.last_seen_config_hash == Some(cached.hash)
                        {
                            return;
                        }
                        if let Some((pending_hash, since)) = self.pending_config
                            && pending_hash == Some(cached.hash)
                            && now.saturating_duration_since(since) < self.options.debounce
                        {
                            return;
                        }
                    }
                }
            }
        }

        let (current_bytes, current_hash) =
            if let Some((bytes, stamp, stat_clean)) = read_file_with_stamp(&path) {
                #[cfg(test)]
                {
                    self.config_read_count += 1;
                }
                let hash = sha256_bytes(&bytes);
                self.cached_config_digest = Some(CachedFileDigest {
                    stamp,
                    hash,
                    stat_clean,
                });
                (Some(bytes), Some(hash))
            } else {
                self.cached_config_digest = None;
                (None, None)
            };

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
                Ok(raw) => match parse_config_str_detailed(raw) {
                    Ok((cfg, report, _)) => {
                        tracing::info!(
                            path = %path.display(),
                            "detected external config.toml change; reloading"
                        );
                        log_config_load_warnings(&path, &report);
                        self.store.clear_recovery_state();
                        self.store.set_last_load_report(report);
                        self.last_known_good = cfg.clone();
                        self.last_known_good_revision =
                            self.last_known_good_revision.wrapping_add(1);
                        self.last_seen_config_hash = pending_hash;
                        events.push(ConfigWatchEvent::ConfigReloaded(cfg));
                    }
                    Err(err) => {
                        tracing::error!(
                            path = %path.display(),
                            %err,
                            "external config.toml reload failed to parse; entering recovery mode"
                        );
                        let (msg, line, col) = match &err {
                            ConfigError::TomlDeserialize(toml_err) => {
                                extract_toml_error_details(raw, toml_err)
                            }
                            other => (other.to_string(), None, None),
                        };
                        let recovery = self.store.enter_recovery_from_bytes(
                            &path,
                            &bytes,
                            msg.clone(),
                            line,
                            col,
                        );
                        self.last_seen_config_hash = pending_hash;
                        events.push(ConfigWatchEvent::ReloadFailed {
                            path,
                            error: msg,
                            recovery,
                        });
                    }
                },
                Err(err) => {
                    tracing::error!(
                        path = %path.display(),
                        %err,
                        "external config.toml contains invalid UTF-8; entering recovery mode"
                    );
                    let (msg, line, col) = extract_utf8_error_details(&bytes, &err);
                    let recovery =
                        self.store
                            .enter_recovery_from_bytes(&path, &bytes, msg.clone(), line, col);
                    self.last_seen_config_hash = pending_hash;
                    events.push(ConfigWatchEvent::ReloadFailed {
                        path,
                        error: msg,
                        recovery,
                    });
                }
            }
        } else {
            tracing::error!(
                path = %path.display(),
                "external config.toml could not be read or was removed; entering recovery mode"
            );
            let msg = "config.toml could not be read or was removed".to_string();
            let recovery = self.store.enter_recovery_without_bytes(&path, msg.clone());
            self.last_seen_config_hash = None;
            events.push(ConfigWatchEvent::ReloadFailed {
                path,
                error: msg,
                recovery,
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
                && let Ok((cfg, report, _)) = parse_config_str_detailed(raw)
            {
                self.store.set_last_load_report(report);
                self.last_known_good = cfg;
                self.last_known_good_revision = self.last_known_good_revision.wrapping_add(1);
            }
            return true;
        }
        false
    }

    fn has_unconsumed_self_theme_write(&self) -> bool {
        let tracker = lock_unpoisoned(&self.store.self_writes);
        tracker
            .known_theme_hashes
            .iter()
            .any(|(path, &(_, write_gen))| {
                self.seen_theme_write_gens.get(path).copied().unwrap_or(0) != write_gen
            })
    }

    fn themes_unchanged_via_metadata(&self, themes_dir: &Path) -> bool {
        let Ok(entries) = std::fs::read_dir(themes_dir) else {
            return self.last_seen_themes.is_empty();
        };
        let mut seen_count = 0usize;
        for entry in entries.flatten() {
            if !is_watched_theme_filename(&entry.file_name()) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                return false;
            };
            if !meta.is_file() {
                continue;
            }
            let path = entry.path();
            let stamp = FileMetaStamp::from_metadata(&meta);
            let Some(cached) = self.cached_theme_digests.get(&path) else {
                return false;
            };
            if !cached.stat_clean
                || cached.stamp != stamp
                || self.last_seen_themes.get(&path) != Some(&cached.hash)
            {
                return false;
            }
            seen_count += 1;
        }
        seen_count == self.last_seen_themes.len()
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
        let themes_dir = self.store.themes_dir();
        if self.pending_themes.is_none()
            && !self.has_unconsumed_self_theme_write()
            && self.themes_unchanged_via_metadata(&themes_dir)
        {
            return;
        }

        #[cfg(test)]
        let read_counter = Some(&mut self.theme_read_count);
        #[cfg(not(test))]
        let read_counter = None;
        let current = scan_theme_digests(&themes_dir, &mut self.cached_theme_digests, read_counter);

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
            tracing::info!(
                count = changed.len(),
                "detected external custom theme file change(s)"
            );
            events.push(ConfigWatchEvent::ThemesChanged(changed));
        }
    }
}

#[derive(Debug, Default)]
struct StopSignal {
    stopped: Mutex<bool>,
    condvar: Condvar,
}

impl StopSignal {
    fn is_stopped(&self) -> bool {
        *lock_unpoisoned(&self.stopped)
    }

    fn signal_stop(&self) {
        let mut stopped = lock_unpoisoned(&self.stopped);
        *stopped = true;
        self.condvar.notify_all();
    }

    /// Blocks until `timeout` elapses or [`Self::signal_stop`] is called, returning `true` if
    /// stop was requested.
    fn wait_timeout(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut stopped = lock_unpoisoned(&self.stopped);
        while !*stopped {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let remaining = deadline.saturating_duration_since(now);
            let (guard, wait_result) = match self.condvar.wait_timeout(stopped, remaining) {
                Ok(pair) => pair,
                Err(poisoned) => poisoned.into_inner(),
            };
            stopped = guard;
            if wait_result.timed_out() {
                return *stopped;
            }
        }
        true
    }
}

/// Handle owning a background thread watching `config.toml` and `themes/*.toml` for external edits.
///
/// Stopping or dropping this handle wakes the background thread immediately via a condition
/// variable and joins it cleanly.
pub struct ConfigWatcherHandle {
    stop: Arc<StopSignal>,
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
        let (tx, rx) = mpsc::channel();
        let handle = Self::spawn_with_callback(store, initial_config, options, move |event| {
            tx.send(event).is_ok()
        })?;
        Ok((handle, rx))
    }

    /// Spawns a background hot-reload watcher thread delivering events directly to `on_event`.
    ///
    /// Returning `false` from `on_event` terminates the watcher thread cleanly.
    pub fn spawn_with_callback<F>(
        store: ConfigStore,
        initial_config: &AppConfig,
        options: ConfigWatchOptions,
        mut on_event: F,
    ) -> Result<Self, ConfigError>
    where
        F: FnMut(ConfigWatchEvent) -> bool + Send + 'static,
    {
        let clamped_initial = initial_config.clamped();
        let config_path = store.config_path();
        let stop = Arc::new(StopSignal::default());
        let last_known_good = Arc::new(RwLock::new(clamped_initial.clone()));

        let stop_bg = Arc::clone(&stop);
        let lkg_bg = Arc::clone(&last_known_good);
        let poll_interval = options.poll_interval.max(Duration::from_millis(10));
        let mut state = ConfigWatchState::new(store, &clamped_initial, options);

        let handle = std::thread::Builder::new()
            .name("pawsh-config-watch".to_string())
            .spawn(move || {
                while !stop_bg.is_stopped() {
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
                        if !on_event(event) {
                            return;
                        }
                    }

                    if stop_bg.wait_timeout(poll_interval) {
                        break;
                    }
                }
            })
            .map_err(|source| ConfigError::Io {
                path: config_path,
                source,
            })?;

        Ok(Self {
            stop,
            last_known_good,
            thread: Some(handle),
        })
    }

    /// Returns a clone of the most recent valid [`AppConfig`] preserved by this watcher.
    pub fn last_known_good(&self) -> AppConfig {
        match self.last_known_good.read() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Stops the background watcher thread immediately and waits for it to exit cleanly.
    pub fn stop(&mut self) {
        self.stop.signal_stop();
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

fn read_file_meta_stamp(path: &Path) -> Option<FileMetaStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileMetaStamp::from_metadata(&meta))
}

fn read_file_with_stamp(path: &Path) -> Option<(Vec<u8>, FileMetaStamp, bool)> {
    let read_started = SystemTime::now();
    let mut file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let stamp = FileMetaStamp::from_metadata(&meta);
    let mut bytes = Vec::with_capacity(meta.len().min(4 * 1024 * 1024) as usize);
    file.read_to_end(&mut bytes).ok()?;
    let stat_clean = is_stamp_clean(stamp, read_started) && bytes.len() as u64 == stamp.len;
    Some((bytes, stamp, stat_clean))
}

fn read_file_digest_cached(path: &Path) -> Option<CachedFileDigest> {
    let (bytes, stamp, stat_clean) = read_file_with_stamp(path)?;
    Some(CachedFileDigest {
        stamp,
        hash: sha256_bytes(&bytes),
        stat_clean,
    })
}

fn is_watched_theme_filename(name: &std::ffi::OsStr) -> bool {
    let Some(name_str) = name.to_str() else {
        return false;
    };
    if name_str.starts_with('.') {
        return false;
    }
    Path::new(name_str)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
}

fn scan_theme_digests(
    themes_dir: &Path,
    cache: &mut BTreeMap<PathBuf, CachedFileDigest>,
    mut read_counter: Option<&mut u64>,
) -> BTreeMap<PathBuf, [u8; 32]> {
    let mut map = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(themes_dir) else {
        cache.clear();
        return map;
    };
    for entry in entries.flatten() {
        if !is_watched_theme_filename(&entry.file_name()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let path = entry.path();
        let stamp = FileMetaStamp::from_metadata(&meta);
        if let Some(cached) = cache.get(&path)
            && cached.stat_clean
            && cached.stamp == stamp
        {
            map.insert(path, cached.hash);
            continue;
        }
        if let Some((bytes, read_stamp, stat_clean)) = read_file_with_stamp(&path) {
            if let Some(counter) = read_counter.as_deref_mut() {
                *counter += 1;
            }
            let hash = sha256_bytes(&bytes);
            cache.insert(
                path.clone(),
                CachedFileDigest {
                    stamp: read_stamp,
                    hash,
                    stat_clean,
                },
            );
            map.insert(path, hash);
        }
    }
    cache.retain(|path, _| map.contains_key(path));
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

/// Computes a FIPS 180-4 SHA-256 digest of `data` via the workspace `sha2` crate.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::CursorStyle;
    use std::fs::OpenOptions;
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

        // 3. Invalid external TOML emits ReloadFailed, enters recovery, creates backup, and preserves last-known-good (18.0).
        std::fs::write(store.config_path(), "[terminal\nbroken = [[\n").unwrap();
        let t2 = t1 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t2), Vec::new());
        let bad_events = watcher.poll_once(t2 + Duration::from_millis(250));
        assert_eq!(bad_events.len(), 1);
        assert!(matches!(
            &bad_events[0],
            ConfigWatchEvent::ReloadFailed { path, error, recovery }
            if path == &store.config_path()
                && !error.is_empty()
                && recovery.backup_path.as_ref().is_some_and(|p| p.exists())
                && recovery.error_line.is_some()
        ));
        assert!(store.is_in_recovery());
        assert_eq!(watcher.last_known_good().terminal.font_size, 18.0);

        // Subsequent polls while broken file is unchanged must NOT spam ReloadFailed.
        assert_eq!(
            watcher.poll_once(t2 + Duration::from_millis(600)),
            Vec::new()
        );

        // 4. Fixing the file externally triggers ConfigReloaded cleanly (even reverting to 15.0!)
        //    and automatically exits recovery mode.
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
        assert!(!store.is_in_recovery());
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

    #[test]
    fn watcher_metadata_precheck_skips_disk_reads_when_unchanged_and_detects_edits() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        let initial = store.load_config().unwrap();
        std::fs::create_dir_all(store.themes_dir()).unwrap();

        let theme_a = store.themes_dir().join("alpha.toml");
        let theme_b = store.themes_dir().join("beta.toml");
        std::fs::write(&theme_a, b"id = \"alpha\"\n").unwrap();
        std::fs::write(&theme_b, b"id = \"beta\"\n").unwrap();

        // Backdate mtimes beyond RACY_MTIME_WINDOW so initial scan marks them stat-clean.
        let past = SystemTime::now() - Duration::from_secs(10);
        for path in [store.config_path(), theme_a.clone(), theme_b] {
            let file = OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(past).unwrap();
        }

        let opts = ConfigWatchOptions {
            poll_interval: Duration::from_millis(20),
            debounce: Duration::from_millis(100),
            watch_themes: true,
        };
        let mut watcher = ConfigWatchState::new(store.clone(), &initial, opts);
        let t0 = Instant::now();

        // Unchanged stat-clean files must perform ZERO disk reads / SHA-256 passes across polls.
        for step in 0..5 {
            assert_eq!(
                watcher.poll_once(t0 + Duration::from_millis(step * 50)),
                Vec::new()
            );
        }
        assert_eq!(watcher.config_read_count, 0);
        assert_eq!(watcher.theme_read_count, 0);

        // Editing only `theme_a` must read ONLY `theme_a` (skipping unchanged `theme_b`) and emit.
        std::fs::write(&theme_a, b"id = \"alpha\"\naccent = \"#ff00aa\"\n").unwrap();
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t1), Vec::new());
        assert_eq!(watcher.theme_read_count, 1);
        assert_eq!(watcher.config_read_count, 0);

        let theme_events = watcher.poll_once(t1 + Duration::from_millis(150));
        assert_eq!(
            theme_events,
            vec![ConfigWatchEvent::ThemesChanged(vec![theme_a])]
        );

        // Editing `config.toml` must immediately notice changed `(mtime, len)` and reload.
        std::fs::write(store.config_path(), "[terminal]\nfont_size = 20.0\n").unwrap();
        let t2 = t1 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t2), Vec::new());
        assert!(watcher.config_read_count >= 1);
        let cfg_events = watcher.poll_once(t2 + Duration::from_millis(150));
        assert_eq!(cfg_events.len(), 1);
        match &cfg_events[0] {
            ConfigWatchEvent::ConfigReloaded(cfg) => assert_eq!(cfg.terminal.font_size, 20.0),
            other => panic!("expected ConfigReloaded, got {other:?}"),
        }
    }

    #[test]
    fn watch_config_with_callback_delivers_events_and_stops_immediately() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        let initial = store.load_config().unwrap();

        let (tx, rx) = mpsc::channel();
        let mut handle = store
            .watch_config_with_callback(
                &initial,
                ConfigWatchOptions {
                    poll_interval: Duration::from_millis(15),
                    debounce: Duration::from_millis(40),
                    watch_themes: false,
                },
                move |event| tx.send(event).is_ok(),
            )
            .unwrap();

        std::fs::write(store.config_path(), "[terminal]\nfont_size = 22.0\n").unwrap();
        let ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        match ev {
            ConfigWatchEvent::ConfigReloaded(cfg) => assert_eq!(cfg.terminal.font_size, 22.0),
            other => panic!("expected ConfigReloaded, got {other:?}"),
        }
        handle.stop();

        // Condvar wakeup must interrupt even a very long poll interval immediately on stop().
        let mut long_handle = store
            .watch_config_with_callback(
                &initial,
                ConfigWatchOptions {
                    poll_interval: Duration::from_secs(30),
                    debounce: Duration::from_millis(40),
                    watch_themes: false,
                },
                |_| true,
            )
            .unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let stop_started = Instant::now();
        long_handle.stop();
        assert!(
            stop_started.elapsed() < Duration::from_secs(1),
            "Condvar stop took unexpectedly long: {:?}",
            stop_started.elapsed()
        );
    }

    #[cfg(unix)]
    #[test]
    fn migration_backup_failure_preserves_original_config_on_disk() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        let legacy_raw = "config_version = 1\n[terminal]\nfont_size = 18.0\noption_as_alt = true\n";
        std::fs::write(store.config_path(), legacy_raw).unwrap();

        // Make config directory read-only so atomic pre-migration backup creation fails.
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();

        // Skip if running as root where mode 0o555 still permits creating files.
        let probe = dir.path().join(".readonly_probe");
        let is_read_only = std::fs::write(&probe, b"x").is_err();
        let _ = std::fs::remove_file(&probe);

        let result = store.load_config_with_report();
        // Restore permissions immediately so TempDir cleanup always succeeds.
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();

        if !is_read_only {
            return;
        }

        let (cfg, report) = result.expect("in-memory migration must still succeed");
        assert_eq!(cfg.config_version, CURRENT_CONFIG_VERSION);
        assert!((cfg.terminal.font_size - 18.0).abs() < f32::EPSILON);
        assert_eq!(cfg.terminal.option_as_alt, crate::OptionAsAlt::Both);
        assert!(report.pre_migration_backup.is_none());
        // Original v1 config.toml on disk MUST NOT be clobbered when backup creation failed.
        assert_eq!(
            std::fs::read_to_string(store.config_path()).unwrap(),
            legacy_raw
        );
    }
}
