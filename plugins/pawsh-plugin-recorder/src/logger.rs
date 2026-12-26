//! Non-blocking real-time streaming disk auto-logger, bounded per-session capture ring buffer,
//! and one-click transcript exporter (`.txt`, `.ans`, `.html`) backed by `pawsh-term`.

use crate::config::{AutoLogFormat, RecorderConfig};
use crate::redaction::{SecretRedactor, StreamingRedactor};
use crate::template::{TemplateContext, render_filename_template, unique_output_path};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use parking_lot::Mutex;
use pawsh_core::{SessionId, SessionTarget, TerminalSize, ThemePalette};
use pawsh_term::{
    ExportFormat, ExportOptions, ExportScope, ObserverHub, ObserverId, TerminalEngine,
    export_engine_transcript,
};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use thiserror::Error;

/// Callback invoked once on the background writer thread when a disk write or flush fails.
pub type DiskLogErrorCallback = Arc<dyn Fn(PathBuf, String) + Send + Sync>;

/// Bounded queue depth for non-blocking disk log writes per active auto-logged session.
const DISK_LOG_CHANNEL_CAPACITY: usize = 1024;

/// Errors produced by session logging or transcript export.
#[derive(Debug, Error)]
pub enum RecorderIoError {
    #[error("failed to create output directory '{path}': {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to write file '{path}': {source}")]
    WriteFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("no terminal output captured for session")]
    NoCapturedOutput,
}

/// Returns the canonical file extension for an [`ExportFormat`].
#[inline]
pub const fn export_format_extension(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::PlainText => "txt",
        ExportFormat::RawAnsi => "ans",
        ExportFormat::StyledHtml => "html",
    }
}

/// Bounded per-session raw byte & line capture buffer enabling instant one-click export
/// (`.txt`, `.ans`, `.html`) even when a caller does not pass a live `&TerminalEngine`.
#[derive(Clone, Debug)]
pub struct SessionCaptureBuffer {
    pub session_id: SessionId,
    pub target: SessionTarget,
    pub size: TerminalSize,
    max_bytes: usize,
    raw_chunks: VecDeque<Vec<u8>>,
    total_raw_bytes: usize,
    fallback_lines: VecDeque<String>,
    total_line_bytes: usize,
}

impl SessionCaptureBuffer {
    pub fn new(
        session_id: SessionId,
        target: SessionTarget,
        size: TerminalSize,
        max_bytes: usize,
    ) -> Self {
        Self {
            session_id,
            target,
            size,
            max_bytes: max_bytes.max(4096),
            raw_chunks: VecDeque::new(),
            total_raw_bytes: 0,
            fallback_lines: VecDeque::new(),
            total_line_bytes: 0,
        }
    }

    pub fn update_size(&mut self, size: TerminalSize) {
        self.size = size;
    }

    /// Appends a bounded raw output chunk, evicting oldest chunks if over `max_bytes`.
    pub fn push_raw_output(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let slice = if bytes.len() > self.max_bytes {
            &bytes[bytes.len() - self.max_bytes..]
        } else {
            bytes
        };
        while self.total_raw_bytes.saturating_add(slice.len()) > self.max_bytes {
            let Some(oldest) = self.raw_chunks.pop_front() else {
                break;
            };
            self.total_raw_bytes = self.total_raw_bytes.saturating_sub(oldest.len());
        }
        self.total_raw_bytes = self.total_raw_bytes.saturating_add(slice.len());
        self.raw_chunks.push_back(slice.to_vec());
    }

    /// Appends a completed line fallback (used if only line events were observed).
    pub fn push_line(&mut self, line: &str) {
        let len = line.len().saturating_add(2);
        while self.total_line_bytes.saturating_add(len) > self.max_bytes {
            let Some(oldest) = self.fallback_lines.pop_front() else {
                break;
            };
            self.total_line_bytes = self
                .total_line_bytes
                .saturating_sub(oldest.len().saturating_add(2));
        }
        self.total_line_bytes = self.total_line_bytes.saturating_add(len);
        self.fallback_lines.push_back(line.to_string());
    }

