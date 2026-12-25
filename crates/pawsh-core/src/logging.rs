//! High-performance, non-blocking rotating file logging infrastructure for Pawsh Core & plugins.
//!
//! Producer threads (GPUI UI thread, VTE workers, SSH/PTY pumps) NEVER perform disk I/O:
//! - [`NonBlockingLogSink`] borrows a recycled `Vec<u8>` buffer from a small bounded pool,
//!   lets `tracing_subscriber::fmt` format into it, and hands it off via `try_send` over a
//!   bounded `sync_channel(4096)`.
//! - If the channel is saturated under extreme burst load, records are dropped immediately
//!   (incrementing [`LogStats::records_dropped`]) rather than stalling UI or terminal I/O.
//! - A dedicated `"pawsh-log"` background thread drains batches into a `64 KiB` [`BufWriter`],
//!   performs daily (`YYYY-MM-DD`) and size-based (`max_file_bytes`) rotation
//!   (`pawsh.YYYY-MM-DD[.N].log`), prunes old files beyond `max_files`, and recycles buffers.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::borrow::Cow;
use std::cell::Cell;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing_subscriber::fmt::MakeWriter;

/// Bounded producer-to-writer channel capacity.
pub const DEFAULT_LOG_CHANNEL_CAPACITY: usize = 4096;
/// Background writer buffered I/O chunk size (`64 KiB`).
pub const LOG_WRITER_BUF_CAPACITY: usize = 64 * 1024;
/// Filename prefix for standalone panic and native crash report files.
pub const CRASH_LOG_PREFIX: &str = "pawsh-crash-";
/// Default maximum number of retained crash report files.
pub const DEFAULT_MAX_CRASH_FILES: usize = 10;
/// Maximum recycled `Vec<u8>` buffers held in the pool.
const BUFFER_POOL_MAX_ITEMS: usize = 256;
/// Maximum retained capacity per recycled buffer (`8 KiB`) to bound memory after outlier lines.
const BUFFER_POOL_MAX_CAP: usize = 8 * 1024;
/// Initial per-record formatting buffer size (`256 B`).
const BUFFER_INIT_CAP: usize = 256;
/// Monotonic probe sequence counter for [`validate_writable_log_dir`].
static WRITE_PROBE_COUNTER: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static ISOLATED_PANIC_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Thread-local RAII guard marking a `catch_unwind` boundary (e.g. plugin isolation).
///
/// While at least one guard is live on the current thread, [`is_in_isolated_panic_scope`]
/// returns `true`, allowing the global panic hook to log the panic without writing a fatal
/// standalone crash report.
pub struct IsolatedPanicGuard {
    _not_send: PhantomData<*const ()>,
}

impl Drop for IsolatedPanicGuard {
    fn drop(&mut self) {
        ISOLATED_PANIC_DEPTH.with(|depth| {
            depth.set(depth.get().saturating_sub(1));
        });
    }
}

/// Enters an isolated panic scope on the current thread for the lifetime of the returned guard.
#[inline]
pub fn enter_isolated_panic_scope() -> IsolatedPanicGuard {
    ISOLATED_PANIC_DEPTH.with(|depth| {
        depth.set(depth.get().saturating_add(1));
    });
    IsolatedPanicGuard {
        _not_send: PhantomData,
    }
}

/// Returns `true` if the current thread is inside an [`IsolatedPanicGuard`] scope.
#[inline]
pub fn is_in_isolated_panic_scope() -> bool {
    ISOLATED_PANIC_DEPTH.with(Cell::get) > 0
}

/// Extracts a human-readable message from a Rust panic payload.
pub fn extract_panic_payload(payload: &(dyn Any + Send)) -> String {
    if let Some(msg) = payload.downcast_ref::<&str>() {
        (*msg).to_string()
    } else if let Some(msg) = payload.downcast_ref::<String>() {
        msg.clone()
    } else {
        "<non-string panic payload>".to_string()
    }
}

/// Returns today's active log file path (`<dir>/<file_prefix>.YYYY-MM-DD.log`).
pub fn active_log_file_path(dir: &Path, file_prefix: &str) -> PathBuf {
    let date_tag = utc_date_tag(SystemTime::now());
    dir.join(format!("{file_prefix}.{date_tag}.log"))
}

/// Lists standalone crash report files in `dir`, sorted newest first.
pub fn list_crash_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut matched: Vec<(SystemTime, String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with(CRASH_LOG_PREFIX)
            && Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("log"))
        {
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            matched.push((modified, name.to_string(), path));
        }
    }
    matched.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    matched.into_iter().map(|(_, _, path)| path).collect()
}

/// Prunes older standalone crash report files in `dir` beyond `max_files`.
pub fn prune_crash_files(dir: &Path, max_files: usize) {
    let max_keep = max_files.max(1);
    let files = list_crash_files(dir);
    for path in files.into_iter().skip(max_keep) {
        let _ = fs::remove_file(path);
    }
}

