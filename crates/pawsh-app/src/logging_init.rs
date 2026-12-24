//! Process-wide non-blocking rotating file logging runtime (`LogRuntime`) for `pawsh-app`.
//!
//! Connects [`pawsh_core::NonBlockingLogSink`] into `tracing_subscriber` alongside a
//! dynamically reloadable [`EnvFilter`] so users can adjust log levels or toggle file
//! logging live from `Preferences -> Terminal -> Application Logging` without restarting
//! and with zero blocking disk I/O on the GPUI UI thread or PTY workers.

use arc_swap::ArcSwapOption;
use parking_lot::{Mutex, RwLock};
use pawsh_config::LogConfig;
use pawsh_core::{
    LogGuard, LogLevel, LogRotationConfig, LogStatsSnapshot, NonBlockingLogSink,
    NonBlockingLogWriter, validate_writable_log_dir,
};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing_subscriber::Layer as _;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Registry, fmt, reload};

/// Output encoding for formatted `tracing` records (`PAWSH_LOG_FORMAT`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}

impl LogFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
        }
    }
}

/// Wrapper around [`NonBlockingLogSink`] that gates file writes through a single relaxed
/// [`AtomicBool`] and a lock-free [`ArcSwapOption`] so disabling file logging or hot-attaching
/// a new sink never blocks producer threads or requires restarting the `tracing` subscriber.
#[derive(Clone)]
struct ToggleableLogSink {
    enabled: Arc<AtomicBool>,
    inner: Arc<ArcSwapOption<NonBlockingLogSink>>,
}

enum ToggleableLogWriter {
    Active(NonBlockingLogWriter),
    Noop,
}

impl Write for ToggleableLogWriter {
    #[inline]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Active(writer) => writer.write(buf),
            Self::Noop => Ok(buf.len()),
        }
    }

    #[inline]
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Active(writer) => writer.flush(),
            Self::Noop => Ok(()),
        }
    }
}

impl<'a> MakeWriter<'a> for ToggleableLogSink {
    type Writer = ToggleableLogWriter;

    #[inline]
    fn make_writer(&'a self) -> Self::Writer {
        if self.enabled.load(Ordering::Relaxed)
            && let Some(sink) = self.inner.load().as_deref()
        {
            ToggleableLogWriter::Active(sink.make_writer())
        } else {
            ToggleableLogWriter::Noop
        }
    }
}

struct InitialSinkOutcome {
    active_dir: PathBuf,
    sink: Option<NonBlockingLogSink>,
    guard: Option<LogGuard>,
    fallback_warning: Option<(PathBuf, String)>,
}

fn create_initial_sink(
    rot_cfg: &LogRotationConfig,
    default_dir: &Path,
    stderr_enabled: bool,
) -> InitialSinkOutcome {
    match NonBlockingLogSink::new(rot_cfg.clone()) {
        Ok((sink, guard)) => InitialSinkOutcome {
            active_dir: rot_cfg.dir.clone(),
            sink: Some(sink),
            guard: Some(guard),
            fallback_warning: None,
        },
        Err(primary_err) => {
            if stderr_enabled {
                #[expect(
                    clippy::print_stderr,
                    reason = "tracing subscriber is not yet initialized; stderr is the fallback diagnostic sink"
                )]
                {
                    eprintln!(
                        "pawsh: failed to initialize rotating file log sink in {}: {primary_err}",
                        rot_cfg.dir.display()
                    );
                }
            }

            if rot_cfg.dir != default_dir {
                let mut fallback_cfg = rot_cfg.clone();
                fallback_cfg.dir = default_dir.to_path_buf();
                let warning = Some((rot_cfg.dir.clone(), primary_err.to_string()));
                match NonBlockingLogSink::new(fallback_cfg) {
                    Ok((sink, guard)) => {
                        return InitialSinkOutcome {
                            active_dir: default_dir.to_path_buf(),
                            sink: Some(sink),
                            guard: Some(guard),
                            fallback_warning: warning,
                        };
                    }
                    Err(fallback_err) => {
                        if stderr_enabled {
                            #[expect(
                                clippy::print_stderr,
                                reason = "tracing subscriber is not yet initialized; stderr is the fallback diagnostic sink"
                            )]
                            {
                                eprintln!(
                                    "pawsh: failed to initialize fallback log sink in {}: {fallback_err}",
                                    default_dir.display()
                                );
                            }
                        }
                        return InitialSinkOutcome {
                            active_dir: default_dir.to_path_buf(),
                            sink: None,
                            guard: None,
                            fallback_warning: warning,
                        };
                    }
                }
            }

            InitialSinkOutcome {
                active_dir: rot_cfg.dir.clone(),
                sink: None,
                guard: None,
                fallback_warning: Some((rot_cfg.dir.clone(), primary_err.to_string())),
            }
        }
    }
}

