//! GPUI-free background [`SessionWorkerHandle`] driving VTE parsing, bounded backpressure,
//! adaptive burst coalescing, cooperative UI lock yields, lock-free `ArcSwap` snapshot
//! publication, atomic mode mirroring, and frame-paced visibility-gated UI wakeups.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use bytes::Bytes;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    ConnectionState, SessionControlEvent, SessionId, SessionTransport, TerminalInputEvent,
    TerminalModeFlags, TerminalSize, TerminalSnapshot, TransportControl, TransportError,
};
use tokio::sync::{mpsc, watch};

use crate::engine::{DEFAULT_SCROLLBACK_LINES, TerminalEngine, encode_input_for_term_mode};

/// Configuration parameters for a background session engine worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerConfig {
    pub scrollback_lines: usize,
    pub initial_size: TerminalSize,
    pub max_burst_bytes: usize,
    pub max_coalesce_us: u64,
    pub yield_slice_bytes: usize,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            initial_size: TerminalSize::new(80, 24),
            max_burst_bytes: 256 * 1024,
            max_coalesce_us: 1_500,
            yield_slice_bytes: 32 * 1024,
        }
    }
}

enum TransportCommand {
    Write(Vec<u8>),
    Resize(TerminalSize),
}

struct WorkerShared {
    session_id: SessionId,
    engine: Mutex<TerminalEngine>,
    latest_snapshot: ArcSwap<TerminalSnapshot>,
    mode_flags: AtomicU32,
    raw_term_mode: AtomicU32,
    dirty_gate: AtomicBool,
    is_visible: AtomicBool,
    last_notified_gen: AtomicU64,
    ui_waiting: AtomicUsize,
    closed: AtomicBool,
    close_tx: watch::Sender<bool>,
    active_hooks: Arc<AtomicU64>,
    on_frame_dirty: Arc<dyn Fn() + Send + Sync>,
    transport: RwLock<Option<Arc<dyn SessionTransport>>>,
    cmd_tx: mpsc::UnboundedSender<TransportCommand>,

    // Lock-free telemetry counters (for stress tests & diagnostics)
    total_bytes_parsed: AtomicU64,
    peak_channel_len: AtomicUsize,
    peak_queued_bytes: AtomicUsize,
    dirty_notifications: AtomicU64,
}

impl WorkerShared {
    #[inline]
    fn sync_mode_atomics(&self, engine: &TerminalEngine) {
        self.mode_flags
            .store(engine.mode_flags().bits(), Ordering::Release);
        self.raw_term_mode
            .store(engine.raw_term_mode_bits(), Ordering::Release);
    }

    #[inline]
    fn publish_and_maybe_notify(&self, snap: Arc<TerminalSnapshot>) {
        let snap_gen = snap.generation;
        self.latest_snapshot.store(snap);
        if self.is_visible.load(Ordering::Acquire) && !self.dirty_gate.swap(true, Ordering::AcqRel) {
            self.last_notified_gen.store(snap_gen, Ordering::Release);
            self.dirty_notifications.fetch_add(1, Ordering::Relaxed);
            (self.on_frame_dirty)();
        }
    }
}

struct UiWaitGuard<'a>(&'a AtomicUsize);

impl<'a> UiWaitGuard<'a> {
    #[inline]
    fn enter(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self(counter)
    }
}

impl Drop for UiWaitGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Thread-safe, GPUI-free handle to an off-thread terminal session worker.
///
/// Consumes any [`SessionTransport`] (core local PTY or plugin transport such as SSH)
/// on a background Tokio task and publishes damage-tracked snapshots lock-free via `ArcSwap`.
#[derive(Clone)]
pub struct SessionWorkerHandle {
    shared: Arc<WorkerShared>,
}

