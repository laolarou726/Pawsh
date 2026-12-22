//! Non-blocking per-session asciinema v2 (`.cast`) recorder supporting Start, Pause, Resume,
//! Stop, pause-adjusted monotonic timestamps, resize (`"r"`) records, markers (`"m"`), and
//! streaming secret redaction before disk writes.

use crate::redaction::{SecretRedactor, StreamingRedactor};
use pawsh_core::{SessionId, TerminalSize, ThemePalette};
use pawsh_term::{
    AsciinemaError, AsciinemaEvent, AsciinemaHeader, AsciinemaTheme, AsciinemaWriter,
};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Bounded channel capacity for non-blocking `.cast` frame writes.
const CAST_CHANNEL_CAPACITY: usize = 2048;

/// Lifecycle phase of an active `.cast` session recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingPhase {
    Recording,
    Paused,
}

/// Summary returned when an active `.cast` recording is stopped and flushed to disk.
#[derive(Clone, Debug, PartialEq)]
pub struct CompletedRecording {
    pub session_id: SessionId,
    pub path: PathBuf,
    pub event_count: u64,
    pub duration_secs: f64,
    pub dropped_events: u64,
}

enum CastCmd {
    Output { time: f64, bytes: Vec<u8> },
    Input { time: f64, bytes: Vec<u8> },
    Resize { time: f64, cols: u16, rows: u16 },
    Marker { time: f64, label: String },
    Finish,
}

/// Non-blocking streaming asciinema v2 (`.cast`) recorder for a single terminal session.
pub struct ActiveCastRecorder {
    session_id: SessionId,
    path: PathBuf,
    started_at: Instant,
    paused_at: Option<Instant>,
    paused_total: Duration,
    record_input: bool,
    tx: SyncSender<CastCmd>,
    event_count: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
    worker: Option<JoinHandle<()>>,
}