/// Ensures `dir` exists (creating missing directories on demand) and verifies the current
/// process has write permission to create log files inside it without leaving probe artifacts.
pub fn validate_writable_log_dir(dir: &Path) -> io::Result<()> {
    if dir.as_os_str().is_empty() || dir.to_str().is_some_and(|s| s.trim().is_empty()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "log directory path is empty",
        ));
    }
    if let Ok(meta) = fs::metadata(dir)
        && !meta.is_dir()
    {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "log directory path points to an existing file",
        ));
    }
    fs::create_dir_all(dir)?;

    let seq = WRITE_PROBE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let probe_path = dir.join(format!(".pawsh-log-probe-{}-{seq}.tmp", std::process::id()));
    let probe_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe_path)?;
    drop(probe_file);
    let _ = fs::remove_file(&probe_path);
    Ok(())
}

/// Application log verbosity level (persisted in `config.toml` and hot-reloadable).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    pub const ALL: [Self; 5] = [
        Self::Error,
        Self::Warn,
        Self::Info,
        Self::Debug,
        Self::Trace,
    ];

    /// Canonical `tracing_subscriber::EnvFilter` directive string.
    #[inline]
    pub const fn as_filter_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }

    /// Maps to [`tracing::Level`].
    #[inline]
    pub const fn to_tracing_level(self) -> tracing::Level {
        match self {
            Self::Error => tracing::Level::ERROR,
            Self::Warn => tracing::Level::WARN,
            Self::Info => tracing::Level::INFO,
            Self::Debug => tracing::Level::DEBUG,
            Self::Trace => tracing::Level::TRACE,
        }
    }

    /// Parses a case-insensitive log level label.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "error" | "err" => Some(Self::Error),
            "warn" | "warning" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            "trace" => Some(Self::Trace),
            _ => None,
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_filter_str())
    }
}

/// Configuration for [`NonBlockingLogSink`] file output, rotation, and retention.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogRotationConfig {
    /// Directory where log files are written (created automatically if absent).
    pub dir: PathBuf,
    /// Filename prefix (`"pawsh"` -> `pawsh.YYYY-MM-DD.log`).
    pub file_prefix: String,
    /// Maximum size of a single log file in bytes before rolling to `.N.log`.
    pub max_file_bytes: u64,
    /// Maximum total rotated + active log files retained for `file_prefix`.
    pub max_files: usize,
    /// Bounded channel capacity between producer threads and the background writer.
    pub channel_capacity: usize,
}

impl Default for LogRotationConfig {
    fn default() -> Self {
        Self {
            dir: PathBuf::from("logs"),
            file_prefix: "pawsh".to_string(),
            max_file_bytes: 10 * 1024 * 1024,
            max_files: 7,
            channel_capacity: DEFAULT_LOG_CHANNEL_CAPACITY,
        }
    }
}

/// Atomic lock-free telemetry counters for [`NonBlockingLogSink`].
#[derive(Debug, Default)]
pub struct LogStats {
    pub records_written: AtomicU64,
    pub bytes_written: AtomicU64,
    pub records_dropped: AtomicU64,
    pub write_errors: AtomicU64,
    pub rotations: AtomicU64,
}

/// Plain-data snapshot of [`LogStats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogStatsSnapshot {
    pub records_written: u64,
    pub bytes_written: u64,
    pub records_dropped: u64,
    pub write_errors: u64,
    pub rotations: u64,
}

impl LogStats {
    #[inline]
    pub fn snapshot(&self) -> LogStatsSnapshot {
        LogStatsSnapshot {
            records_written: self.records_written.load(Ordering::Relaxed),
            bytes_written: self.bytes_written.load(Ordering::Relaxed),
            records_dropped: self.records_dropped.load(Ordering::Relaxed),
            write_errors: self.write_errors.load(Ordering::Relaxed),
            rotations: self.rotations.load(Ordering::Relaxed),
        }
    }
}

enum LogCommand {
    Write(Vec<u8>),
    Flush(SyncSender<()>),
    SwitchDir {
        dir: PathBuf,
        ack: SyncSender<io::Result<()>>,
    },
    UpdateRotation {
        max_file_bytes: u64,
        max_files: usize,
    },
    Shutdown,
}

#[derive(Default)]
struct BufferPool {
    buffers: Mutex<Vec<Vec<u8>>>,
}

impl BufferPool {
    #[inline]
    fn checkout(&self) -> Vec<u8> {
        let mut guard = self.buffers.lock();
        if let Some(mut buf) = guard.pop() {
            buf.clear();
            buf
        } else {
            Vec::with_capacity(BUFFER_INIT_CAP)
        }
    }