impl SessionWorkerHandle {
    /// Spawns a new background session worker owning `transport` and a [`TerminalEngine`].
    pub fn spawn(
        runtime: &tokio::runtime::Handle,
        session_id: SessionId,
        mut transport: Box<dyn SessionTransport>,
        config: WorkerConfig,
        active_hooks: Arc<AtomicU64>,
        on_frame_dirty: Arc<dyn Fn() + Send + Sync>,
        control_tx: mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    ) -> Self {
        let mut engine = TerminalEngine::new(config.initial_size, config.scrollback_lines);
        let initial_snap = engine.sync_snapshot();
        let initial_mode_bits = engine.mode_flags().bits();
        let initial_raw_mode = engine.raw_term_mode_bits();

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (close_tx, close_rx) = watch::channel(false);

        let shared = Arc::new(WorkerShared {
            session_id,
            engine: Mutex::new(engine),
            latest_snapshot: ArcSwap::new(initial_snap),
            mode_flags: AtomicU32::new(initial_mode_bits),
            raw_term_mode: AtomicU32::new(initial_raw_mode),
            dirty_gate: AtomicBool::new(false),
            is_visible: AtomicBool::new(true),
            last_notified_gen: AtomicU64::new(0),
            ui_waiting: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
            close_tx,
            active_hooks,
            on_frame_dirty,
            transport: RwLock::new(None),
            cmd_tx,
            total_bytes_parsed: AtomicU64::new(0),
            peak_channel_len: AtomicUsize::new(0),
            peak_queued_bytes: AtomicUsize::new(0),
            dirty_notifications: AtomicU64::new(0),
        });

        let worker_shared = Arc::clone(&shared);
        let worker_rt = runtime.clone();
        runtime.spawn(async move {
            let streams = match transport.start(config.initial_size).await {
                Ok(s) => s,
                Err(err) => {
                    let msg = err.to_string();
                    worker_shared.closed.store(true, Ordering::Release);
                    let _ = control_tx.send((session_id, SessionControlEvent::Error(msg.clone())));
                    let _ = control_tx.send((
                        session_id,
                        SessionControlEvent::StateChanged(ConnectionState::Failed { error: msg }),
                    ));
                    return;
                }
            };

            let transport_arc: Arc<dyn SessionTransport> = Arc::from(transport);
            *worker_shared.transport.write() = Some(Arc::clone(&transport_arc));

            // If `close()` was requested before `start()` finished, tear down immediately.
            if worker_shared.closed.load(Ordering::Acquire) {
                let _ = transport_arc.close().await;
                return;
            }

            // Spawn an independent FIFO command pump for writes & resizes so interactive input
            // is NEVER delayed behind VTE parsing bursts.
            let io_transport = Arc::clone(&transport_arc);
            let io_shared = Arc::clone(&worker_shared);
            let io_task = worker_rt.spawn(async move {
                run_transport_io_pump(io_transport, cmd_rx, io_shared).await;
            });

            run_engine_worker_loop(worker_shared, streams, config, control_tx, close_rx).await;

            io_task.abort();
            let _ = transport_arc.close().await;
        });

        Self { shared }
    }

    /// Returns the owning session identifier.
    #[inline]
    pub fn session_id(&self) -> SessionId {
        self.shared.session_id
    }

    /// Lock-free read of the latest published terminal snapshot (`ArcSwap::load_full`).
    #[inline]
    pub fn latest_snapshot(&self) -> Arc<TerminalSnapshot> {
        self.shared.latest_snapshot.load_full()
    }

    /// Lock-free read of the mirrored DEC/xterm terminal mode flags (`AtomicU32`).
    #[inline]
    pub fn mode_flags(&self) -> TerminalModeFlags {
        TerminalModeFlags::from_bits_truncate(self.shared.mode_flags.load(Ordering::Acquire))
    }

    /// Lock-free input encoding using the atomically mirrored raw `TermMode` bits.
    #[inline]
    pub fn encode_input(&self, event: &TerminalInputEvent) -> Vec<u8> {
        let raw_bits = self.shared.raw_term_mode.load(Ordering::Acquire);
        let mode = TerminalEngine::term_mode_from_bits(raw_bits);
        encode_input_for_term_mode(event, mode)
    }

    /// Atomically clears the frame-paced dirty gate and returns whether new content was pending.
    #[inline]
    pub fn take_dirty(&self) -> bool {
        self.shared.dirty_gate.swap(false, Ordering::AcqRel)
    }

    /// Returns whether this pane is currently marked visible.
    #[inline]
    pub fn is_visible(&self) -> bool {
        self.shared.is_visible.load(Ordering::Acquire)
    }

