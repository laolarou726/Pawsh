//! Process-wide non-blocking rotating file logging runtime (`LogRuntime`) for `pawsh-app`.
//!
//! Connects [`pawsh_core::NonBlockingLogSink`] into `tracing_subscriber` alongside a
//! dynamically reloadable [`EnvFilter`] so users can adjust log levels or toggle file
//! logging live from `Preferences -> Terminal -> Application Logging` without restarting
//! and with zero blocking disk I/O on the GPUI UI thread or PTY workers.

use parking_lot::Mutex;
use pawsh_config::LogConfig;
use pawsh_core::{LogGuard, LogLevel, LogStatsSnapshot, NonBlockingLogSink, NonBlockingLogWriter};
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
/// [`AtomicBool`] so disabling file logging live drops to a 1ns no-op without tearing down
/// the global `tracing` subscriber.
#[derive(Clone)]
struct ToggleableLogSink {
    enabled: Arc<AtomicBool>,
    inner: NonBlockingLogSink,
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
        if self.enabled.load(Ordering::Relaxed) {
            ToggleableLogWriter::Active(self.inner.make_writer())
        } else {
            ToggleableLogWriter::Noop
        }
    }
}

/// Process-lifetime logging handle owning the [`LogGuard`] background writer thread and
/// hot-reloadable [`EnvFilter`] handle.
pub struct LogRuntime {
    log_dir: PathBuf,
    enabled: Arc<AtomicBool>,
    reload_handle: Option<reload::Handle<EnvFilter, Registry>>,
    sink: Option<NonBlockingLogSink>,
    guard: Mutex<Option<LogGuard>>,
}

impl std::fmt::Debug for LogRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogRuntime")
            .field("log_dir", &self.log_dir)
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
            log_dir,
            enabled: Arc::new(AtomicBool::new(enabled)),
            reload_handle: None,
            sink: None,
            guard: Mutex::new(None),
        })
    }

    /// Initializes the global `tracing_subscriber` with a non-blocking rotating file sink
    /// and a hot-reloadable [`EnvFilter`].
    ///
    /// Safe to call even if `NonBlockingLogSink` cannot create the log directory or if a
    /// global subscriber was already installed (falls back gracefully without panicking).
    pub fn init(cfg: &LogConfig, config_root: &Path) -> Arc<Self> {
        let clamped = cfg.clamped();
        let rot_cfg = clamped.to_rotation_config(config_root);
        let log_dir = rot_cfg.dir.clone();
        let enabled = Arc::new(AtomicBool::new(clamped.enabled));

        let env_filter = EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| build_filter_for_level(clamped.level));
        let (filter_layer, reload_handle) = reload::Layer::new(env_filter);

        let env_stderr = std::env::var("PAWSH_LOG_STDERR").ok();
        let stderr_enabled = resolve_stderr_enabled(env_stderr.as_deref(), cfg!(debug_assertions));
        let env_format = std::env::var("PAWSH_LOG_FORMAT").ok();
        let log_format = resolve_log_format(env_format.as_deref());

        let (sink_opt, guard_opt) = match NonBlockingLogSink::new(rot_cfg) {
            Ok((sink, guard)) => (Some(sink), Some(guard)),
            Err(err) => {
                if stderr_enabled {
                    #[expect(
                        clippy::print_stderr,
                        reason = "tracing subscriber is not yet initialized; stderr is the fallback diagnostic sink"
                    )]
                    {
                        eprintln!(
                            "pawsh: failed to initialize rotating file log sink in {}: {err}",
                            log_dir.display()
                        );
                    }
                }
                (None, None)
            }
        };

        let file_layer = sink_opt.clone().map(|sink| {
            let toggleable = ToggleableLogSink {
                enabled: Arc::clone(&enabled),
                inner: sink,
            };
            match log_format {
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
            }
        });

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
                log_dir = %log_dir.display(),
                level = %clamped.level,
                format = log_format.as_str(),
                file_logging = clamped.enabled,
                stderr_logging = stderr_enabled,
                "Pawsh logging initialized"
            );
        }

        Arc::new(Self {
            log_dir,
            enabled,
            reload_handle: installed.then_some(reload_handle),
            sink: sink_opt,
            guard: Mutex::new(guard_opt),
        })
    }

    /// Directory receiving rotating `pawsh.YYYY-MM-DD[.N].log` files.
    pub fn log_dir(&self) -> &Path {
        &self.log_dir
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
        self.sink.as_ref().map(|s| s.stats().snapshot())
    }

    /// Reveals the rotating logs directory in the native OS file manager without blocking.
    pub fn open_logs_directory(&self) {
        let _ = std::fs::create_dir_all(&self.log_dir);
        let dir = self.log_dir.clone();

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
            inner: sink.clone(),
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