    #[inline]
    fn recycle(&self, mut buf: Vec<u8>) {
        if buf.capacity() > BUFFER_POOL_MAX_CAP {
            return;
        }
        buf.clear();
        let mut guard = self.buffers.lock();
        if guard.len() < BUFFER_POOL_MAX_ITEMS {
            guard.push(buf);
        }
    }
}

/// Non-blocking, cloneable log sink compatible with [`tracing_subscriber::fmt::MakeWriter`].
#[derive(Clone)]
pub struct NonBlockingLogSink {
    tx: SyncSender<LogCommand>,
    pool: Arc<BufferPool>,
    stats: Arc<LogStats>,
}

impl fmt::Debug for NonBlockingLogSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NonBlockingLogSink")
            .field("stats", &self.stats.snapshot())
            .finish_non_exhaustive()
    }
}

/// RAII lifetime guard for the background `"pawsh-log"` writer thread.
///
/// Dropping `LogGuard` drains all queued log records, flushes the `BufWriter`, and joins the
/// background thread cleanly so no final shutdown logs are truncated.
pub struct LogGuard {
    tx: SyncSender<LogCommand>,
    stats: Arc<LogStats>,
    dir: PathBuf,
    worker: Option<JoinHandle<()>>,
}

impl fmt::Debug for LogGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LogGuard")
            .field("dir", &self.dir)
            .field("stats", &self.stats.snapshot())
            .finish_non_exhaustive()
    }
}

impl LogGuard {
    /// Directory receiving rotating log files.
    pub fn log_dir(&self) -> &Path {
        &self.dir
    }

    /// Returns shared atomic logging counters.
    pub fn stats(&self) -> &Arc<LogStats> {
        &self.stats
    }

    /// Synchronously flushes all currently queued records to disk.
    pub fn flush(&self) {
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        if self.tx.send(LogCommand::Flush(ack_tx)).is_ok() {
            let _ = ack_rx.recv_timeout(Duration::from_secs(5));
        }
    }

    /// Updates rotation size and file retention limits live on the background writer thread.
    pub fn update_rotation(&self, max_file_bytes: u64, max_files: usize) {
        let _ = self.tx.send(LogCommand::UpdateRotation {
            max_file_bytes,
            max_files,
        });
    }