    /// Updates pane visibility. Background/hidden tabs suppress UI wakeups completely;
    /// re-showing a tab immediately catches up if newer snapshots arrived while hidden.
    pub fn set_visible(&self, visible: bool) {
        let prev = self.shared.is_visible.swap(visible, Ordering::AcqRel);
        if visible && !prev {
            let latest_gen = self.shared.latest_snapshot.load().generation;
            let notified_gen = self.shared.last_notified_gen.load(Ordering::Acquire);
            if latest_gen != notified_gen && !self.shared.dirty_gate.swap(true, Ordering::AcqRel) {
                self.shared
                    .last_notified_gen
                    .store(latest_gen, Ordering::Release);
                self.shared
                    .dirty_notifications
                    .fetch_add(1, Ordering::Relaxed);
                (self.shared.on_frame_dirty)();
            }
        }
    }

    /// Acquires exclusive access to the [`TerminalEngine`] with cooperative UI priority
    /// (`ui_waiting` signals the background VTE loop to yield after `<= 32 KiB`).
    ///
    /// Automatically refreshes atomic mode mirrors and republishes a new `Arc<TerminalSnapshot>`
    /// whenever the closure mutates engine state (e.g., scroll, selection, clear, reset).
    pub fn with_engine<R>(&self, f: impl FnOnce(&mut TerminalEngine) -> R) -> R {
        let _wait_guard = UiWaitGuard::enter(&self.shared.ui_waiting);
        let mut engine = self.shared.engine.lock();
        let before_gen = engine.generation();
        let out = f(&mut engine);
        self.shared.sync_mode_atomics(&engine);
        let new_snap = if engine.generation() != before_gen {
            Some(engine.sync_snapshot())
        } else {
            None
        };
        drop(engine);

        if let Some(snap) = new_snap {
            self.shared.publish_and_maybe_notify(snap);
        }
        out
    }

    /// Enqueues raw wire bytes to the underlying transport in strict FIFO order.
    #[inline]
    pub fn write_bytes(&self, data: Vec<u8>) {
        if data.is_empty() || self.shared.closed.load(Ordering::Acquire) {
            return;
        }
        let _ = self.shared.cmd_tx.send(TransportCommand::Write(data));
    }

    /// Resizes the local [`TerminalEngine`], publishes the resized snapshot immediately,
    /// and forwards the resize asynchronously to the transport (`SIGWINCH` / SSH `window_change`).
    pub fn resize(&self, size: TerminalSize) {
        if self.shared.closed.load(Ordering::Acquire) {
            return;
        }
        let changed = self.with_engine(|engine| {
            let prev = engine.size();
            if prev == size {
                return false;
            }
            engine.resize(size);
            true
        });
        if changed {
            let _ = self.shared.cmd_tx.send(TransportCommand::Resize(size));
        }
    }

    /// Delivers a plugin-defined [`TransportControl`] command directly to the active transport.
    pub fn send_control(&self, control: TransportControl) -> Result<(), TransportError> {
        let guard = self.shared.transport.read();
        let Some(transport) = guard.as_ref() else {
            return Err(TransportError::Closed);
        };
        transport.send_control(control)
    }

    /// Signals graceful shutdown of the background worker and closes the underlying transport.
    pub fn close(&self) {
        if self.shared.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        // Level-triggered watch signal guarantees `run_engine_worker_loop` wakes immediately,
        // drops `streams.output_rx` (unblocking any bounded PTY reader), aborts `io_task`,
        // and runs `transport.close().await` in strict deadlock-free order.
        let _ = self.shared.close_tx.send(true);
    }