/// Process-lifetime logging handle owning the [`LogGuard`] background writer thread and
/// hot-reloadable [`EnvFilter`] handle.
pub struct LogRuntime {
    log_dir: RwLock<PathBuf>,
    default_log_dir: PathBuf,
    fallback_warning: Mutex<Option<(PathBuf, String)>>,
    enabled: Arc<AtomicBool>,
    reload_handle: Option<reload::Handle<EnvFilter, Registry>>,
    sink_slot: Arc<ArcSwapOption<NonBlockingLogSink>>,
    guard: Mutex<Option<LogGuard>>,
    is_noop: bool,
}

impl std::fmt::Debug for LogRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogRuntime")
            .field("log_dir", &*self.log_dir.read())
            .field("default_log_dir", &self.default_log_dir)
            .field("enabled", &self.enabled.load(Ordering::Relaxed))
            .field("has_reload", &self.reload_handle.is_some())
            .finish_non_exhaustive()
    }
}

impl LogRuntime {
    /// Creates an inert fallback runtime (used in unit tests or when `tracing` was already
    /// initialized by another harness).
    pub fn noop(log_dir: PathBuf, enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            default_log_dir: log_dir.clone(),
            log_dir: RwLock::new(log_dir),
            fallback_warning: Mutex::new(None),
            enabled: Arc::new(AtomicBool::new(enabled)),
            reload_handle: None,
            sink_slot: Arc::new(ArcSwapOption::empty()),
            guard: Mutex::new(None),
            is_noop: true,
        })
    }

    /// Initializes the global `tracing_subscriber` with a non-blocking rotating file sink
    /// and a hot-reloadable [`EnvFilter`].
    ///
    /// If a configured custom `log_dir` cannot be created or written, falls back gracefully to
    /// the default `<config_root>/logs` directory and records a warning accessible via
    /// [`Self::fallback_warning`].
    pub fn init(cfg: &LogConfig, config_root: &Path) -> Arc<Self> {
        let clamped = cfg.clamped();
        let default_dir = LogConfig::default_log_dir(config_root);
        let rot_cfg = clamped.to_rotation_config(config_root);
        let enabled = Arc::new(AtomicBool::new(clamped.enabled));

        let env_filter = EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| build_filter_for_level(clamped.level));
        let (filter_layer, reload_handle) = reload::Layer::new(env_filter);

        let env_stderr = std::env::var("PAWSH_LOG_STDERR").ok();
        let stderr_enabled = resolve_stderr_enabled(env_stderr.as_deref(), cfg!(debug_assertions));
        let env_format = std::env::var("PAWSH_LOG_FORMAT").ok();
        let log_format = resolve_log_format(env_format.as_deref());

        let outcome = create_initial_sink(&rot_cfg, &default_dir, stderr_enabled);
        let sink_slot = Arc::new(ArcSwapOption::new(outcome.sink.map(Arc::new)));

        let toggleable = ToggleableLogSink {
            enabled: Arc::clone(&enabled),
            inner: Arc::clone(&sink_slot),
        };
        let file_layer = match log_format {
            LogFormat::Text => fmt::layer()
                .with_ansi(false)
                .with_target(true)
                .with_thread_names(true)
                .with_writer(toggleable)
                .boxed(),
            LogFormat::Json => fmt::layer()
                .json()
                .with_current_span(true)
                .with_span_list(true)
                .with_target(true)
                .with_thread_names(true)
                .with_writer(toggleable)
                .boxed(),
        };

        let stderr_layer = stderr_enabled.then(|| match log_format {
            LogFormat::Text => fmt::layer()
                .with_target(true)
                .with_writer(io::stderr)
                .boxed(),
            LogFormat::Json => fmt::layer()
                .json()
                .with_current_span(true)
                .with_span_list(true)
                .with_target(true)
                .with_writer(io::stderr)
                .boxed(),
        });

        let installed = Registry::default()
            .with(filter_layer)
            .with(file_layer)
            .with(stderr_layer)
            .try_init()
            .is_ok();

        if installed {
            tracing::info!(
                log_dir = %outcome.active_dir.display(),
                level = %clamped.level,
                format = log_format.as_str(),
                file_logging = clamped.enabled,
                stderr_logging = stderr_enabled,
                "Pawsh logging initialized"
            );
            if let Some((ref failed_dir, ref err_msg)) = outcome.fallback_warning {
                tracing::warn!(
                    requested_dir = %failed_dir.display(),
                    active_dir = %outcome.active_dir.display(),
                    error = %err_msg,
                    "configured log directory unavailable; fell back to default log directory"
                );
            }
        }

        Arc::new(Self {
            log_dir: RwLock::new(outcome.active_dir),
            default_log_dir: default_dir,
            fallback_warning: Mutex::new(outcome.fallback_warning),
            enabled,
            reload_handle: installed.then_some(reload_handle),
            sink_slot,
            guard: Mutex::new(outcome.guard),
            is_noop: false,
        })
    }

    /// Directory currently receiving rotating `pawsh.YYYY-MM-DD[.N].log` files.
    pub fn log_dir(&self) -> PathBuf {
        self.log_dir.read().clone()
    }

    /// Platform default log directory (`<config_root>/logs`).
    pub fn default_log_dir(&self) -> &Path {
        &self.default_log_dir
    }

    /// Returns `(failed_configured_dir, error_message)` if startup had to fall back from an
    /// unavailable custom log directory. Cleared once a valid directory is applied.
    pub fn fallback_warning(&self) -> Option<(PathBuf, String)> {
        self.fallback_warning.lock().clone()
    }

    /// Returns whether file logging is currently active.
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Enables or disables rotating file writes live with zero restart.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
        tracing::info!(file_logging = enabled, "Pawsh file logging toggled");
    }

    /// Updates the live `tracing` [`EnvFilter`] level dynamically without restarting.
    pub fn set_level(&self, level: LogLevel) {
        if let Some(handle) = &self.reload_handle {
            let next = build_filter_for_level(level);
            if let Err(err) = handle.reload(next) {
                tracing::warn!(%err, %level, "failed to reload tracing log level");
            } else {
                tracing::info!(%level, "Pawsh log level updated live");
            }
        }
    }

    /// Live-switches the active rotating log directory without restarting Pawsh.
    ///
    /// Creates missing directories on demand and verifies writability before switching.
    /// If validation or switching fails, returns `Err` and leaves the existing active directory
    /// untouched.
    pub fn set_log_dir(&self, cfg: &LogConfig, config_root: &Path) -> io::Result<PathBuf> {
        let clamped = cfg.clamped();
        let rot_cfg = clamped.to_rotation_config(config_root);
        let target_dir = rot_cfg.dir.clone();
        validate_writable_log_dir(&target_dir)?;

        {
            let mut guard_slot = self.guard.lock();
            if let Some(guard) = guard_slot.as_mut() {
                guard.switch_dir(target_dir.clone())?;
            } else if !self.is_noop {
                let (new_sink, new_guard) = NonBlockingLogSink::new(rot_cfg)?;
                self.sink_slot.store(Some(Arc::new(new_sink)));
                *guard_slot = Some(new_guard);
            }
        }

        self.log_dir.write().clone_from(&target_dir);
        *self.fallback_warning.lock() = None;
        tracing::info!(
            log_dir = %target_dir.display(),
            "Pawsh log directory updated live"
        );
        Ok(target_dir)
    }

    /// Synchronously flushes any buffered log records to disk.
    pub fn flush(&self) {
        if let Some(guard) = self.guard.lock().as_ref() {
            guard.flush();
        }
    }

    /// Installs a panic hook that records panics into the rotating log file and flushes
    /// buffered records before chaining to the previous hook.
    pub fn install_panic_hook(runtime: &Arc<Self>) {
        let weak = Arc::downgrade(runtime);
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let current = std::thread::current();
            let thread_name = current.name().unwrap_or("<unnamed>");
            let location = info
                .location()
                .map_or_else(|| "<unknown>".to_string(), ToString::to_string);
            let payload = if let Some(msg) = info.payload().downcast_ref::<&str>() {
                *msg
            } else if let Some(msg) = info.payload().downcast_ref::<String>() {
                msg.as_str()
            } else {
                "<non-string panic payload>"
            };

            if thread_name != "pawsh-log" {
                tracing::error!(
                    thread = %thread_name,
                    location = %location,
                    payload = %payload,
                    "Pawsh panic"
                );
                if let Some(rt) = weak.upgrade()
                    && let Some(guard_slot) = rt.guard.try_lock()
                    && let Some(guard) = guard_slot.as_ref()
                {
                    guard.flush();
                }
            }

            prev_hook(info);
        }));
    }

    /// Returns atomic logging telemetry counters, if the file sink is active.
    pub fn stats(&self) -> Option<LogStatsSnapshot> {
        self.sink_slot
            .load()
            .as_deref()
            .map(|s| s.stats().snapshot())
    }

    /// Reveals the effective rotating logs directory in the native OS file manager without blocking.
    pub fn open_logs_directory(&self) {
        let dir = self.log_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            tracing::warn!(dir = %dir.display(), %err, "failed to create logs directory before opening");
        }

        #[cfg(target_os = "windows")]
        let spawn_res = std::process::Command::new("explorer").arg(&dir).spawn();

        #[cfg(target_os = "macos")]
        let spawn_res = std::process::Command::new("open").arg(&dir).spawn();

        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        let spawn_res = std::process::Command::new("xdg-open").arg(&dir).spawn();

        if let Err(err) = spawn_res {
            tracing::warn!(dir = %dir.display(), %err, "failed to open logs directory");
        }
    }

    #[cfg(test)]
    fn new_local_for_test(cfg: &LogConfig, config_root: &Path) -> Arc<Self> {
        let clamped = cfg.clamped();
        let default_dir = LogConfig::default_log_dir(config_root);
        let rot_cfg = clamped.to_rotation_config(config_root);
        let outcome = create_initial_sink(&rot_cfg, &default_dir, false);
        Arc::new(Self {
            log_dir: RwLock::new(outcome.active_dir),
            default_log_dir: default_dir,
            fallback_warning: Mutex::new(outcome.fallback_warning),
            enabled: Arc::new(AtomicBool::new(clamped.enabled)),
            reload_handle: None,
            sink_slot: Arc::new(ArcSwapOption::new(outcome.sink.map(Arc::new))),
            guard: Mutex::new(outcome.guard),
            is_noop: false,
        })
    }
}