    /// Validates `new_dir`, flushes and closes the currently open log file, and switches the
    /// background writer thread to emit subsequent log files into `new_dir` without restarting.
    ///
    /// If validation or switching fails, the previous directory remains active and untouched.
    pub fn switch_dir(&mut self, new_dir: PathBuf) -> io::Result<()> {
        validate_writable_log_dir(&new_dir)?;
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        self.tx
            .send(LogCommand::SwitchDir {
                dir: new_dir.clone(),
                ack: ack_tx,
            })
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "log writer thread is not running",
                )
            })?;
        let res = ack_rx.recv_timeout(Duration::from_secs(5)).map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for log directory switch",
            )
        })?;
        res?;
        self.dir = new_dir;
        Ok(())
    }
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        let _ = self.tx.send(LogCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl NonBlockingLogSink {
    /// Spawns the dedicated `"pawsh-log"` background writer thread and returns `(sink, guard)`.
    pub fn new(config: LogRotationConfig) -> io::Result<(Self, LogGuard)> {
        validate_writable_log_dir(&config.dir)?;

        let cap = config.channel_capacity.max(16);
        let (tx, rx) = mpsc::sync_channel(cap);
        let pool = Arc::new(BufferPool::default());
        let stats = Arc::new(LogStats::default());
        let log_dir = config.dir.clone();

        let worker_pool = Arc::clone(&pool);
        let worker_stats = Arc::clone(&stats);
        let mut worker_cfg = config;

        let handle = thread::Builder::new()
            .name("pawsh-log".to_string())
            .spawn(move || {
                run_log_writer_thread(&mut worker_cfg, &rx, &worker_pool, &worker_stats);
            })?;

        let sink = Self {
            tx: tx.clone(),
            pool,
            stats: Arc::clone(&stats),
        };
        let guard = LogGuard {
            tx,
            stats,
            dir: log_dir,
            worker: Some(handle),
        };
        Ok((sink, guard))
    }

    /// Returns shared atomic logging counters.
    #[inline]
    pub fn stats(&self) -> &Arc<LogStats> {
        &self.stats
    }

    /// Synchronously appends `bytes` directly to today's log file and calls `sync_data()`.
    ///
    /// Intended strictly for fatal panic/emergency paths when the background writer thread may
    /// be unavailable, saturated, or disabled.
    pub fn write_emergency_sync(
        dir: &Path,
        file_prefix: &str,
        bytes: &[u8],
    ) -> io::Result<PathBuf> {
        fs::create_dir_all(dir)?;
        let path = active_log_file_path(dir, file_prefix);
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_data()?;
        Ok(path)
    }

    /// Enqueues a single raw byte slice non-blockingly (`try_send`).
    ///
    /// Returns `true` if accepted, `false` if dropped due to backpressure or shutdown.
    #[inline]
    pub fn try_enqueue_bytes(&self, bytes: &[u8]) -> bool {
        if bytes.is_empty() {
            return true;
        }
        let mut buf = self.pool.checkout();
        buf.extend_from_slice(bytes);
        self.enqueue_buf(buf)
    }

    #[inline]
    fn enqueue_buf(&self, buf: Vec<u8>) -> bool {
        if buf.is_empty() {
            self.pool.recycle(buf);
            return true;
        }
        match self.tx.try_send(LogCommand::Write(buf)) {
            Ok(()) => true,
            Err(
                TrySendError::Full(LogCommand::Write(returned))
                | TrySendError::Disconnected(LogCommand::Write(returned)),
            ) => {
                self.stats.records_dropped.fetch_add(1, Ordering::Relaxed);
                self.pool.recycle(returned);
                false
            }
            Err(_) => {
                self.stats.records_dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }
}

impl Write for NonBlockingLogSink {
    #[inline]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = self.try_enqueue_bytes(buf);
        Ok(buf.len())
    }

    #[inline]
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Per-event writer created by [`MakeWriter`] that accumulates formatted bytes into one
/// pooled buffer and hands it off atomically on drop (zero producer blocking).
pub struct NonBlockingLogWriter {
    sink: NonBlockingLogSink,
    buf: Option<Vec<u8>>,
}

impl Write for NonBlockingLogWriter {
    #[inline]
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if let Some(buf) = &mut self.buf {
            buf.extend_from_slice(data);
        }
        Ok(data.len())
    }

    #[inline]
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for NonBlockingLogWriter {
    #[inline]
    fn drop(&mut self) {
        if let Some(buf) = self.buf.take() {
            let _ = self.sink.enqueue_buf(buf);
        }
    }
}

impl<'a> MakeWriter<'a> for NonBlockingLogSink {
    type Writer = NonBlockingLogWriter;

    #[inline]
    fn make_writer(&'a self) -> Self::Writer {
        let buf = self.pool.checkout();
        NonBlockingLogWriter {
            sink: self.clone(),
            buf: Some(buf),
        }
    }
}

/// Lightweight structured logger helper passed to plugins via `PluginActivateContext::logger()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginLogger {
    plugin_id: Cow<'static, str>,
}

impl PluginLogger {
    pub fn new(plugin_id: impl Into<Cow<'static, str>>) -> Self {
        Self {
            plugin_id: plugin_id.into(),
        }
    }

    #[inline]
    pub fn plugin_id(&self) -> &str {
        self.plugin_id.as_ref()
    }

    #[inline]
    pub fn error(&self, message: &str) {
        tracing::error!(plugin = %self.plugin_id, "{message}");
    }

    #[inline]
    pub fn warn(&self, message: &str) {
        tracing::warn!(plugin = %self.plugin_id, "{message}");
    }

    #[inline]
    pub fn info(&self, message: &str) {
        tracing::info!(plugin = %self.plugin_id, "{message}");
    }

    #[inline]
    pub fn debug(&self, message: &str) {
        tracing::debug!(plugin = %self.plugin_id, "{message}");
    }

    #[inline]
    pub fn trace(&self, message: &str) {
        tracing::trace!(plugin = %self.plugin_id, "{message}");
    }
}

/// Ergonomic structured logging macros wrapping `tracing::*` with standardized `pawsh` fields.
#[macro_export]
macro_rules! pawsh_log_error {
    ($($arg:tt)+) => {
        $crate::__tracing::error!($($arg)+)
    };
}

#[macro_export]
macro_rules! pawsh_log_warn {
    ($($arg:tt)+) => {
        $crate::__tracing::warn!($($arg)+)
    };
}

#[macro_export]
macro_rules! pawsh_log_info {
    ($($arg:tt)+) => {
        $crate::__tracing::info!($($arg)+)
    };
}

#[macro_export]
macro_rules! pawsh_log_debug {
    ($($arg:tt)+) => {
        $crate::__tracing::debug!($($arg)+)
    };
}

#[macro_export]
macro_rules! pawsh_log_trace {
    ($($arg:tt)+) => {
        $crate::__tracing::trace!($($arg)+)
    };
}

// ---------------------------------------------------------------------------
// Background Rotating File Writer Thread
// ---------------------------------------------------------------------------

struct ActiveLogFile {
    date_tag: String,
    path: PathBuf,
    writer: BufWriter<File>,
    written_bytes: u64,
}

fn run_log_writer_thread(
    config: &mut LogRotationConfig,
    rx: &Receiver<LogCommand>,
    pool: &BufferPool,
    stats: &LogStats,
) {
    let mut max_bytes = config.max_file_bytes.max(1024);
    let mut max_files = config.max_files.max(1);
    let mut active: Option<ActiveLogFile> = if let Ok(file) = open_today_file(config) {
        Some(file)
    } else {
        stats.write_errors.fetch_add(1, Ordering::Relaxed);
        None
    };

    let flush_active = |active: &mut Option<ActiveLogFile>| {
        let flush_failed = active
            .as_mut()
            .is_some_and(|file| file.writer.flush().is_err());
        if flush_failed {
            stats.write_errors.fetch_add(1, Ordering::Relaxed);
            *active = None;
        }
    };

    let write_record = |config: &LogRotationConfig,
                        active: &mut Option<ActiveLogFile>,
                        bytes: &[u8],
                        cur_max_bytes: u64,
                        cur_max_files: usize| {
        let today = utc_date_tag(SystemTime::now());
        let needs_daily_roll = active.as_ref().is_some_and(|f| f.date_tag != today);
        let needs_size_roll = active.as_ref().is_some_and(|f| {
            f.written_bytes > 0 && f.written_bytes + bytes.len() as u64 > cur_max_bytes
        });

        if needs_daily_roll || needs_size_roll {
            if let Some(mut old) = active.take() {
                if old.writer.flush().is_err() {
                    stats.write_errors.fetch_add(1, Ordering::Relaxed);
                }
                drop(old.writer);
                if needs_size_roll && !needs_daily_roll {
                    let _ = rotate_size_file(
                        &config.dir,
                        &config.file_prefix,
                        &old.date_tag,
                        &old.path,
                    );
                }
                stats.rotations.fetch_add(1, Ordering::Relaxed);
            }
            prune_old_log_files(&config.dir, &config.file_prefix, cur_max_files);
        }

        if active.is_none() {
            match open_today_file(config) {
                Ok(file) => *active = Some(file),
                Err(_) => {
                    stats.write_errors.fetch_add(1, Ordering::Relaxed);
                }
            }
            prune_old_log_files(&config.dir, &config.file_prefix, cur_max_files);
        }

        let mut failed = false;
        if let Some(file) = active.as_mut() {
            if file.writer.write_all(bytes).is_ok() {
                file.written_bytes = file.written_bytes.saturating_add(bytes.len() as u64);
                stats.records_written.fetch_add(1, Ordering::Relaxed);
                stats
                    .bytes_written
                    .fetch_add(bytes.len() as u64, Ordering::Relaxed);
            } else {
                stats.write_errors.fetch_add(1, Ordering::Relaxed);
                failed = true;
            }
        }
        if failed {
            *active = None;
        }
    };

    let apply_switch_dir = |config: &mut LogRotationConfig,
                            active: &mut Option<ActiveLogFile>,
                            dir: PathBuf,
                            cur_max_files: usize|
     -> io::Result<()> {
        if dir == config.dir {
            return validate_writable_log_dir(&dir);
        }
        validate_writable_log_dir(&dir)?;
        if let Some(mut old) = active.take() {
            if old.writer.flush().is_err() {
                stats.write_errors.fetch_add(1, Ordering::Relaxed);
            }
            drop(old.writer);
        }
        config.dir = dir;
        prune_old_log_files(&config.dir, &config.file_prefix, cur_max_files);
        Ok(())
    };

    let apply_rotation_update = |config: &mut LogRotationConfig,
                                 cur_max_bytes: &mut u64,
                                 cur_max_files: &mut usize,
                                 new_max_bytes: u64,
                                 new_max_files: usize| {
        let clamped_bytes = new_max_bytes.max(1024);
        let clamped_files = new_max_files.max(1);
        *cur_max_bytes = clamped_bytes;
        *cur_max_files = clamped_files;
        config.max_file_bytes = clamped_bytes;
        config.max_files = clamped_files;
        prune_old_log_files(&config.dir, &config.file_prefix, clamped_files);
    };

    loop {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(LogCommand::Write(buf)) => {
                write_record(config, &mut active, &buf, max_bytes, max_files);
                pool.recycle(buf);

                // Drain immediately available burst records before flushing once.
                let mut shutdown = false;
                let mut flush_acks: Vec<SyncSender<()>> = Vec::new();
                for _ in 0..256 {
                    match rx.try_recv() {
                        Ok(LogCommand::Write(more)) => {
                            write_record(config, &mut active, &more, max_bytes, max_files);
                            pool.recycle(more);
                        }
                        Ok(LogCommand::Flush(ack)) => {
                            flush_acks.push(ack);
                        }
                        Ok(LogCommand::SwitchDir { dir, ack }) => {
                            flush_active(&mut active);
                            for pending_ack in std::mem::take(&mut flush_acks) {
                                let _ = pending_ack.try_send(());
                            }
                            let res = apply_switch_dir(config, &mut active, dir, max_files);
                            let _ = ack.try_send(res);
                        }
                        Ok(LogCommand::UpdateRotation {
                            max_file_bytes,
                            max_files: next_files,
                        }) => {
                            apply_rotation_update(
                                config,
                                &mut max_bytes,
                                &mut max_files,
                                max_file_bytes,
                                next_files,
                            );
                        }
                        Ok(LogCommand::Shutdown) | Err(TryRecvError::Disconnected) => {
                            shutdown = true;
                            break;
                        }
                        Err(TryRecvError::Empty) => break,
                    }
                }
                flush_active(&mut active);
                for ack in flush_acks {
                    let _ = ack.try_send(());
                }
                if shutdown {
                    break;
                }
            }
            Ok(LogCommand::Flush(ack)) => {
                flush_active(&mut active);
                let _ = ack.try_send(());
            }
            Ok(LogCommand::SwitchDir { dir, ack }) => {
                flush_active(&mut active);
                let res = apply_switch_dir(config, &mut active, dir, max_files);
                let _ = ack.try_send(res);
            }
            Ok(LogCommand::UpdateRotation {
                max_file_bytes,
                max_files: next_files,
            }) => {
                apply_rotation_update(
                    config,
                    &mut max_bytes,
                    &mut max_files,
                    max_file_bytes,
                    next_files,
                );
            }
            Ok(LogCommand::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                flush_active(&mut active);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                flush_active(&mut active);
            }
        }
    }
}

fn open_today_file(config: &LogRotationConfig) -> io::Result<ActiveLogFile> {
    fs::create_dir_all(&config.dir)?;
    let date_tag = utc_date_tag(SystemTime::now());
    let path = config
        .dir
        .join(format!("{}.{}.log", config.file_prefix, date_tag));
    let file = OpenOptions::new().create(true).append(true).open(&path)?;
    let written_bytes = file.metadata().map_or(0, |m| m.len());
    Ok(ActiveLogFile {
        date_tag,
        path,
        writer: BufWriter::with_capacity(LOG_WRITER_BUF_CAPACITY, file),
        written_bytes,
    })
}

fn rotate_size_file(
    dir: &Path,
    prefix: &str,
    date_tag: &str,
    active_path: &Path,
) -> io::Result<()> {
    if !active_path.exists() {
        return Ok(());
    }
    let mut seq = 1u32;
    loop {
        let candidate = dir.join(format!("{prefix}.{date_tag}.{seq}.log"));
        if !candidate.exists() {
            return fs::rename(active_path, candidate);
        }
        seq = seq.saturating_add(1);
        if seq > 10_000 {
            return fs::remove_file(active_path);
        }
    }
}

fn prune_old_log_files(dir: &Path, prefix: &str, max_files: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let head = format!("{prefix}.");
    let mut matched: Vec<(SystemTime, String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with(&head)
            && Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("log"))
        {
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            matched.push((modified, name.to_string(), path));
        }
    }
    if matched.len() <= max_files {
        return;
    }
    // Sort oldest first so we remove surplus older files while preserving newest `max_files`.
    matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let remove_count = matched.len().saturating_sub(max_files);
    for (_, _, path) in matched.into_iter().take(remove_count) {
        let _ = fs::remove_file(path);
    }
}