    /// Returns `true` if the worker has been closed or the session terminated.
    #[inline]
    pub fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire)
    }

    /// Returns the shared lock-free active plugin hook mask passed at spawn time.
    #[inline]
    pub fn active_hooks_bits(&self) -> u64 {
        self.shared.active_hooks.load(Ordering::Relaxed)
    }

    /// Total output bytes parsed into the [`TerminalEngine`] by this worker.
    #[inline]
    pub fn total_bytes_parsed(&self) -> u64 {
        self.shared.total_bytes_parsed.load(Ordering::Relaxed)
    }

    /// Peak observed bounded output channel queue length (in chunks).
    #[inline]
    pub fn peak_channel_len(&self) -> usize {
        self.shared.peak_channel_len.load(Ordering::Relaxed)
    }

    /// Peak observed queued bytes across the bounded channel + active burst buffer.
    #[inline]
    pub fn peak_queued_bytes(&self) -> usize {
        self.shared.peak_queued_bytes.load(Ordering::Relaxed)
    }

    /// Total number of `on_frame_dirty` notifications fired (gated by `dirty_gate` + visibility).
    #[inline]
    pub fn dirty_notifications(&self) -> u64 {
        self.shared.dirty_notifications.load(Ordering::Relaxed)
    }
}

async fn run_transport_io_pump(
    transport: Arc<dyn SessionTransport>,
    mut cmd_rx: mpsc::UnboundedReceiver<TransportCommand>,
    shared: Arc<WorkerShared>,
) {
    let mut write_buf: Vec<u8> = Vec::with_capacity(1024);

    while let Some(cmd) = cmd_rx.recv().await {
        if shared.closed.load(Ordering::Acquire) {
            break;
        }
        match cmd {
            TransportCommand::Write(first) => {
                write_buf.clear();
                write_buf.extend_from_slice(&first);
                let mut pending_resize: Option<TerminalSize> = None;

                // Coalesce immediately queued consecutive writes while preserving resize order.
                while write_buf.len() < 64 * 1024 {
                    match cmd_rx.try_recv() {
                        Ok(TransportCommand::Write(more)) => write_buf.extend_from_slice(&more),
                        Ok(TransportCommand::Resize(sz)) => {
                            pending_resize = Some(sz);
                            break;
                        }
                        Err(_) => break,
                    }
                }

                if transport.write(&write_buf).await.is_err() {
                    break;
                }
                if let Some(sz) = pending_resize {
                    let _ = transport.resize(sz).await;
                }
            }
            TransportCommand::Resize(mut latest) => {
                // Coalesce rapid back-to-back resize requests to the most recent size.
                let mut pending_write: Option<Vec<u8>> = None;
                while let Ok(next) = cmd_rx.try_recv() {
                    match next {
                        TransportCommand::Resize(sz) => latest = sz,
                        TransportCommand::Write(bytes) => {
                            pending_write = Some(bytes);
                            break;
                        }
                    }
                }
                let _ = transport.resize(latest).await;
                if let Some(bytes) = pending_write
                    && transport.write(&bytes).await.is_err()
                {
                    break;
                }
            }
        }
    }
}