impl ActiveCastRecorder {
    /// Starts a new `.cast` recording at `path` with the given initial grid dimensions and metadata.
    #[allow(
        clippy::too_many_arguments,
        reason = "cast recorder startup requires session id, path, terminal size, optional metadata, palette, input flag, and redactor"
    )]
    pub fn start(
        session_id: SessionId,
        path: PathBuf,
        size: TerminalSize,
        title: Option<String>,
        idle_time_limit: Option<f64>,
        palette: Option<&ThemePalette>,
        record_input: bool,
        redactor: SecretRedactor,
    ) -> Result<Self, AsciinemaError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let file = File::create(&path)?;
        let mut header = AsciinemaHeader::new(size.cols.max(2), size.rows.max(1));
        header.timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        header.title = title;
        header.idle_time_limit = idle_time_limit;
        header.theme = palette.map(AsciinemaTheme::from_palette);

        let writer = AsciinemaWriter::create(BufWriter::with_capacity(16 * 1024, file), header)?;

        let (tx, rx) = mpsc::sync_channel::<CastCmd>(CAST_CHANNEL_CAPACITY);
        let event_count = Arc::new(AtomicU64::new(0));
        let dropped = Arc::new(AtomicU64::new(0));
        let ev_counter = Arc::clone(&event_count);
        let cast_path = path.clone();

        let worker = thread::Builder::new()
            .name("pawsh-recorder-cast".to_string())
            .spawn(move || {
                run_cast_writer_loop(
                    writer,
                    &rx,
                    StreamingRedactor::new(redactor),
                    &ev_counter,
                    &cast_path,
                );
            })
            .map_err(AsciinemaError::Io)?;

        Ok(Self {
            session_id,
            path,
            started_at: Instant::now(),
            paused_at: None,
            paused_total: Duration::ZERO,
            record_input,
            tx,
            event_count,
            dropped,
            worker: Some(worker),
        })
    }

    #[inline]
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }

    #[inline]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[inline]
    pub fn phase(&self) -> RecordingPhase {
        if self.paused_at.is_some() {
            RecordingPhase::Paused
        } else {
            RecordingPhase::Recording
        }
    }

    #[inline]
    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    /// Active (non-paused) elapsed recording duration in seconds.
    pub fn elapsed_secs(&self) -> f64 {
        let now = self.paused_at.unwrap_or_else(Instant::now);
        let raw = now.saturating_duration_since(self.started_at);
        raw.saturating_sub(self.paused_total).as_secs_f64()
    }

    /// Pauses recording; subsequent output chunks are ignored and paused time is excluded
    /// from the `.cast` timeline.
    pub fn pause(&mut self) -> bool {
        if self.paused_at.is_some() {
            return false;
        }
        self.paused_at = Some(Instant::now());
        true
    }

    /// Resumes a paused recording without introducing a dead-air jump in timestamps.
    pub fn resume(&mut self) -> bool {
        let Some(since) = self.paused_at.take() else {
            return false;
        };
        self.paused_total = self
            .paused_total
            .saturating_add(Instant::now().saturating_duration_since(since));
        true
    }

    #[inline]
    pub fn event_count(&self) -> u64 {
        self.event_count.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn dropped_count(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Non-blocking enqueue of terminal output bytes (`"o"` event).
    pub fn record_output(&self, bytes: &[u8]) {
        if self.is_paused() || bytes.is_empty() {
            return;
        }
        let time = self.elapsed_secs();
        self.try_enqueue(CastCmd::Output {
            time,
            bytes: bytes.to_vec(),
        });
    }

    /// Non-blocking enqueue of user input bytes (`"i"` event, only when `record_input == true`).
    pub fn record_input(&self, bytes: &[u8]) {
        if self.is_paused() || !self.record_input || bytes.is_empty() {
            return;
        }
        let time = self.elapsed_secs();
        self.try_enqueue(CastCmd::Input {
            time,
            bytes: bytes.to_vec(),
        });
    }

    /// Non-blocking enqueue of terminal resize (`"r"` event).
    pub fn record_resize(&self, size: TerminalSize) {
        if self.is_paused() {
            return;
        }
        let time = self.elapsed_secs();
        self.try_enqueue(CastCmd::Resize {
            time,
            cols: size.cols.max(2),
            rows: size.rows.max(1),
        });
    }

    /// Non-blocking enqueue of a named timeline marker (`"m"` event).
    pub fn record_marker(&self, label: impl Into<String>) {
        if self.is_paused() {
            return;
        }
        let time = self.elapsed_secs();
        self.try_enqueue(CastCmd::Marker {
            time,
            label: label.into(),
        });
    }

    fn try_enqueue(&self, cmd: CastCmd) {
        match self.tx.try_send(cmd) {
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// Stops recording, flushes all queued frames to disk, and returns completion metadata.
    pub fn stop(mut self) -> CompletedRecording {
        let duration_secs = self.elapsed_secs();
        let _ = self.tx.send(CastCmd::Finish);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        CompletedRecording {
            session_id: self.session_id,
            path: self.path.clone(),
            event_count: self.event_count.load(Ordering::Relaxed),
            duration_secs,
            dropped_events: self.dropped.load(Ordering::Relaxed),
        }
    }
}

impl Drop for ActiveCastRecorder {
    fn drop(&mut self) {
        let _ = self.tx.try_send(CastCmd::Finish);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn run_cast_writer_loop(
    mut writer: AsciinemaWriter<BufWriter<File>>,
    rx: &mpsc::Receiver<CastCmd>,
    mut redactor: StreamingRedactor,
    event_count: &AtomicU64,
    cast_path: &Path,
) {
    while let Ok(cmd) = rx.recv() {
        let res = match cmd {
            CastCmd::Output { time, bytes } => {
                let raw = String::from_utf8_lossy(&bytes);
                let scrubbed = redactor.redact_chunk(&raw);
                writer.write_event(&AsciinemaEvent::output(time, scrubbed))
            }
            CastCmd::Input { time, bytes } => {
                let raw = String::from_utf8_lossy(&bytes);
                let scrubbed = redactor.redact_chunk(&raw);
                writer.write_event(&AsciinemaEvent::input(time, scrubbed))
            }
            CastCmd::Resize { time, cols, rows } => writer.write_resize(time, cols, rows),
            CastCmd::Marker { time, label } => writer.write_marker(time, &label),
            CastCmd::Finish => {
                let _ = writer.flush();
                break;
            }
        };
        match res {
            Ok(_) => {
                event_count.store(writer.event_count(), Ordering::Relaxed);
            }
            Err(err) => {
                tracing::warn!(path = %cast_path.display(), %err, "failed writing asciinema event");
            }
        }
    }
    let _ = writer.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_term::{AsciinemaEventKind, decode_cast};

    #[test]
    fn cast_recorder_records_pauses_resizes_redacts_and_decodes_cleanly() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("pawsh-cast-rec-{}-{nanos}", std::process::id()));
        let path = dir.join("session.cast");

        let sid = SessionId::new();
        let mut rec = ActiveCastRecorder::start(
            sid,
            path.clone(),
            TerminalSize::new(100, 30),
            Some("Deploy Session".to_string()),
            Some(2.0),
            Some(&ThemePalette::core_default()),
            false,
            SecretRedactor::builtin_only(),
        )
        .expect("start cast recorder");

        rec.record_output(b"$ echo hello\r\n");
        rec.record_output(b"AWS=AKIAIOSFODNN7EXAMPLE\r\n");
        rec.record_input(b"ignored-when-record-input-false");
        assert!(rec.pause());
        assert_eq!(rec.phase(), RecordingPhase::Paused);
        rec.record_output(b"MUST_NOT_BE_RECORDED_WHILE_PAUSED\r\n");
        assert!(rec.resume());
        assert_eq!(rec.phase(), RecordingPhase::Recording);
        rec.record_resize(TerminalSize::new(120, 40));
        rec.record_marker("post-deploy");
        rec.record_output(b"done\r\n");

        let done = rec.stop();
        assert_eq!(done.session_id, sid);
        assert_eq!(done.event_count, 5);
        assert_eq!(done.dropped_events, 0);

        let raw = fs::read_to_string(&path).expect("read cast");
        assert!(!raw.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!raw.contains("MUST_NOT_BE_RECORDED_WHILE_PAUSED"));
        assert!(!raw.contains("ignored-when-record-input-false"));

        let decoded = decode_cast(&raw).expect("decode cast");
        assert_eq!(decoded.header.width, 100);
        assert_eq!(decoded.header.height, 30);
        assert_eq!(decoded.header.title.as_deref(), Some("Deploy Session"));
        assert_eq!(decoded.events.len(), 5);
        assert_eq!(decoded.events[0].kind, AsciinemaEventKind::Output);
        assert!(decoded.events[1].data.contains("[REDACTED_AWS_KEY]"));
        assert_eq!(decoded.events[2].kind, AsciinemaEventKind::Resize);
        assert_eq!(decoded.events[2].data, "120x40");
        assert_eq!(decoded.events[3].kind, AsciinemaEventKind::Marker);
        assert_eq!(decoded.events[3].data, "post-deploy");
        assert_eq!(decoded.events[4].data, "done\r\n");

        let _ = fs::remove_dir_all(&dir);
    }
}