/// Resolves whether formatted logs should mirror to `stderr`.
///
/// An explicit `PAWSH_LOG_STDERR` override takes precedence; otherwise `stderr` logging is
/// enabled only in debug builds so release builds write strictly to rotating log files.
pub fn resolve_stderr_enabled(env_override: Option<&str>, is_debug: bool) -> bool {
    if let Some(raw) = env_override {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => return true,
            "0" | "false" | "no" | "off" => return false,
            _ => {}
        }
    }
    is_debug
}

/// Resolves the structured log output format from `PAWSH_LOG_FORMAT`.
///
/// Only `"json"` (case-insensitive, trimmed) selects [`LogFormat::Json`]; all other values
/// and `None` default to human-readable [`LogFormat::Text`].
pub fn resolve_log_format(env_override: Option<&str>) -> LogFormat {
    match env_override
        .map(|raw| raw.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("json") => LogFormat::Json,
        _ => LogFormat::Text,
    }
}

/// Builds a quiet-by-default [`EnvFilter`] applying `level` to Pawsh crates while keeping
/// noisy GPU/font dependencies at `warn` unless `Trace` is explicitly requested.
pub fn build_filter_for_level(level: LogLevel) -> EnvFilter {
    let lvl = level.as_filter_str();
    let spec = match level {
        LogLevel::Trace => "trace".to_string(),
        _ => format!("{lvl},gpui=warn,wgpu=warn,naga=warn,cosmic_text=warn,russh=warn"),
    };
    EnvFilter::new(spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::LogRotationConfig;

    #[test]
    fn build_filter_for_all_log_levels_succeeds() {
        for lvl in LogLevel::ALL {
            let _ = build_filter_for_level(lvl);
        }
    }

    #[test]
    fn resolve_stderr_enabled_respects_profile_and_env_override() {
        assert!(!resolve_stderr_enabled(None, false));
        assert!(resolve_stderr_enabled(None, true));

        for truthy in ["1", "true", "TRUE", " yes ", "On"] {
            assert!(resolve_stderr_enabled(Some(truthy), false));
            assert!(resolve_stderr_enabled(Some(truthy), true));
        }
        for falsy in ["0", "false", "FALSE", " no ", "Off"] {
            assert!(!resolve_stderr_enabled(Some(falsy), false));
            assert!(!resolve_stderr_enabled(Some(falsy), true));
        }

        assert!(!resolve_stderr_enabled(Some("invalid"), false));
        assert!(resolve_stderr_enabled(Some("invalid"), true));
    }

    #[test]
    fn toggleable_sink_respects_enabled_flag_without_blocking() {
        let dir = std::env::temp_dir().join(format!("pawsh-app-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let (sink, guard) = NonBlockingLogSink::new(LogRotationConfig {
            dir: dir.clone(),
            file_prefix: "pawsh-test".to_string(),
            max_file_bytes: 1024 * 1024,
            max_files: 3,
            channel_capacity: 64,
        })
        .expect("create sink");

        let enabled = Arc::new(AtomicBool::new(false));
        let toggle = ToggleableLogSink {
            enabled: Arc::clone(&enabled),
            inner: Arc::new(ArcSwapOption::from(Some(Arc::new(sink.clone())))),
        };

        {
            let mut w = toggle.make_writer();
            w.write_all(b"suppressed line\n").unwrap();
        }
        guard.flush();
        assert_eq!(sink.stats().snapshot().records_written, 0);

        enabled.store(true, Ordering::Relaxed);
        {
            let mut w = toggle.make_writer();
            w.write_all(b"active line\n").unwrap();
        }
        guard.flush();
        assert_eq!(sink.stats().snapshot().records_written, 1);

        drop(guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_runtime_live_switches_directories_and_falls_back_cleanly_on_invalid_paths() {
        let base =
            std::env::temp_dir().join(format!("pawsh-app-log-switch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("create test base dir");

        let blocking_file = base.join("cannot-be-dir.txt");
        std::fs::write(&blocking_file, b"file").expect("write blocking file");

        // 1. Startup with an invalid custom log_dir falls back cleanly to `<config_root>/logs`.
        let invalid_cfg = LogConfig {
            log_dir: Some(blocking_file.clone()),
            ..LogConfig::default()
        };
        let rt = LogRuntime::new_local_for_test(&invalid_cfg, &base);
        let default_dir = LogConfig::default_log_dir(&base);
        assert_eq!(rt.log_dir(), default_dir);
        assert_eq!(rt.default_log_dir(), default_dir.as_path());
        let (warn_path, warn_msg) = rt
            .fallback_warning()
            .expect("expected startup fallback warning");
        assert_eq!(warn_path, blocking_file);
        assert_ne!(warn_msg, "");

        // Emit a line into the fallback default sink.
        {
            let sink = rt.sink_slot.load();
            let sink = sink.as_deref().expect("fallback sink active");
            assert!(sink.try_enqueue_bytes(b"startup-fallback-line\n"));
        }
        rt.flush();

        // 2. Live-switch to a custom nested directory (created on demand).
        let custom_dir = base.join("custom").join("logs");
        let custom_cfg = LogConfig {
            log_dir: Some(custom_dir.clone()),
            ..LogConfig::default()
        };
        let switched = rt
            .set_log_dir(&custom_cfg, &base)
            .expect("switch to valid custom dir");
        assert_eq!(switched, custom_dir);
        assert_eq!(rt.log_dir(), custom_dir);
        assert!(rt.fallback_warning().is_none());

        {
            let sink = rt.sink_slot.load();
            let sink = sink.as_deref().expect("active sink");
            assert!(sink.try_enqueue_bytes(b"custom-dir-line\n"));
        }
        rt.flush();

        // 3. Attempting to switch to an invalid path (regular file) fails and preserves `custom_dir`.
        let _ = rt.set_log_dir(&invalid_cfg, &base).unwrap_err();
        assert_eq!(rt.log_dir(), custom_dir);

        // 4. Resetting back to default (log_dir = None) switches live back to `<config_root>/logs`.
        let reset_cfg = LogConfig::default();
        let back_to_default = rt
            .set_log_dir(&reset_cfg, &base)
            .expect("reset back to default dir");
        assert_eq!(back_to_default, default_dir);
        assert_eq!(rt.log_dir(), default_dir);

        // Drop guard before reading/removing on Windows so file handles are released cleanly.
        drop(rt);

        let date_tag = pawsh_core::utc_date_tag(std::time::SystemTime::now());
        let default_log =
            std::fs::read_to_string(default_dir.join(format!("pawsh.{date_tag}.log")))
                .expect("read default log");
        assert!(default_log.contains("startup-fallback-line"));
        let custom_log = std::fs::read_to_string(custom_dir.join(format!("pawsh.{date_tag}.log")))
            .expect("read custom log");
        assert!(custom_log.contains("custom-dir-line"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn noop_runtime_validates_and_updates_log_dir() {
        let base =
            std::env::temp_dir().join(format!("pawsh-app-log-noop-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("create test base dir");

        let default_dir = LogConfig::default_log_dir(&base);
        let rt = LogRuntime::noop(default_dir.clone(), false);
        assert_eq!(rt.log_dir(), default_dir);

        let custom_dir = base.join("noop-custom");
        let custom_cfg = LogConfig {
            log_dir: Some(custom_dir.clone()),
            ..LogConfig::default()
        };
        assert_eq!(rt.set_log_dir(&custom_cfg, &base).unwrap(), custom_dir);
        assert_eq!(rt.log_dir(), custom_dir);
        assert!(custom_dir.is_dir());

        let file_path = base.join("regular-file");
        std::fs::write(&file_path, b"x").unwrap();
        let bad_cfg = LogConfig {
            log_dir: Some(file_path),
            ..LogConfig::default()
        };
        let _ = rt.set_log_dir(&bad_cfg, &base).unwrap_err();
        assert_eq!(rt.log_dir(), custom_dir);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn resolve_log_format_defaults_to_text_and_accepts_json() {
        assert_eq!(resolve_log_format(None), LogFormat::Text);
        assert_eq!(resolve_log_format(Some("")), LogFormat::Text);
        assert_eq!(resolve_log_format(Some("text")), LogFormat::Text);
        assert_eq!(resolve_log_format(Some("yaml")), LogFormat::Text);
        assert_eq!(resolve_log_format(Some("json")), LogFormat::Json);
        assert_eq!(resolve_log_format(Some(" JSON ")), LogFormat::Json);
        assert_eq!(LogFormat::Text.as_str(), "text");
        assert_eq!(LogFormat::Json.as_str(), "json");
    }

    #[test]
    fn json_layer_emits_valid_json_with_fields_and_span_metadata() {
        #[derive(Clone)]
        struct SharedBuf(Arc<Mutex<Vec<u8>>>);

        struct SharedBufWriter(Arc<Mutex<Vec<u8>>>);

        impl Write for SharedBufWriter {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.lock().extend_from_slice(buf);
                Ok(buf.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        impl<'a> MakeWriter<'a> for SharedBuf {
            type Writer = SharedBufWriter;

            fn make_writer(&'a self) -> Self::Writer {
                SharedBufWriter(Arc::clone(&self.0))
            }
        }

        let buf = Arc::new(Mutex::new(Vec::new()));
        let subscriber = Registry::default().with(
            fmt::layer()
                .json()
                .with_current_span(true)
                .with_span_list(true)
                .with_target(true)
                .with_writer(SharedBuf(Arc::clone(&buf))),
        );

        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("spawn_session", session_id = "sess-42");
            let _enter = span.enter();
            tracing::info!(transport = "local", "session ready");
        });

        let raw = String::from_utf8(buf.lock().clone()).expect("valid utf-8 json log");
        let line = raw.lines().next().expect("json log line");
        let parsed: serde_json::Value = serde_json::from_str(line).expect("valid json log object");
        assert_eq!(parsed["fields"]["message"], "session ready");
        assert_eq!(parsed["fields"]["transport"], "local");
        assert_eq!(parsed["span"]["name"], "spawn_session");
        assert_eq!(parsed["span"]["session_id"], "sess-42");
        assert!(parsed["spans"].is_array());
    }
}