async fn run_engine_worker_loop(
    shared: Arc<WorkerShared>,
    mut streams: pawsh_core::TransportStreams,
    config: WorkerConfig,
    control_tx: mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    mut close_rx: watch::Receiver<bool>,
) {
    let session_id = shared.session_id;
    let max_burst = config.max_burst_bytes.max(4 * 1024);
    let yield_slice = config.yield_slice_bytes.max(1024);
    let coalesce_dur = Duration::from_micros(config.max_coalesce_us);

    let mut burst: Vec<Bytes> = Vec::with_capacity(64);
    let mut deferred_exit: Vec<SessionControlEvent> = Vec::new();
    let mut output_closed = false;
    let mut control_closed = false;

    loop {
        if shared.closed.load(Ordering::Acquire) || *close_rx.borrow() {
            break;
        }
        if output_closed && control_closed {
            break;
        }

        tokio::select! {
            biased;

            _ = close_rx.changed() => {
                if *close_rx.borrow() {
                    break;
                }
            }

            maybe_ctrl = streams.control_rx.recv(), if !control_closed => {
                match maybe_ctrl {
                    Some(ev) => {
                        match &ev {
                            SessionControlEvent::Exited { .. }
                            | SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. }) => {
                                if output_closed {
                                    let _ = control_tx.send((session_id, ev));
                                } else {
                                    // Defer terminal exit/disconnect until all buffered output_rx chunks
                                    // are drained and parsed so final output markers are never lost.
                                    deferred_exit.push(ev);
                                }
                            }
                            _ => {
                                let _ = control_tx.send((session_id, ev));
                            }
                        }
                    }
                    None => {
                        control_closed = true;
                        if output_closed {
                            break;
                        }
                    }
                }
            }

            maybe_chunk = streams.output_rx.recv(), if !output_closed => {
                let Some(first) = maybe_chunk else {
                    output_closed = true;
                    // Flush any deferred Exited / Disconnected events now that output EOF arrived.
                    for ev in deferred_exit.drain(..) {
                        let _ = control_tx.send((session_id, ev));
                    }
                    if control_closed {
                        break;
                    }
                    continue;
                };

                // Record channel backlog telemetry right before draining the burst.
                let queued_chunks = streams.output_rx.len() + 1;
                shared.peak_channel_len.fetch_max(queued_chunks, Ordering::Relaxed);

                burst.clear();
                let mut burst_bytes = first.len();
                burst.push(first);

                // Phase 1: Drain all immediately ready chunks without sleeping (0us interactive latency).
                while burst_bytes < max_burst {
                    match streams.output_rx.try_recv() {
                        Ok(chunk) => {
                            burst_bytes += chunk.len();
                            burst.push(chunk);
                        }
                        Err(_) => break,
                    }
                }

                // Phase 2: Adaptive coalescing — ONLY wait up to `max_coalesce_us` when we are
                // already in a multi-chunk/high-volume stream (never penalizing single-keystroke echoes).
                if (burst.len() >= 2 || burst_bytes >= 4 * 1024)
                    && burst_bytes < max_burst
                    && !coalesce_dur.is_zero()
                {
                    let deadline = Instant::now() + coalesce_dur;
                    while burst_bytes < max_burst {
                        if *close_rx.borrow() {
                            break;
                        }
                        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                            break;
                        };
                        tokio::select! {
                            biased;
                            _ = close_rx.changed() => {
                                break;
                            }
                            res = tokio::time::timeout(remaining, streams.output_rx.recv()) => match res {
                                Ok(Some(chunk)) => {
                                    burst_bytes += chunk.len();
                                    burst.push(chunk);
                                    while burst_bytes < max_burst {
                                        match streams.output_rx.try_recv() {
                                            Ok(more) => {
                                                burst_bytes += more.len();
                                                burst.push(more);
                                            }
                                            Err(_) => break,
                                        }
                                    }
                                }
                                Ok(None) => {
                                    output_closed = true;
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                    }
                }

                // Conservative peak queued bytes estimate: active burst + remaining channel chunks.
                let rem_chunks = streams.output_rx.len();
                let avg_chunk = (burst_bytes / burst.len().max(1)).max(1);
                let queued_bytes_est = burst_bytes.saturating_add(rem_chunks.saturating_mul(avg_chunk));
                shared
                    .peak_queued_bytes
                    .fetch_max(queued_bytes_est, Ordering::Relaxed);

                // Parse the coalesced burst in `<= yield_slice` (32 KiB) locked slices,
                // cooperatively yielding whenever a UI thread sets `ui_waiting > 0`.
                parse_burst_with_cooperative_yield(&shared, &burst, yield_slice).await;
                shared
                    .total_bytes_parsed
                    .fetch_add(burst_bytes as u64, Ordering::Relaxed);

                // Flush engine side-effects and publish a fresh damage-tracked snapshot via ArcSwap.
                let (snap, pty_writes, title_change, bell) = {
                    let mut eng = shared.engine.lock();
                    let pty_writes = eng.take_pty_writes();
                    let title_change = eng.take_title_change();
                    let bell = eng.take_bell();
                    let snap = eng.sync_snapshot();
                    shared.sync_mode_atomics(&eng);
                    (snap, pty_writes, title_change, bell)
                };

                shared.publish_and_maybe_notify(snap);

                for reply in pty_writes {
                    let _ = shared.cmd_tx.send(TransportCommand::Write(reply));
                }
                if let Some(Some(new_title)) = title_change {
                    let _ = control_tx.send((
                        session_id,
                        SessionControlEvent::TitleChanged(new_title),
                    ));
                }
                if bell {
                    let _ = control_tx.send((session_id, SessionControlEvent::Bell));
                }

                if output_closed {
                    for ev in deferred_exit.drain(..) {
                        let _ = control_tx.send((session_id, ev));
                    }
                    if control_closed {
                        break;
                    }
                }
            }
        }
    }

    // Flush any remaining deferred exit signals on shutdown.
    for ev in deferred_exit.drain(..) {
        let _ = control_tx.send((session_id, ev));
    }
    shared.closed.store(true, Ordering::Release);
}

