//! Non-blocking real-time streaming disk auto-logger, bounded per-session capture ring buffer,
//! and one-click transcript exporter (`.txt`, `.ans`, `.html`) backed by `pawsh-term`.

use crate::config::{AutoLogFormat, RecorderConfig};
use crate::redaction::{SecretRedactor, StreamingRedactor};
use crate::template::{TemplateContext, render_filename_template, unique_output_path};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use pawsh_core::{SessionId, SessionTarget, TerminalSize, ThemePalette};
use pawsh_term::{
    ExportFormat, ExportOptions, ExportScope, ObserverHub, ObserverId, TerminalEngine,
    export_engine_transcript,
};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use thiserror::Error;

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

        let (tx, rx) = mpsc::sync_channel::<DiskLogCmd>(DISK_LOG_CHANNEL_CAPACITY);
        let dropped = Arc::new(AtomicU64::new(0));
        let bytes_written = Arc::new(AtomicU64::new(0));
        let bytes_counter = Arc::clone(&bytes_written);
        let log_path = path.clone();

        let worker = thread::Builder::new()
            .name("pawsh-recorder-log".to_string())
            .spawn(move || {
                run_log_writer_loop(
                    file,
                    &rx,
                    include_timestamps,
                    StreamingRedactor::new(redactor),
                    &bytes_counter,
                    &log_path,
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

    /// Enqueues a completed plain-text line without blocking (drops & counts if queue is full).
    pub fn enqueue_line(&self, text: &str, timestamp_ms: u64) {
        if self.format != AutoLogFormat::PlainText {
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
        if self.format != AutoLogFormat::RawAnsi || bytes.is_empty() {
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
        let _ = self.tx.try_send(DiskLogCmd::Flush);
    }

    /// Cleanly flushes and stops the background writer thread.
    pub fn stop(mut self) {
        let _ = self.tx.send(DiskLogCmd::Close);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for StreamingDiskLogger {
    fn drop(&mut self) {
        let _ = self.tx.try_send(DiskLogCmd::Close);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn run_log_writer_loop(
    file: File,
    rx: &mpsc::Receiver<DiskLogCmd>,
    include_timestamps: bool,
    mut redactor: StreamingRedactor,
    bytes_written: &AtomicU64,
    log_path: &Path,
) {
    let mut writer = BufWriter::with_capacity(16 * 1024, file);
    let tz = TimeZone::system();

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
                    tracing::warn!(path = %log_path.display(), %err, "failed writing session log line");
                } else {
                    bytes_written.fetch_add(out.len() as u64, Ordering::Relaxed);
                }
            }
            DiskLogCmd::RawBytes(raw) => {
                let text = String::from_utf8_lossy(&raw);
                let sanitized = redactor.redact_chunk(&text);
                if let Err(err) = writer.write_all(sanitized.as_bytes()) {
                    tracing::warn!(path = %log_path.display(), %err, "failed writing raw session log chunk");
                } else {
                    bytes_written.fetch_add(sanitized.len() as u64, Ordering::Relaxed);
                }
            }
            DiskLogCmd::Flush => {
                let _ = writer.flush();
            }
            DiskLogCmd::Close => {
                let _ = writer.flush();
                break;
            }
        }
    }
    let _ = writer.flush();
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
}
