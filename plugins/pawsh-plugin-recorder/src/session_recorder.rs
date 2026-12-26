//! Non-blocking per-session asciinema v2 (`.cast`) recorder supporting Start, Pause, Resume,
//! Stop, pause-adjusted monotonic timestamps, resize (`"r"`) records, markers (`"m"`), and
//! streaming secret redaction before disk writes.

use crate::redaction::{SecretRedactor, StreamingRedactor};
use parking_lot::Mutex;
use pawsh_core::{SessionId, TerminalSize, ThemePalette};
use pawsh_term::{
    AsciinemaError, AsciinemaEvent, AsciinemaHeader, AsciinemaTheme, AsciinemaWriter,
};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Bounded channel capacity for non-blocking `.cast` frame writes.
const CAST_CHANNEL_CAPACITY: usize = 2048;

/// Callback invoked once on the background writer thread when a `.cast` write or flush fails.
pub type CastRecorderErrorCallback = Arc<dyn Fn(SessionId, PathBuf, String) + Send + Sync>;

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
    pub io_error: Option<String>,
}

/// Options used to start an [`ActiveCastRecorder`].
pub struct CastRecorderStartOptions<'a> {
    pub session_id: SessionId,
    pub path: PathBuf,
    pub size: TerminalSize,
    pub title: Option<String>,
    pub idle_time_limit: Option<f64>,
    pub palette: Option<&'a ThemePalette>,
    pub record_input: bool,
    pub redactor: SecretRedactor,
    pub on_error: Option<CastRecorderErrorCallback>,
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
    failed: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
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
        Self::start_with_options(CastRecorderStartOptions {
            session_id,
            path,
            size,
            title,
            idle_time_limit,
            palette,
            record_input,
            redactor,
            on_error: None,
        })
    }

    /// Starts a new `.cast` recording using structured [`CastRecorderStartOptions`], including an
    /// optional I/O failure callback invoked once if a disk write or flush fails.
    pub fn start_with_options(opts: CastRecorderStartOptions<'_>) -> Result<Self, AsciinemaError> {
        if let Some(parent) = opts.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let file = File::create(&opts.path)?;
        Self::start_with_writer(opts, BufWriter::with_capacity(16 * 1024, file))
    }

    /// Starts a `.cast` recorder against an arbitrary `Write` sink (used by disk startup and
    /// deterministic write/flush error regression tests).
    pub(crate) fn start_with_writer<W: Write + Send + 'static>(
        opts: CastRecorderStartOptions<'_>,
        sink: W,
    ) -> Result<Self, AsciinemaError> {
        let mut header = AsciinemaHeader::new(opts.size.cols.max(2), opts.size.rows.max(1));
        header.timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        header.title = opts.title;
        header.idle_time_limit = opts.idle_time_limit;
        header.theme = opts.palette.map(AsciinemaTheme::from_palette);

        let writer = AsciinemaWriter::create(sink, header)?;

        let (tx, rx) = mpsc::sync_channel::<CastCmd>(CAST_CHANNEL_CAPACITY);
        let event_count = Arc::new(AtomicU64::new(0));
        let dropped = Arc::new(AtomicU64::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let last_error = Arc::new(Mutex::new(None));
        let ev_counter = Arc::clone(&event_count);
        let failed_worker = Arc::clone(&failed);
        let error_worker = Arc::clone(&last_error);
        let session_id = opts.session_id;
        let path = opts.path;
        let cast_path = path.clone();
        let on_error = opts.on_error;

        let worker = thread::Builder::new()
            .name("pawsh-recorder-cast".to_string())
            .spawn(move || {
                run_cast_writer_loop(
                    writer,
                    &rx,
                    StreamingRedactor::new(opts.redactor),
                    CastWriterContext {
                        session_id,
                        event_count: &ev_counter,
                        failed: &failed_worker,
                        last_error: &error_worker,
                        cast_path: &cast_path,
                        on_error: on_error.as_ref(),
                    },
                );
            })
            .map_err(AsciinemaError::Io)?;

        Ok(Self {
            session_id,
            path,
            started_at: Instant::now(),
            paused_at: None,
            paused_total: Duration::ZERO,
            record_input: opts.record_input,
            tx,
            event_count,
            dropped,
            failed,
            last_error,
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

    #[inline]
    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }

    /// Non-blocking enqueue of terminal output bytes (`"o"` event).
    pub fn record_output(&self, bytes: &[u8]) {
        if self.is_paused() || self.has_failed() || bytes.is_empty() {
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
        if self.is_paused() || self.has_failed() || !self.record_input || bytes.is_empty() {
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
        if self.is_paused() || self.has_failed() {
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
        if self.is_paused() || self.has_failed() {
            return;
        }
        let time = self.elapsed_secs();
        self.try_enqueue(CastCmd::Marker {
            time,
            label: label.into(),
        });
    }

    fn try_enqueue(&self, cmd: CastCmd) {
        if self.has_failed() {
            return;
        }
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
        self.stop_inner(true);
        CompletedRecording {
            session_id: self.session_id,
            path: self.path.clone(),
            event_count: self.event_count.load(Ordering::Relaxed),
            duration_secs,
            dropped_events: self.dropped.load(Ordering::Relaxed),
            io_error: self.last_error.lock().clone(),
        }
    }

    fn stop_inner(&mut self, blocking_send: bool) {
        if blocking_send {
            let _ = self.tx.send(CastCmd::Finish);
        } else {
            let _ = self.tx.try_send(CastCmd::Finish);
        }
        if let Some(handle) = self.worker.take()
            && handle.thread().id() != thread::current().id()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for ActiveCastRecorder {
    fn drop(&mut self) {
        self.stop_inner(false);
    }
}

#[derive(Clone, Copy)]
struct CastWriterContext<'a> {
    session_id: SessionId,
    event_count: &'a AtomicU64,
    failed: &'a AtomicBool,
    last_error: &'a Mutex<Option<String>>,
    cast_path: &'a Path,
    on_error: Option<&'a CastRecorderErrorCallback>,
}

impl CastWriterContext<'_> {
    fn record_failure(&self, action: &str, err: &AsciinemaError) {
        let msg = format!("{action} failed: {err}");
        tracing::error!(
            session_id = %self.session_id,
            path = %self.cast_path.display(),
            error = %msg,
            "asciinema cast recorder I/O failure; stopping recording cleanly"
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
            cb(self.session_id, self.cast_path.to_path_buf(), msg);
        }
    }
}

fn run_cast_writer_loop<W: Write>(
    mut writer: AsciinemaWriter<W>,
    rx: &mpsc::Receiver<CastCmd>,
    mut redactor: StreamingRedactor,
    ctx: CastWriterContext<'_>,
) {
    let mut had_error = false;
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
                if let Err(err) = writer.flush() {
                    ctx.record_failure("flush asciinema recording", &err);
                    had_error = true;
                }
                break;
            }
        };
        match res {
            Ok(_) => {
                ctx.event_count
                    .store(writer.event_count(), Ordering::Relaxed);
            }
            Err(err) => {
                ctx.record_failure("write asciinema event", &err);
                had_error = true;
                break;
            }
        }
    }
    if !had_error && let Err(err) = writer.flush() {
        ctx.record_failure("final flush asciinema recording", &err);
    }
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
        assert!(done.io_error.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    struct FailingCastSink {
        /// Allow header writes (`2` calls: header JSON + newline) + N event writes before failing.
        fail_write_after: Option<u64>,
        fail_flush: bool,
        writes_seen: Arc<AtomicU64>,
        flushes_seen: Arc<AtomicU64>,
    }

    impl Write for FailingCastSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let n = self.writes_seen.fetch_add(1, Ordering::SeqCst);
            if let Some(limit) = self.fail_write_after
                && n >= limit
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::StorageFull,
                    "simulated cast disk full",
                ));
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.flushes_seen.fetch_add(1, Ordering::SeqCst);
            if self.fail_flush {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "simulated cast flush failure",
                ));
            }
            Ok(())
        }
    }

    #[test]
    fn cast_recorder_stops_cleanly_and_surfaces_write_error_without_looping() {
        let writes_seen = Arc::new(AtomicU64::new(0));
        let flushes_seen = Arc::new(AtomicU64::new(0));
        let reported: Arc<Mutex<Vec<(SessionId, PathBuf, String)>>> =
            Arc::new(Mutex::new(Vec::new()));
        let reported_cb = Arc::clone(&reported);
        let sid = SessionId::new();

        // Header does 2 write_all calls (line + "\n"); fail on the first event write (index 2).
        let sink = FailingCastSink {
            fail_write_after: Some(2),
            fail_flush: false,
            writes_seen: Arc::clone(&writes_seen),
            flushes_seen: Arc::clone(&flushes_seen),
        };
        let rec = ActiveCastRecorder::start_with_writer(
            CastRecorderStartOptions {
                session_id: sid,
                path: PathBuf::from("/tmp/fail.cast"),
                size: TerminalSize::new(80, 24),
                title: None,
                idle_time_limit: None,
                palette: None,
                record_input: false,
                redactor: SecretRedactor::new(false, &[]),
                on_error: Some(Arc::new(move |s, p, msg| {
                    reported_cb.lock().push((s, p, msg));
                })),
            },
            sink,
        )
        .expect("start cast recorder with failing sink");

        rec.record_output(b"first event fails\r\n");
        rec.record_output(b"second event must not loop\r\n");

        for _ in 0..50 {
            if rec.has_failed() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(rec.has_failed());
        assert!(
            rec.last_error()
                .as_deref()
                .is_some_and(|e| e.contains("simulated cast disk full"))
        );

        let completed = rec.stop();
        assert!(
            completed
                .io_error
                .as_deref()
                .is_some_and(|e| e.contains("simulated cast disk full"))
        );
        let errs = reported.lock();
        assert_eq!(errs.len(), 1, "cast write error callback must fire once");
        assert_eq!(errs[0].0, sid);
        assert_eq!(writes_seen.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn cast_recorder_surfaces_flush_error_on_finish() {
        let writes_seen = Arc::new(AtomicU64::new(0));
        let flushes_seen = Arc::new(AtomicU64::new(0));
        let reported: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let reported_cb = Arc::clone(&reported);
        let sid = SessionId::new();

        let sink = FailingCastSink {
            fail_write_after: None,
            fail_flush: true,
            writes_seen: Arc::clone(&writes_seen),
            flushes_seen: Arc::clone(&flushes_seen),
        };
        let rec = ActiveCastRecorder::start_with_writer(
            CastRecorderStartOptions {
                session_id: sid,
                path: PathBuf::from("/tmp/flush-fail.cast"),
                size: TerminalSize::new(80, 24),
                title: None,
                idle_time_limit: None,
                palette: None,
                record_input: false,
                redactor: SecretRedactor::new(false, &[]),
                on_error: Some(Arc::new(move |_s, _p, msg| {
                    reported_cb.lock().push(msg);
                })),
            },
            sink,
        )
        .expect("start flush-failing cast recorder");

        rec.record_output(b"hello before flush error\r\n");
        let completed = rec.stop();
        assert_eq!(completed.event_count, 1);
        assert!(
            completed
                .io_error
                .as_deref()
                .is_some_and(|e| e.contains("simulated cast flush failure"))
        );
        assert_eq!(reported.lock().len(), 1);
        assert_eq!(flushes_seen.load(Ordering::SeqCst), 1);
    }
}