async fn parse_burst_with_cooperative_yield(
    shared: &WorkerShared,
    burst: &[Bytes],
    yield_slice: usize,
) {
    let mut chunk_idx = 0usize;
    let mut offset = 0usize;

    while chunk_idx < burst.len() {
        if shared.ui_waiting.load(Ordering::Acquire) > 0 {
            tokio::task::yield_now().await;
        }

        let mut slice_budget = yield_slice;
        {
            let mut eng = shared.engine.lock();
            while chunk_idx < burst.len() && slice_budget > 0 {
                let chunk = &burst[chunk_idx];
                let remaining = &chunk[offset..];
                if remaining.len() <= slice_budget {
                    eng.process_bytes(remaining);
                    slice_budget -= remaining.len();
                    chunk_idx += 1;
                    offset = 0;
                } else {
                    eng.process_bytes(&remaining[..slice_budget]);
                    offset += slice_budget;
                    slice_budget = 0;
                }
            }
            shared.sync_mode_atomics(&eng);
        }

        if chunk_idx < burst.len() && shared.ui_waiting.load(Ordering::Acquire) > 0 {
            tokio::task::yield_now().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LocalPtyTransport;
    use pawsh_core::LocalShellConfig;

    #[cfg(not(target_os = "windows"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_streams_pty_output_updates_snapshot_and_gates_visibility() {
        let cfg = LocalShellConfig {
            program: Some("/bin/sh".to_string()),
            args: vec![
                "-c".to_string(),
                "printf '\\033]0;worker-title\\007hello_worker\\r\\n'".to_string(),
            ],
            ..Default::default()
        };
        let sid = SessionId::new();
        let transport = Box::new(LocalPtyTransport::new(sid, cfg));
        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel();
        let dirty_count = Arc::new(AtomicUsize::new(0));
        let dirty_cb = {
            let c = Arc::clone(&dirty_count);
            Arc::new(move || {
                c.fetch_add(1, Ordering::AcqRel);
            })
        };

        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            transport,
            WorkerConfig::default(),
            Arc::new(AtomicU64::new(0)),
            dirty_cb,
            ctrl_tx,
        );

        let mut saw_title = false;
        let mut saw_exit = false;
        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);

        while !(saw_title && saw_exit) {
            tokio::select! {
                _ = &mut deadline => panic!("timed out waiting for worker title/exit"),
                ev = ctrl_rx.recv() => match ev {
                    Some((_, SessionControlEvent::TitleChanged(t))) if t == "worker-title" => {
                        saw_title = true;
                    }
                    Some((_, SessionControlEvent::Exited { code: Some(0) })) => {
                        saw_exit = true;
                    }
                    Some(_) => {}
                    None => break,
                }
            }
        }

        let snap = worker.latest_snapshot();
        assert_eq!(snap.title.as_deref(), Some("worker-title"));
        let matches = worker.with_engine(|e| e.search_text("hello_worker"));
        assert!(!matches.is_empty(), "hello_worker must be parsed before Exited");
        assert!(dirty_count.load(Ordering::Acquire) >= 1);

        // Visibility gating test: hidden pane must not fire dirty callback; showing catches up.
        let _ = worker.take_dirty();
        worker.set_visible(false);
        let before_hidden = dirty_count.load(Ordering::Acquire);
        worker.with_engine(|e| e.process_bytes(b"hidden update\r\n"));
        assert_eq!(dirty_count.load(Ordering::Acquire), before_hidden);
        assert!(!worker.take_dirty());

        worker.set_visible(true);
        assert_eq!(dirty_count.load(Ordering::Acquire), before_hidden + 1);
        assert!(worker.take_dirty());

        worker.close();
    }
}