    /// Reconstructs a [`TerminalEngine`] populated with all captured session bytes and exports
    /// it via Wave 1 [`export_engine_transcript`], optionally applying [`SecretRedactor`].
    pub fn export_transcript(&self, options: &ExportOptions, redactor: &SecretRedactor) -> String {
        let scrollback = 10_000;
        let mut engine = TerminalEngine::new(self.size, scrollback);
        if self.raw_chunks.is_empty() {
            for line in &self.fallback_lines {
                engine.process_bytes(line.as_bytes());
                engine.process_bytes(b"\r\n");
            }
        } else {
            for chunk in &self.raw_chunks {
                engine.process_bytes(chunk);
            }
        }
        let exported = export_engine_transcript(&engine, options);
        if redactor.is_enabled() {
            redactor.redact(&exported)
        } else {
            exported
        }
    }

    pub fn has_content(&self) -> bool {
        !self.raw_chunks.is_empty() || !self.fallback_lines.is_empty()
    }
}

/// Exports directly from a live [`TerminalEngine`] using Wave 1 [`export_engine_transcript`],
/// optionally scrubbing secrets, and atomically writes the resulting file to `export_dir`.
pub fn export_engine_to_file(
    engine: &TerminalEngine,
    format: ExportFormat,
    scope: ExportScope,
    palette: &ThemePalette,
    target: &SessionTarget,
    config: &RecorderConfig,
    config_root: &Path,
) -> Result<PathBuf, RecorderIoError> {
    let options = ExportOptions {
        format,
        scope,
        palette: palette.clone(),
        title: Some(format!("Pawsh — {}", target.display_label())),
        trim_trailing_blank_lines: true,
    };
    let mut content = export_engine_transcript(engine, &options);
    if config.redact_secrets {
        let redactor = SecretRedactor::new(true, &config.custom_redaction_patterns);
        content = redactor.redact(&content);
    }
    write_export_file(&content, format, target, config, config_root)
}

/// Exports a captured session buffer to disk using Wave 1 [`export_engine_transcript`].
pub fn export_captured_session_to_file(
    capture: &SessionCaptureBuffer,
    format: ExportFormat,
    scope: ExportScope,
    palette: &ThemePalette,
    config: &RecorderConfig,
    config_root: &Path,
) -> Result<PathBuf, RecorderIoError> {
    let options = ExportOptions {
        format,
        scope,
        palette: palette.clone(),
        title: Some(format!("Pawsh — {}", capture.target.display_label())),
        trim_trailing_blank_lines: true,
    };
    let redactor = SecretRedactor::new(config.redact_secrets, &config.custom_redaction_patterns);
    let content = capture.export_transcript(&options, &redactor);
    write_export_file(&content, format, &capture.target, config, config_root)
}

/// Writes rendered export content into the configured export directory using the filename template.
pub fn write_export_file(
    content: &str,
    format: ExportFormat,
    target: &SessionTarget,
    config: &RecorderConfig,
    config_root: &Path,
) -> Result<PathBuf, RecorderIoError> {
    let dir = config.resolved_export_dir(config_root);
    fs::create_dir_all(&dir).map_err(|source| RecorderIoError::CreateDir {
        path: dir.clone(),
        source,
    })?;
    let ctx = TemplateContext::from_target(target);
    let ext = export_format_extension(format);
    let filename = render_filename_template(&config.export_filename_template, &ctx, Some(ext));
    let path = unique_output_path(&dir, &filename);
    fs::write(&path, content.as_bytes()).map_err(|source| RecorderIoError::WriteFile {
        path: path.clone(),
        source,
    })?;
    Ok(path)
}

enum DiskLogCmd {
    Line { text: String, timestamp_ms: u64 },
    RawBytes(Vec<u8>),
    Flush,
    Close,
}

/// Non-blocking streaming disk logger for an auto-logged terminal session.
///
/// All filesystem I/O and regex secret redaction run on a dedicated lightweight background
/// thread fed through a bounded `sync_channel` (`try_send` ONLY), guaranteeing zero stalls
/// on the VTE/PTY hot path.
pub struct StreamingDiskLogger {
    path: PathBuf,
    format: AutoLogFormat,
    tx: SyncSender<DiskLogCmd>,
    dropped: Arc<AtomicU64>,
    bytes_written: Arc<AtomicU64>,
    failed: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
    worker: Option<JoinHandle<()>>,
}