/// Converts a [`SystemTime`] into a UTC `"YYYY-MM-DD"` date tag using Howard Hinnant's
/// civil-from-days algorithm (zero external date/time crate dependencies).
pub fn utc_date_tag(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = (secs / 86_400).cast_signed();
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Converts a [`SystemTime`] into a compact UTC timestamp (`"YYYYMMDD-HHMMSS"`).
pub fn format_utc_timestamp_compact(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = (secs / 86_400).cast_signed();
    let day_secs = secs % 86_400;
    let hour = day_secs / 3600;
    let min = (day_secs % 3600) / 60;
    let sec = day_secs % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}{month:02}{day:02}-{hour:02}{min:02}{sec:02}")
}

/// Converts a [`SystemTime`] into an ISO-8601 UTC timestamp (`"YYYY-MM-DDTHH:MM:SSZ"`).
pub fn format_utc_timestamp_iso(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = (secs / 86_400).cast_signed();
    let day_secs = secs % 86_400;
    let hour = day_secs / 3600;
    let min = (day_secs % 3600) / 60;
    let sec = day_secs % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
}

#[inline]
fn civil_from_days(days_since_unix_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097).cast_unsigned(); // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe.cast_signed() + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = y + i64::from(m <= 2);
    (
        year,
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn utc_date_tag_handles_known_epochs() {
        assert_eq!(utc_date_tag(UNIX_EPOCH), "1970-01-01");
        // 2026-01-01T00:00:00Z = 1767225600
        let ts = UNIX_EPOCH + Duration::from_hours(490896);
        assert_eq!(utc_date_tag(ts), "2026-01-01");
    }

    #[test]
    fn nonblocking_sink_writes_rotates_prunes_and_flushes() {
        let dir = TempDir::new().unwrap();
        let cfg = LogRotationConfig {
            dir: dir.path().to_path_buf(),
            file_prefix: "pawsh-test".to_string(),
            max_file_bytes: 1024,
            max_files: 3,
            channel_capacity: 256,
        };
        let (sink, guard) = NonBlockingLogSink::new(cfg).unwrap();

        let line = "INFO pawsh_core: rotating log test record payload 0123456789abcdef\n";
        for _ in 0..80 {
            assert!(sink.try_enqueue_bytes(line.as_bytes()));
        }
        guard.flush();

        let snap = guard.stats().snapshot();
        assert_eq!(snap.records_written, 80);
        assert_eq!(snap.records_dropped, 0);
        assert!(
            snap.rotations >= 2,
            "expected multiple rotations, got {snap:?}"
        );

        let files: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| {
                n.starts_with("pawsh-test.")
                    && Path::new(n)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("log"))
            })
            .collect();
        assert!(
            files.len() <= 3,
            "retention cap should keep <= 3 files, found {files:?}"
        );
        assert_ne!(files, [] as [String; 0]);

        drop(guard);
    }

    #[test]
    fn make_writer_integrates_with_tracing_and_counts_drops_when_saturated() {
        let dir = TempDir::new().unwrap();
        let cfg = LogRotationConfig {
            dir: dir.path().to_path_buf(),
            file_prefix: "pawsh-mw".to_string(),
            max_file_bytes: 1024 * 1024,
            max_files: 3,
            channel_capacity: 64,
        };
        let (sink, guard) = NonBlockingLogSink::new(cfg).unwrap();

        {
            let mut w = sink.make_writer();
            w.write_all(b"hello via make_writer\n").unwrap();
        }
        guard.flush();
        assert_eq!(guard.stats().snapshot().records_written, 1);

        // Saturate a disconnected channel to verify non-blocking drop accounting deterministically.
        drop(guard);
        assert!(!sink.try_enqueue_bytes(b"after shutdown\n"));
        assert_eq!(sink.stats().snapshot().records_dropped, 1);
    }

    #[test]
    fn log_level_parsing_and_plugin_logger_helpers() {
        assert_eq!(LogLevel::parse("WARN"), Some(LogLevel::Warn));
        assert_eq!(LogLevel::parse("debug"), Some(LogLevel::Debug));
        assert_eq!(LogLevel::parse("unknown"), None);

        let logger = PluginLogger::new("pawsh.demo");
        assert_eq!(logger.plugin_id(), "pawsh.demo");
        logger.debug("structured debug test");
        pawsh_log_debug!(plugin = "pawsh.core", "macro test");
    }

    #[test]
    fn validate_writable_log_dir_creates_nested_dirs_and_rejects_invalid_paths() {
        let _ = validate_writable_log_dir(Path::new("")).unwrap_err();
        let _ = validate_writable_log_dir(Path::new("   ")).unwrap_err();

        let base = TempDir::new().unwrap();
        let nested = base.path().join("nested").join("logs");
        validate_writable_log_dir(&nested).unwrap();
        assert!(nested.is_dir());
        // No temporary write probe files should remain in the directory.
        let entries: Vec<_> = fs::read_dir(&nested).unwrap().flatten().collect();
        assert!(entries.is_empty(), "expected clean dir, got {entries:?}");

        let regular_file = base.path().join("not-a-dir.txt");
        fs::write(&regular_file, b"file").unwrap();
        let _ = validate_writable_log_dir(&regular_file).unwrap_err();
    }

    #[test]
    fn guard_switch_dir_repoints_live_writer_and_preserves_old_dir_on_error() {
        let base = TempDir::new().unwrap();
        let dir_a = base.path().join("dir-a");
        let dir_b = base.path().join("nested").join("dir-b");
        let regular_file = base.path().join("blocking-file");
        fs::write(&regular_file, b"not a directory").unwrap();

        let (sink, mut guard) = NonBlockingLogSink::new(LogRotationConfig {
            dir: dir_a.clone(),
            file_prefix: "pawsh-switch".to_string(),
            max_file_bytes: 1024 * 1024,
            max_files: 3,
            channel_capacity: 64,
        })
        .unwrap();

        assert!(sink.try_enqueue_bytes(b"record-in-a\n"));
        guard.flush();

        // Attempting to switch onto a regular file must fail and keep `dir_a` active.
        let _ = guard.switch_dir(regular_file).unwrap_err();
        assert_eq!(guard.log_dir(), dir_a.as_path());
        assert!(sink.try_enqueue_bytes(b"still-in-a\n"));
        guard.flush();

        // Switching to a valid (not-yet-created) directory succeeds live.
        guard.switch_dir(dir_b.clone()).unwrap();
        assert_eq!(guard.log_dir(), dir_b.as_path());
        assert!(sink.try_enqueue_bytes(b"record-in-b\n"));
        guard.flush();
        drop(guard);

        let date_tag = utc_date_tag(SystemTime::now());
        let log_a = fs::read_to_string(dir_a.join(format!("pawsh-switch.{date_tag}.log"))).unwrap();
        assert!(log_a.contains("record-in-a"));
        assert!(log_a.contains("still-in-a"));
        assert!(!log_a.contains("record-in-b"));

        let log_b = fs::read_to_string(dir_b.join(format!("pawsh-switch.{date_tag}.log"))).unwrap();
        assert!(log_b.contains("record-in-b"));
        assert!(!log_b.contains("record-in-a"));
    }

    #[test]
    fn guard_update_rotation_prunes_existing_files_live() {
        let dir = TempDir::new().unwrap();
        let (sink, guard) = NonBlockingLogSink::new(LogRotationConfig {
            dir: dir.path().to_path_buf(),
            file_prefix: "pawsh-rot".to_string(),
            max_file_bytes: 1024,
            max_files: 6,
            channel_capacity: 256,
        })
        .unwrap();

        let line = "INFO pawsh_core: rotation update payload 0123456789abcdef0123456789abcdef\n";
        for _ in 0..80 {
            assert!(sink.try_enqueue_bytes(line.as_bytes()));
        }
        guard.flush();

        guard.update_rotation(1024, 2);
        guard.flush();

        let remaining: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("pawsh-rot."))
            .collect();
        assert!(
            remaining.len() <= 2,
            "expected <= 2 files after live retention update, found {remaining:?}"
        );
        drop(guard);
    }

    #[test]
    fn emergency_sync_write_creates_dir_and_appends() {
        let base = TempDir::new().unwrap();
        let logs = base.path().join("nested").join("logs");
        let p1 = NonBlockingLogSink::write_emergency_sync(&logs, "pawsh", b"first fatal line\n")
            .unwrap();
        let p2 = NonBlockingLogSink::write_emergency_sync(&logs, "pawsh", b"second fatal line\n")
            .unwrap();
        assert_eq!(p1, p2);
        assert_eq!(p1, active_log_file_path(&logs, "pawsh"));
        let contents = fs::read_to_string(&p1).unwrap();
        assert!(contents.contains("first fatal line"));
        assert!(contents.contains("second fatal line"));
    }

    #[test]
    fn isolated_panic_scope_tracks_nesting_and_unwind_safety() {
        assert!(!is_in_isolated_panic_scope());
        {
            let _outer = enter_isolated_panic_scope();
            assert!(is_in_isolated_panic_scope());
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _inner = enter_isolated_panic_scope();
                assert!(is_in_isolated_panic_scope());
                panic!("boom-str");
            }));
            assert!(is_in_isolated_panic_scope());
            let err_payload = caught.unwrap_err();
            assert_eq!(extract_panic_payload(&*err_payload), "boom-str");
        }
        assert!(!is_in_isolated_panic_scope());

        let owned: Box<dyn Any + Send> = Box::new(String::from("owned boom"));
        assert_eq!(extract_panic_payload(&*owned), "owned boom");
        let other: Box<dyn Any + Send> = Box::new(42u32);
        assert_eq!(extract_panic_payload(&*other), "<non-string panic payload>");
    }

    #[test]
    fn timestamp_formatters_and_crash_file_retention() {
        assert_eq!(format_utc_timestamp_compact(UNIX_EPOCH), "19700101-000000");
        assert_eq!(format_utc_timestamp_iso(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        let ts = UNIX_EPOCH + Duration::from_secs(1_767_225_600 + 3661);
        assert_eq!(format_utc_timestamp_compact(ts), "20260101-010101");
        assert_eq!(format_utc_timestamp_iso(ts), "2026-01-01T01:01:01Z");

        let dir = TempDir::new().unwrap();
        for i in 0..5u32 {
            let p = dir
                .path()
                .join(format!("{CRASH_LOG_PREFIX}2026010{i}-000000-pid1.log"));
            fs::write(&p, format!("crash {i}")).unwrap();
        }
        // Unrelated file must never be pruned or listed.
        fs::write(dir.path().join("pawsh.2026-01-01.log"), b"normal").unwrap();

        let before = list_crash_files(dir.path());
        assert_eq!(before.len(), 5);
        prune_crash_files(dir.path(), 3);
        let after = list_crash_files(dir.path());
        assert_eq!(after.len(), 3);
        assert!(dir.path().join("pawsh.2026-01-01.log").exists());
    }
}