impl StreamingDiskLogger {
    /// Opens/creates `path` (creating parent directories) and starts the non-blocking log writer.
    pub fn start(
        path: PathBuf,
        format: AutoLogFormat,
        include_timestamps: bool,
        redactor: SecretRedactor,
    ) -> Result<Self, RecorderIoError> {
        Self::start_with_error_callback(path, format, include_timestamps, redactor, None)
    }

    /// Opens/creates `path` and starts the non-blocking log writer with an optional I/O failure
    /// callback invoked once if a disk write or flush fails.
    pub fn start_with_error_callback(
        path: PathBuf,
        format: AutoLogFormat,
        include_timestamps: bool,
        redactor: SecretRedactor,
        on_error: Option<DiskLogErrorCallback>,
    ) -> Result<Self, RecorderIoError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| RecorderIoError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|source| RecorderIoError::WriteFile {
                path: path.clone(),
                source,
            })?;

        Self::start_with_writer(
            path,
            format,
            include_timestamps,
            redactor,
            BufWriter::with_capacity(16 * 1024, file),
            on_error,
        )
    }

    /// Starts the non-blocking log writer against an arbitrary `Write` sink (used by disk
    /// startup and deterministic write/flush error regression tests).
    pub(crate) fn start_with_writer<W: Write + Send + 'static>(
        path: PathBuf,
        format: AutoLogFormat,
        include_timestamps: bool,
        redactor: SecretRedactor,
        writer: W,
        on_error: Option<DiskLogErrorCallback>,
    ) -> Result<Self, RecorderIoError> {
        let (tx, rx) = mpsc::sync_channel::<DiskLogCmd>(DISK_LOG_CHANNEL_CAPACITY);
        let dropped = Arc::new(AtomicU64::new(0));
        let bytes_written = Arc::new(AtomicU64::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let last_error = Arc::new(Mutex::new(None));
        let bytes_counter = Arc::clone(&bytes_written);
        let failed_worker = Arc::clone(&failed);
        let error_worker = Arc::clone(&last_error);
        let log_path = path.clone();

        let worker = thread::Builder::new()
            .name("pawsh-recorder-log".to_string())
            .spawn(move || {
                run_log_writer_loop(
                    writer,
                    &rx,
                    include_timestamps,
                    StreamingRedactor::new(redactor),
                    LogWriterContext {
                        bytes_written: &bytes_counter,
                        failed: &failed_worker,
                        last_error: &error_worker,
                        log_path: &log_path,
                        on_error: on_error.as_ref(),
                    },
                );
            })
            .map_err(|source| RecorderIoError::WriteFile {
                path: path.clone(),
                source,
            })?;

        Ok(Self {
            path,
            format,
            tx,
            dropped,
            bytes_written,
            failed,
            last_error,
            worker: Some(worker),
        })
    }

    #[inline]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[inline]
    pub fn format(&self) -> AutoLogFormat {
        self.format
    }

    #[inline]
    pub fn dropped_count(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn bytes_written(&self) -> u64 {
        self.bytes_written.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }

    /// Enqueues a completed plain-text line without blocking (drops & counts if queue is full).
    pub fn enqueue_line(&self, text: &str, timestamp_ms: u64) {
        if self.format != AutoLogFormat::PlainText || self.has_failed() {
            return;
        }
        match self.tx.try_send(DiskLogCmd::Line {
            text: text.to_string(),
            timestamp_ms,
        }) {
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// Enqueues raw ANSI bytes without blocking (used when `format == AutoLogFormat::RawAnsi`).
    pub fn enqueue_raw_bytes(&self, bytes: &[u8]) {
        if self.format != AutoLogFormat::RawAnsi || bytes.is_empty() || self.has_failed() {
            return;
        }
        match self.tx.try_send(DiskLogCmd::RawBytes(bytes.to_vec())) {
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// Requests an asynchronous flush of buffered log data to disk.
    pub fn request_flush(&self) {
        if self.has_failed() {
            return;
        }
        let _ = self.tx.try_send(DiskLogCmd::Flush);
    }

    /// Cleanly flushes and stops the background writer thread.
    pub fn stop(mut self) {
        self.stop_inner(true);
    }

    fn stop_inner(&mut self, blocking_send: bool) {
        if blocking_send {
            let _ = self.tx.send(DiskLogCmd::Close);
        } else {
            let _ = self.tx.try_send(DiskLogCmd::Close);
        }
        if let Some(handle) = self.worker.take()
            && handle.thread().id() != thread::current().id()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for StreamingDiskLogger {
    fn drop(&mut self) {
        self.stop_inner(false);
    }
}

#[derive(Clone, Copy)]
struct LogWriterContext<'a> {
    bytes_written: &'a AtomicU64,
    failed: &'a AtomicBool,
    last_error: &'a Mutex<Option<String>>,
    log_path: &'a Path,
    on_error: Option<&'a DiskLogErrorCallback>,
}

impl LogWriterContext<'_> {
    fn record_failure(&self, action: &str, err: &std::io::Error) {
        let msg = format!("{action} failed: {err}");
        tracing::error!(
            path = %self.log_path.display(),
            error = %msg,
            "session auto-logger I/O failure; stopping logger cleanly"
        );
        let notify = {
            let mut slot = self.last_error.lock();
            if slot.is_none() {
                *slot = Some(msg.clone());
                true
            } else {
                false
            }
        };
        self.failed.store(true, Ordering::Release);
        if notify && let Some(cb) = self.on_error {
            cb(self.log_path.to_path_buf(), msg);
        }
    }
}

fn run_log_writer_loop<W: Write>(
    mut writer: W,
    rx: &mpsc::Receiver<DiskLogCmd>,
    include_timestamps: bool,
    mut redactor: StreamingRedactor,
    ctx: LogWriterContext<'_>,
) {
    let tz = TimeZone::system();
    let mut had_error = false;

    while let Ok(cmd) = rx.recv() {
        match cmd {
            DiskLogCmd::Line { text, timestamp_ms } => {
                let sanitized = redactor.redact_line(&text);
                let out = if include_timestamps {
                    let prefix = format_hms_prefix(timestamp_ms, &tz);
                    format!("{prefix} {sanitized}\n")
                } else {
                    format!("{sanitized}\n")
                };
                if let Err(err) = writer.write_all(out.as_bytes()) {
                    ctx.record_failure("write session log line", &err);
                    had_error = true;
                    break;
                }
                ctx.bytes_written
                    .fetch_add(out.len() as u64, Ordering::Relaxed);
            }
            DiskLogCmd::RawBytes(raw) => {
                let text = String::from_utf8_lossy(&raw);
                let sanitized = redactor.redact_chunk(&text);
                if let Err(err) = writer.write_all(sanitized.as_bytes()) {
                    ctx.record_failure("write raw session log chunk", &err);
                    had_error = true;
                    break;
                }
                ctx.bytes_written
                    .fetch_add(sanitized.len() as u64, Ordering::Relaxed);
            }
            DiskLogCmd::Flush => {
                if let Err(err) = writer.flush() {
                    ctx.record_failure("flush session log", &err);
                    had_error = true;
                    break;
                }
            }
            DiskLogCmd::Close => {
                if let Err(err) = writer.flush() {
                    ctx.record_failure("final flush session log", &err);
                    had_error = true;
                }
                break;
            }
        }
    }
    if !had_error && let Err(err) = writer.flush() {
        ctx.record_failure("final flush session log", &err);
    }
}

fn format_hms_prefix(timestamp_ms: u64, tz: &TimeZone) -> String {
    let secs = i64::try_from(timestamp_ms / 1000).unwrap_or(i64::MAX);
    let ts = Timestamp::from_second(secs).unwrap_or_else(|_| Timestamp::now());
    let dt = ts.to_zoned_datetime(tz.clone()).datetime();
    format!("[{:02}:{:02}:{:02}]", dt.hour(), dt.minute(), dt.second())
}

/// Optional Wave 1 `pawsh_term::ObserverHub` attachment handle allowing Core or tests to feed
/// raw terminal output straight from a `SessionWorkerHandle`'s `ObserverHub` into a callback.
pub struct HubSubscriptionHandle {
    pub observer_id: ObserverId,
    pub hub: Arc<ObserverHub>,
}

impl HubSubscriptionHandle {
    pub fn unsubscribe(self) {
        self.hub.unsubscribe_raw_output(self.observer_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!(
            "pawsh-recorder-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn streaming_disk_logger_redacts_secrets_non_blockingly_and_flushes() {
        let dir = unique_temp_dir("autolog");
        let log_path = dir.join("prod-api.log");
        let redactor = SecretRedactor::new(true, &[r"CORP_SECRET_[0-9]+".to_string()]);
        let logger =
            StreamingDiskLogger::start(log_path.clone(), AutoLogFormat::PlainText, true, redactor)
                .expect("start disk logger");

        logger.enqueue_line(
            "starting deploy with password=MyRealPassword1",
            1_700_000_000_000,
        );
        logger.enqueue_line(
            "token=ghp_1234567890abcdefghij1234567890",
            1_700_000_001_000,
        );
        logger.enqueue_line("-----BEGIN RSA PRIVATE KEY-----", 1_700_000_002_000);
        logger.enqueue_line("MIIEpAIBAAKCAQEASuperSecretPemBodyLine", 1_700_000_003_000);
        logger.enqueue_line("-----END RSA PRIVATE KEY-----", 1_700_000_004_000);
        logger.enqueue_line("custom=CORP_SECRET_424242 done", 1_700_000_005_000);
        logger.stop();

        let disk = fs::read_to_string(&log_path).expect("read log file");
        assert!(!disk.contains("MyRealPassword1"));
        assert!(!disk.contains("ghp_1234567890"));
        assert!(!disk.contains("SuperSecretPemBodyLine"));
        assert!(!disk.contains("CORP_SECRET_424242"));
        assert!(disk.contains("password=[REDACTED]"));
        assert!(disk.contains("[REDACTED_GITHUB_TOKEN]"));
        assert!(disk.contains("[REDACTED_PEM_PRIVATE_KEY]"));
        assert!(disk.contains("custom=[REDACTED] done"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_engine_to_file_writes_txt_ans_and_html_with_redaction() {
        let dir = unique_temp_dir("export");
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 100);
        engine.process_bytes(
            b"\x1b[32mREADY\x1b[0m api_key=sk_live_secret_999999999999999\r\nhello world\r\n",
        );

        let cfg = RecorderConfig {
            export_dir: dir.to_string_lossy().to_string(),
            redact_secrets: true,
            ..RecorderConfig::default()
        };
        let target = SessionTarget::local_default();
        let palette = ThemePalette::core_default();

        let txt_path = export_engine_to_file(
            &engine,
            ExportFormat::PlainText,
            ExportScope::All,
            &palette,
            &target,
            &cfg,
            &dir,
        )
        .expect("export txt");
        let ans_path = export_engine_to_file(
            &engine,
            ExportFormat::RawAnsi,
            ExportScope::All,
            &palette,
            &target,
            &cfg,
            &dir,
        )
        .expect("export ans");
        let html_path = export_engine_to_file(
            &engine,
            ExportFormat::StyledHtml,
            ExportScope::All,
            &palette,
            &target,
            &cfg,
            &dir,
        )
        .expect("export html");

        assert_eq!(txt_path.extension().and_then(|e| e.to_str()), Some("txt"));
        assert_eq!(ans_path.extension().and_then(|e| e.to_str()), Some("ans"));
        assert_eq!(html_path.extension().and_then(|e| e.to_str()), Some("html"));

        let txt = fs::read_to_string(&txt_path).unwrap();
        assert!(txt.contains("READY api_key=[REDACTED]"));
        assert!(!txt.contains("sk_live_secret"));

        let ans = fs::read_to_string(&ans_path).unwrap();
        assert!(ans.contains("\x1b[0;32mREADY"));
        assert!(!ans.contains("sk_live_secret"));

        let html = fs::read_to_string(&html_path).unwrap();
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(html.contains("READY"));
        assert!(!html.contains("sk_live_secret"));

        let _ = fs::remove_dir_all(&dir);
    }

    struct FailingWriter {
        fail_write_after: Option<usize>,
        fail_flush: bool,
        writes_seen: Arc<AtomicU64>,
        flushes_seen: Arc<AtomicU64>,
    }

    impl Write for FailingWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let n = self.writes_seen.fetch_add(1, Ordering::SeqCst);
            if let Some(limit) = self.fail_write_after
                && n >= limit as u64
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::StorageFull,
                    "simulated disk full",
                ));
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.flushes_seen.fetch_add(1, Ordering::SeqCst);
            if self.fail_flush {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "simulated flush failure",
                ));
            }
            Ok(())
        }
    }

    #[test]
    fn streaming_disk_logger_surfaces_write_error_once_and_stops_cleanly() {
        let writes_seen = Arc::new(AtomicU64::new(0));
        let flushes_seen = Arc::new(AtomicU64::new(0));
        let callback_errors: Arc<Mutex<Vec<(PathBuf, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let cb_clone = Arc::clone(&callback_errors);

        let writer = FailingWriter {
            fail_write_after: Some(1),
            fail_flush: false,
            writes_seen: Arc::clone(&writes_seen),
            flushes_seen: Arc::clone(&flushes_seen),
        };
        let logger = StreamingDiskLogger::start_with_writer(
            PathBuf::from("/tmp/simulated-fail.log"),
            AutoLogFormat::PlainText,
            false,
            SecretRedactor::new(false, &[]),
            writer,
            Some(Arc::new(move |path, msg| {
                cb_clone.lock().push((path, msg));
            })),
        )
        .expect("start failing logger");

        logger.enqueue_line("first line ok", 0);
        logger.enqueue_line("second line triggers disk full", 1000);
        logger.enqueue_line("third line must not loop", 2000);

        // Wait briefly for background writer to process and exit cleanly on first failure.
        for _ in 0..50 {
            if logger.has_failed() {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }

        assert!(logger.has_failed());
        let err = logger.last_error().expect("error recorded");
        assert!(err.contains("simulated disk full"), "unexpected err: {err}");
        // Further enqueues are ignored cleanly without looping.
        logger.enqueue_line("fourth line ignored", 3000);
        logger.stop();

        let errs = callback_errors.lock();
        assert_eq!(errs.len(), 1, "error callback must fire exactly once");
        assert_eq!(errs[0].0, PathBuf::from("/tmp/simulated-fail.log"));
        assert_eq!(
            writes_seen.load(Ordering::SeqCst),
            2,
            "worker must stop immediately after first failed write"
        );
    }

    #[test]
    fn streaming_disk_logger_surfaces_flush_error_on_flush_and_stop() {
        let writes_seen = Arc::new(AtomicU64::new(0));
        let flushes_seen = Arc::new(AtomicU64::new(0));
        let callback_errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let cb_clone = Arc::clone(&callback_errors);

        let writer = FailingWriter {
            fail_write_after: None,
            fail_flush: true,
            writes_seen: Arc::clone(&writes_seen),
            flushes_seen: Arc::clone(&flushes_seen),
        };
        let logger = StreamingDiskLogger::start_with_writer(
            PathBuf::from("/tmp/flush-fail.log"),
            AutoLogFormat::PlainText,
            false,
            SecretRedactor::new(false, &[]),
            writer,
            Some(Arc::new(move |_path, msg| {
                cb_clone.lock().push(msg);
            })),
        )
        .expect("start flush-failing logger");

        logger.enqueue_line("buffered line", 0);
        logger.stop();

        let errs = callback_errors.lock();
        assert_eq!(errs.len(), 1, "final flush error must fire callback once");
        assert!(
            errs[0].contains("simulated flush failure"),
            "unexpected err: {}",
            errs[0]
        );
        assert_eq!(flushes_seen.load(Ordering::SeqCst), 1);
    }
}
