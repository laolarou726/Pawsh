//! GPUI-free background [`SessionWorkerHandle`] driving VTE parsing, bounded backpressure,
//! adaptive burst coalescing, cooperative UI lock yields, lock-free `ArcSwap` snapshot
//! publication, atomic mode mirroring, and frame-paced visibility-gated UI wakeups.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{
    AtomicBool, AtomicU8, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering,
};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use bytes::Bytes;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    CapturedPromptCommand, ClipboardLoadRequest, CommandBlock, CommandBlockId, ConnectionState,
    KeyCode, KittyKeyboardFlags, MinimapSnapshot, Modifiers, ModifyOtherKeysMode, RgbColor,
    RowHighlighter, SearchMatchSnapshot, SearchQuery, SessionControlEvent, SessionId,
    SessionNotice, SessionScrollMetrics, SessionTransport, TerminalInputEvent, TerminalModeFlags,
    TerminalProgress, TerminalProtocolEvent, TerminalSize, TerminalSnapshot, ThemePalette,
    TransportControl, TransportError, VisibleImagePlacement, empty_visible_images,
};
use tokio::sync::{Notify, mpsc, oneshot, watch};

use crate::engine::{
    DEFAULT_SCROLLBACK_LINES, EXTRACT_SLICE_ROWS, ExtraMouseModes, MAX_MINIMAP_BUCKETS,
    PromptJumpOutcome, PromptSnapshot, SearchIndex, SelectOutputOutcome, TerminalEngine,
    ViKeyOutcome, ViModeState, encode_input_with_extra_mouse_modes,
};
use crate::export::{ExportOptions, ExportScope};
use crate::observers::{
    ObservedLine, ObservedRawOutput, ObserverHub, ObserverId, ObserverSubscription,
};
use crate::transfer::{
    ChannelTransferIo, DetectedTransfer, TransferDecision, TransferDetector,
    TransferSessionContext, run_detected_transfer,
};

/// Bit value matching `pawsh_plugin_api::HookFlags::ON_OUTPUT_BURST.bits()`.
/// Defined locally so Layer-1 `pawsh-term` keeps zero dependency on `pawsh-plugin-api`.
const HOOK_ON_OUTPUT_BURST_BIT: u64 = 1 << 11;
/// Bit value matching `pawsh_plugin_api::HookFlags::ON_INTELLISENSE.bits()`.
const HOOK_ON_INTELLISENSE_BIT: u64 = 1 << 17;

/// Default bounded capacity (in commands/chunks) for transport writes & resizes.
/// Combined with [`MAX_WRITE_CHUNK_BYTES`] (`16 KiB`), keeps bounded channel RAM `<= 2 MiB`
/// while preserving zero-latency interactive typing and responsive `close()` / reconnect preemption.
pub const DEFAULT_COMMAND_CHANNEL_CAPACITY: usize = 128;

/// Maximum write slice size (16 KiB) pushed through the bounded command channel.
pub const MAX_WRITE_CHUNK_BYTES: usize = 16 * 1024;

/// Maximum small interactive write / terminal query reply eligible for the zero-hop
/// [`SessionTransport::try_write_fast`] path when the FIFO command pipeline is idle.
const PTY_FAST_WRITE_MAX_BYTES: usize = 256;

/// Minimum chunk count or byte volume on the primary screen before Phase 2 adaptive
/// coalescing engages. Interactive single-frame redraws and small bursts bypass coalescing
/// completely so Windows' default 15.6 ms system timer granularity never adds tail latency.
const COALESCE_MIN_CHUNKS: usize = 8;
const COALESCE_MIN_BYTES: usize = 32 * 1024;

/// Minimum interval between worker-side background minimap samples while in alternate screen
/// (where `reusable_prev` is disabled). Content generation is still mirrored atomically on
/// every chunk so on-demand minimap rendering stays fresh without burning CPU inside `engine.lock()`.
const ALT_SCREEN_MINIMAP_SYNC_MIN_INTERVAL_MS: u64 = 100;

/// Hard upper bound (32 MiB) on non-blocking overflow paste bytes queued ahead of the bounded
/// command channel so pathological paste floods can never OOM the application.
pub const MAX_PENDING_COMMAND_BYTES: usize = 32 * 1024 * 1024;

/// Configuration parameters for a background session engine worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerConfig {
    pub scrollback_lines: usize,
    pub initial_size: TerminalSize,
    pub max_burst_bytes: usize,
    pub max_coalesce_us: u64,
    pub yield_slice_bytes: usize,
    pub command_channel_capacity: usize,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            initial_size: TerminalSize::new(80, 24),
            max_burst_bytes: 256 * 1024,
            max_coalesce_us: 1_500,
            yield_slice_bytes: 32 * 1024,
            command_channel_capacity: DEFAULT_COMMAND_CHANNEL_CAPACITY,
        }
    }
}

enum TransportCommand {
    Write(Bytes),
    Resize(TerminalSize),
}

enum PendingCommandItem {
    Write { data: Bytes, offset: usize },
    Resize(TerminalSize),
}

#[derive(Default)]
struct PendingCommandQueue {
    items: VecDeque<PendingCommandItem>,
    queued_bytes: usize,
    /// `true` while the dedicated overflow drainer task has popped an item and is awaiting
    /// `cmd_tx.send(...).await` — ensures fast-path `try_send` never overtakes in-flight chunks.
    draining: bool,
}

impl PendingCommandQueue {
    fn pop_next_chunk(&mut self, max_chunk: usize) -> Option<TransportCommand> {
        let front = self.items.front_mut()?;
        match front {
            PendingCommandItem::Resize(size) => {
                let sz = *size;
                self.items.pop_front();
                Some(TransportCommand::Resize(sz))
            }
            PendingCommandItem::Write { data, offset } => {
                let remaining = data.len().saturating_sub(*offset);
                if remaining <= max_chunk {
                    let slice = data.slice(*offset..);
                    self.items.pop_front();
                    self.queued_bytes = self.queued_bytes.saturating_sub(remaining);
                    Some(TransportCommand::Write(slice))
                } else {
                    let end = *offset + max_chunk;
                    let slice = data.slice(*offset..end);
                    *offset = end;
                    self.queued_bytes = self.queued_bytes.saturating_sub(max_chunk);
                    Some(TransportCommand::Write(slice))
                }
            }
        }
    }

    fn clear(&mut self) {
        self.items.clear();
        self.queued_bytes = 0;
        self.draining = false;
    }
}

enum WorkerLoopOutcome {
    Closed,
    StreamsEnded,
    Replace(Box<dyn SessionTransport>),
}

struct PublishedMinimap {
    max_buckets: usize,
    highlight_rev: u64,
    content_generation: u64,
    prompt_marks_rev: u64,
    snapshot: Arc<MinimapSnapshot>,
}

struct WorkerShared {
    session_id: SessionId,
    engine: Mutex<TerminalEngine>,
    latest_snapshot: ArcSwap<TerminalSnapshot>,
    latest_minimap: ArcSwap<Option<PublishedMinimap>>,
    /// Requested minimap bucket count (`0` = minimap inactive, zero worker overhead).
    minimap_requested_buckets: AtomicUsize,
    /// Active row highlighter revision requested by the most recent minimap read.
    minimap_requested_hl_rev: AtomicU64,
    /// Atomically mirrored `TerminalEngine::content_generation()`.
    content_generation: AtomicU64,
    /// Atomically mirrored `TerminalEngine::minimap_prompt_marks_revision()`.
    prompt_marks_rev: AtomicU64,
    latest_visible_images: ArcSwap<Arc<[VisibleImagePlacement]>>,
    images_populated: AtomicBool,
    latest_prompt: ArcSwap<Option<PromptSnapshot>>,
    prompt_populated: AtomicBool,
    latest_os_cwd: ArcSwap<Option<Arc<str>>>,
    resolved_shell_program: ArcSwap<Option<Arc<str>>>,
    latest_running_command: ArcSwap<Option<Arc<str>>>,
    mode_flags: AtomicU32,
    raw_term_mode: AtomicU32,
    extra_mouse_modes: AtomicU8,
    protocol_state: AtomicU16,
    progress_packed: AtomicU16,
    has_osc133: AtomicBool,
    has_collapsed_blocks: AtomicBool,
    /// Set when engine mutations occur while `!is_visible`; lazily synchronized on
    /// `set_visible(true)` or explicit snapshot/image/prompt reads.
    snapshot_stale: AtomicBool,
    observers: Arc<ObserverHub>,
    dirty_gate: AtomicBool,
    is_visible: AtomicBool,
    /// Edge-triggered latch ensuring at most ONE `SessionControlEvent::BackgroundActivity`
    /// is emitted per hidden period regardless of background PTY output volume.
    background_activity_latched: AtomicBool,
    last_notified_gen: AtomicU64,
    ui_waiting: AtomicUsize,
    closed: AtomicBool,
    close_tx: watch::Sender<bool>,
    active_hooks: Arc<AtomicU64>,
    on_frame_dirty: Arc<dyn Fn() + Send + Sync>,
    transport: RwLock<Option<Arc<dyn SessionTransport>>>,
    cmd_tx: mpsc::Sender<TransportCommand>,
    cmd_capacity: usize,
    pending_cmds: Mutex<PendingCommandQueue>,
    /// Number of commands currently queued in `cmd_tx`/`cmd_rx` or actively executing inside
    /// `run_transport_io_pump`. When `0` (and `pending_cmds` is idle), small interactive writes
    /// and OSC replies can safely use [`SessionTransport::try_write_fast`] without violating FIFO.
    in_flight_cmds: AtomicUsize,
    pending_cmd_notify: Notify,
    pending_space_notify: Notify,
    control_tx: mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    /// Monotonic worker startup timestamp used for lock-free alt-screen minimap throttling.
    worker_started_at: Instant,
    /// Last worker-side alt-screen minimap sync timestamp in milliseconds since `worker_started_at`.
    last_alt_minimap_sync_ms: AtomicU64,
    /// Lazily materialized per-session chunked search cache (`None` when search is closed).
    search_index: Mutex<Option<SearchIndex>>,

    // In-band file transfer (ZMODEM / trzsz) stream hijack state
    transfer_active: AtomicBool,
    next_transfer_id: AtomicU64,
    transfer_decision_tx: Mutex<Option<(u64, oneshot::Sender<TransferDecision>)>>,
    transfer_cancel_tx: Mutex<Option<(u64, watch::Sender<bool>)>>,

    // Lock-free telemetry counters (for stress tests & diagnostics)
    total_bytes_parsed: AtomicU64,
    peak_channel_len: AtomicUsize,
    peak_queued_bytes: AtomicUsize,
    peak_cmd_channel_len: AtomicUsize,
    dirty_notifications: AtomicU64,
}

impl WorkerShared {
    #[inline]
    fn sync_mode_atomics(&self, engine: &TerminalEngine) {
        let next_mode = engine.mode_flags().bits();
        if self.mode_flags.load(Ordering::Relaxed) != next_mode {
            self.mode_flags.store(next_mode, Ordering::Release);
        }
        let next_raw = engine.raw_term_mode_bits();
        if self.raw_term_mode.load(Ordering::Relaxed) != next_raw {
            self.raw_term_mode.store(next_raw, Ordering::Release);
        }
        let next_extra_mouse = engine.extra_mouse_modes_bits();
        if self.extra_mouse_modes.load(Ordering::Relaxed) != next_extra_mouse {
            self.extra_mouse_modes
                .store(next_extra_mouse, Ordering::Release);
        }
        let next_proto = engine.packed_protocol_state();
        if self.protocol_state.load(Ordering::Relaxed) != next_proto {
            self.protocol_state.store(next_proto, Ordering::Release);
        }
        let next_progress = engine.progress().to_packed_u16();
        if self.progress_packed.load(Ordering::Relaxed) != next_progress {
            self.progress_packed.store(next_progress, Ordering::Release);
        }
        let has_osc133 = engine.has_osc133();
        if self.has_osc133.load(Ordering::Relaxed) != has_osc133 {
            self.has_osc133.store(has_osc133, Ordering::Release);
        }
        let has_collapsed = engine.has_collapsed_blocks();
        if self.has_collapsed_blocks.load(Ordering::Relaxed) != has_collapsed {
            self.has_collapsed_blocks
                .store(has_collapsed, Ordering::Release);
        }
        if has_osc133 {
            let next_cmd = engine.running_command();
            if self.latest_running_command.load().as_deref() != next_cmd {
                self.latest_running_command
                    .store(Arc::new(next_cmd.map(Arc::from)));
            }
        } else if self.latest_running_command.load().is_some() {
            self.latest_running_command.store(Arc::new(None));
        }
    }

    #[inline]
    fn sync_visible_images(&self, engine: &TerminalEngine) {
        if !engine.has_inline_images() {
            if self.images_populated.swap(false, Ordering::AcqRel) {
                self.latest_visible_images
                    .store(Arc::new(empty_visible_images()));
            }
            return;
        }
        let next = engine.visible_images();
        self.latest_visible_images.store(Arc::new(next));
        self.images_populated.store(true, Ordering::Release);
    }

    /// Publishes an updated [`MinimapSnapshot`] into `latest_minimap` on the worker thread
    /// whenever minimap sampling is enabled for this session and content or prompt marks mutated.
    #[inline]
    fn sync_minimap_if_requested(&self, engine: &mut TerminalEngine) {
        let cur_content_gen = engine.content_generation();
        if self.content_generation.load(Ordering::Relaxed) != cur_content_gen {
            self.content_generation
                .store(cur_content_gen, Ordering::Release);
        }
        let cur_prompt_rev = engine.minimap_prompt_marks_revision();
        if self.prompt_marks_rev.load(Ordering::Relaxed) != cur_prompt_rev {
            self.prompt_marks_rev
                .store(cur_prompt_rev, Ordering::Release);
        }
        let req_buckets = self.minimap_requested_buckets.load(Ordering::Acquire);
        if req_buckets == 0 {
            return;
        }
        // Highlighted minimap snapshots require the caller's `&dyn RowHighlighter` and are
        // refreshed lazily in `sample_minimap_with_highlighter` when `content_generation`
        // or `prompt_marks_rev` changes.
        if self.minimap_requested_hl_rev.load(Ordering::Acquire) != 0 {
            return;
        }
        if let Some(ref existing) = **self.latest_minimap.load()
            && existing.content_generation == cur_content_gen
            && existing.prompt_marks_rev == cur_prompt_rev
            && existing.max_buckets == req_buckets
            && existing.highlight_rev == 0
        {
            return;
        }
        let in_alt_screen = engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN);
        if in_alt_screen && self.latest_minimap.load().is_some() {
            let now_ms = u64::try_from(self.worker_started_at.elapsed().as_millis())
                .unwrap_or(u64::MAX)
                .max(1);
            let prev_ms = self.last_alt_minimap_sync_ms.load(Ordering::Relaxed);
            if prev_ms != 0
                && now_ms.saturating_sub(prev_ms) < ALT_SCREEN_MINIMAP_SYNC_MIN_INTERVAL_MS
            {
                return;
            }
            self.last_alt_minimap_sync_ms
                .store(now_ms, Ordering::Relaxed);
        }
        let snap = engine.sample_minimap(req_buckets);
        self.latest_minimap.store(Arc::new(Some(PublishedMinimap {
            max_buckets: req_buckets,
            highlight_rev: 0,
            content_generation: cur_content_gen,
            prompt_marks_rev: cur_prompt_rev,
            snapshot: snap,
        })));
    }

    #[inline]
    fn sync_prompt_if_subscribed(&self, engine: &TerminalEngine) {
        if (self.active_hooks.load(Ordering::Relaxed) & HOOK_ON_INTELLISENSE_BIT) == 0 {
            if self.prompt_populated.swap(false, Ordering::AcqRel) {
                self.latest_prompt.store(Arc::new(None));
                self.latest_os_cwd.store(Arc::new(None));
            }
            return;
        }
        let next = engine.active_prompt_snapshot();
        if **self.latest_prompt.load() != next {
            self.latest_prompt.store(Arc::new(next));
        }
        self.prompt_populated.store(true, Ordering::Release);
    }

    /// Refreshes the cached OS process CWD off the UI thread when IntelliSense is subscribed
    /// and OSC 7 / OSC 9;9 has not already reported a working directory.
    fn sync_os_cwd_if_subscribed(&self) {
        if (self.active_hooks.load(Ordering::Relaxed) & HOOK_ON_INTELLISENSE_BIT) == 0 {
            return;
        }
        if self.latest_snapshot.load().cwd.is_some() {
            return;
        }
        let transport = {
            let guard = self.transport.read();
            guard.as_ref().map(Arc::clone)
        };
        let next = transport
            .and_then(|t| t.working_directory())
            .map(Arc::<str>::from);
        if self.latest_os_cwd.load().as_deref() != next.as_deref() {
            self.latest_os_cwd.store(Arc::new(next));
        }
    }

    #[inline]
    fn publish_and_maybe_notify(&self, snap: Arc<TerminalSnapshot>) {
        let snap_gen = snap.generation;
        self.latest_snapshot.store(snap);
        if self.is_visible.load(Ordering::Acquire) && !self.dirty_gate.swap(true, Ordering::AcqRel)
        {
            self.last_notified_gen.store(snap_gen, Ordering::Release);
            self.dirty_notifications.fetch_add(1, Ordering::Relaxed);
            (self.on_frame_dirty)();
        }
    }

    /// Zero-hop FIFO fast path for small interactive writes and terminal query replies when no
    /// prior command is queued or in-flight on the async transport pump.
    ///
    /// Caller MUST hold `self.pending_cmds.lock()` while invoking this method so no concurrent
    /// `cmd_tx` enqueue or drainer push can race ahead of `try_write_fast`.
    #[inline]
    fn try_enqueue_write_fast_locked(&self, q: &PendingCommandQueue, data: &[u8]) -> bool {
        if !q.items.is_empty()
            || q.draining
            || data.len() > PTY_FAST_WRITE_MAX_BYTES
            || self.in_flight_cmds.load(Ordering::Acquire) != 0
        {
            return false;
        }
        let Some(guard) = self.transport.try_read() else {
            return false;
        };
        let Some(transport) = guard.as_ref() else {
            return false;
        };
        let Some(res) = transport.try_write_fast(data) else {
            return false;
        };
        if let Err(err) = res
            && !matches!(err, TransportError::Closed)
            && !self.closed.load(Ordering::Acquire)
        {
            tracing::warn!(session_id = %self.session_id, %err, "fast transport write failed");
        }
        true
    }

    /// Non-blocking, strictly FIFO write enqueue. Small interactive writes take a zero-hop
    /// `try_write_fast` path (for local PTYs when idle) or a lock-free `try_send` fast path onto
    /// the bounded command channel; huge pastes and backpressured writes stream asynchronously in
    /// `MAX_WRITE_CHUNK_BYTES` slices via the dedicated drainer task without ever blocking the
    /// GPUI UI thread or VTE engine worker.
    ///
    /// Suppressed while an in-band ZMODEM/trzsz transfer owns the byte stream so stray keystrokes
    /// cannot corrupt active binary frames.
    fn enqueue_write(&self, data: Vec<u8>) {
        if self.transfer_active.load(Ordering::Acquire) {
            return;
        }
        self.enqueue_write_raw(data);
    }

    /// Zero-allocation slice variant of [`Self::enqueue_write`] for interactive single-keystroke
    /// text and terminal query replies (OSC 4/10/11/12, DSR, DA).
    fn enqueue_write_slice(&self, data: &[u8]) {
        if data.is_empty()
            || self.closed.load(Ordering::Acquire)
            || self.transfer_active.load(Ordering::Acquire)
        {
            return;
        }
        {
            let q = self.pending_cmds.lock();
            if self.try_enqueue_write_fast_locked(&q, data) {
                return;
            }
        }
        self.enqueue_write_raw(data.to_vec());
    }

    /// Raw FIFO write enqueue used by both interactive input and active in-band file transfers.
    fn enqueue_write_raw(&self, data: Vec<u8>) {
        if data.is_empty() || self.closed.load(Ordering::Acquire) {
            return;
        }
        let mut notify_drainer = false;
        let mut overflow_exceeded = false;
        {
            let mut q = self.pending_cmds.lock();
            if self.try_enqueue_write_fast_locked(&q, &data) {
                return;
            }
            let bytes = Bytes::from(data);
            if q.items.is_empty() && !q.draining && bytes.len() <= MAX_WRITE_CHUNK_BYTES {
                self.in_flight_cmds.fetch_add(1, Ordering::AcqRel);
                match self.cmd_tx.try_send(TransportCommand::Write(bytes)) {
                    Err(mpsc::error::TrySendError::Full(TransportCommand::Write(full_bytes))) => {
                        self.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                        q.queued_bytes = q.queued_bytes.saturating_add(full_bytes.len());
                        q.items.push_back(PendingCommandItem::Write {
                            data: full_bytes,
                            offset: 0,
                        });
                        notify_drainer = true;
                    }
                    Ok(()) => return,
                    Err(
                        mpsc::error::TrySendError::Closed(_)
                        | mpsc::error::TrySendError::Full(TransportCommand::Resize(_)),
                    ) => {
                        self.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                        return;
                    }
                }
            } else if q.queued_bytes.saturating_add(bytes.len()) > MAX_PENDING_COMMAND_BYTES {
                overflow_exceeded = true;
            } else {
                q.queued_bytes = q.queued_bytes.saturating_add(bytes.len());
                q.items.push_back(PendingCommandItem::Write {
                    data: bytes,
                    offset: 0,
                });
                notify_drainer = true;
            }
        }
        if notify_drainer {
            self.pending_cmd_notify.notify_one();
        }
        if overflow_exceeded {
            tracing::warn!(
                session_id = %self.session_id,
                max_bytes = MAX_PENDING_COMMAND_BYTES,
                "terminal write buffer limit exceeded; rejecting excess paste input to prevent OOM"
            );
            let notice_msg = match pawsh_core::current_locale() {
                pawsh_core::Locale::ZhCn => "终端输入缓冲区已满 — 粘贴内容超过 32 MiB 待发送上限",
                _ => "Terminal input buffer full — paste exceeds 32 MiB pending limit",
            };
            let _ = self.control_tx.send((
                self.session_id,
                SessionControlEvent::Notice(SessionNotice::warning(notice_msg, 5_000)),
            ));
        }
    }

    /// Non-blocking, strictly FIFO resize enqueue (coalescing consecutive backlogged resizes).
    fn enqueue_resize(&self, size: TerminalSize) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let mut notify_drainer = false;
        {
            let mut q = self.pending_cmds.lock();
            if q.items.is_empty() && !q.draining {
                self.in_flight_cmds.fetch_add(1, Ordering::AcqRel);
                match self.cmd_tx.try_send(TransportCommand::Resize(size)) {
                    Ok(()) => return,
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        self.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                        return;
                    }
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        self.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                        q.items.push_back(PendingCommandItem::Resize(size));
                        notify_drainer = true;
                    }
                }
            } else if let Some(PendingCommandItem::Resize(last)) = q.items.back_mut() {
                *last = size;
            } else {
                q.items.push_back(PendingCommandItem::Resize(size));
                notify_drainer = true;
            }
        }
        if notify_drainer {
            self.pending_cmd_notify.notify_one();
        }
    }

    fn clear_pending_commands(&self) {
        self.pending_cmds.lock().clear();
        self.pending_space_notify.notify_waiters();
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

/// RAII accounting guard for `WorkerShared::in_flight_cmds` ensuring cancellations, early
/// returns, or task aborts never leak an in-flight command count.
struct InFlightCmdGuard<'a> {
    counter: &'a AtomicUsize,
    count: usize,
}

impl<'a> InFlightCmdGuard<'a> {
    #[inline]
    fn enter(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self { counter, count: 1 }
    }

    #[inline]
    const fn adopt(counter: &'a AtomicUsize) -> Self {
        Self { counter, count: 1 }
    }

    #[inline]
    fn add_adopted(&mut self, extra: usize) {
        self.count = self.count.saturating_add(extra);
    }

    #[inline]
    fn disarm(mut self) {
        self.count = 0;
    }
}

impl Drop for InFlightCmdGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        if self.count > 0 {
            self.counter.fetch_sub(self.count, Ordering::AcqRel);
        }
    }
}

/// Thread-safe, GPUI-free handle to an off-thread terminal session worker.
///
/// Consumes any [`SessionTransport`] (core local PTY or plugin transport such as SSH)
/// on a background Tokio task and publishes damage-tracked snapshots lock-free via `ArcSwap`.
#[derive(Clone)]
pub struct SessionWorkerHandle {
    shared: Arc<WorkerShared>,
    /// Owned exclusively by external handles (never inside `WorkerShared`) so dropping all
    /// handles closes `replace_rx` and terminates any parked disconnected worker cleanly.
    replace_tx: mpsc::UnboundedSender<Box<dyn SessionTransport>>,
}

impl SessionWorkerHandle {
    /// Spawns a new background session worker owning `transport` and a [`TerminalEngine`].
    pub fn spawn(
        runtime: &tokio::runtime::Handle,
        session_id: SessionId,
        transport: Box<dyn SessionTransport>,
        config: WorkerConfig,
        active_hooks: Arc<AtomicU64>,
        on_frame_dirty: Arc<dyn Fn() + Send + Sync>,
        control_tx: mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    ) -> Self {
        let observers = Arc::new(ObserverHub::new(session_id));
        let mut engine = TerminalEngine::with_observers(
            config.initial_size,
            config.scrollback_lines,
            Arc::clone(&observers),
        );
        let initial_snap = engine.sync_snapshot();
        let initial_mode_bits = engine.mode_flags().bits();
        let initial_raw_mode = engine.raw_term_mode_bits();
        let initial_extra_mouse = engine.extra_mouse_modes_bits();
        let initial_protocol_state = engine.packed_protocol_state();
        let initial_progress = engine.progress().to_packed_u16();
        let initial_hook_bits = active_hooks.load(Ordering::Relaxed);
        let initial_resolved_shell = transport.resolved_shell_program().map(Arc::<str>::from);
        let (initial_prompt, initial_prompt_populated) =
            if (initial_hook_bits & HOOK_ON_INTELLISENSE_BIT) != 0 {
                (engine.active_prompt_snapshot(), true)
            } else {
                (None, false)
            };

        let cmd_capacity = config.command_channel_capacity.max(1);
        let (cmd_tx, cmd_rx) = mpsc::channel(cmd_capacity);
        let (close_tx, close_rx) = watch::channel(false);
        let (replace_tx, mut replace_rx) = mpsc::unbounded_channel::<Box<dyn SessionTransport>>();

        let initial_content_gen = engine.content_generation();
        let initial_prompt_rev = engine.minimap_prompt_marks_revision();
        let shared = Arc::new(WorkerShared {
            session_id,
            engine: Mutex::new(engine),
            latest_snapshot: ArcSwap::new(initial_snap),
            latest_minimap: ArcSwap::from_pointee(None),
            minimap_requested_buckets: AtomicUsize::new(0),
            minimap_requested_hl_rev: AtomicU64::new(0),
            content_generation: AtomicU64::new(initial_content_gen),
            prompt_marks_rev: AtomicU64::new(initial_prompt_rev),
            latest_visible_images: ArcSwap::from_pointee(empty_visible_images()),
            images_populated: AtomicBool::new(false),
            latest_prompt: ArcSwap::from_pointee(initial_prompt),
            prompt_populated: AtomicBool::new(initial_prompt_populated),
            latest_os_cwd: ArcSwap::from_pointee(None),
            resolved_shell_program: ArcSwap::from_pointee(initial_resolved_shell),
            latest_running_command: ArcSwap::from_pointee(None),
            mode_flags: AtomicU32::new(initial_mode_bits),
            raw_term_mode: AtomicU32::new(initial_raw_mode),
            extra_mouse_modes: AtomicU8::new(initial_extra_mouse),
            protocol_state: AtomicU16::new(initial_protocol_state),
            progress_packed: AtomicU16::new(initial_progress),
            has_osc133: AtomicBool::new(false),
            has_collapsed_blocks: AtomicBool::new(false),
            snapshot_stale: AtomicBool::new(false),
            observers,
            dirty_gate: AtomicBool::new(false),
            is_visible: AtomicBool::new(true),
            background_activity_latched: AtomicBool::new(false),
            last_notified_gen: AtomicU64::new(0),
            ui_waiting: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
            close_tx,
            active_hooks,
            on_frame_dirty,
            transport: RwLock::new(None),
            cmd_tx,
            cmd_capacity,
            pending_cmds: Mutex::new(PendingCommandQueue::default()),
            in_flight_cmds: AtomicUsize::new(0),
            pending_cmd_notify: Notify::new(),
            pending_space_notify: Notify::new(),
            control_tx: control_tx.clone(),
            worker_started_at: Instant::now(),
            last_alt_minimap_sync_ms: AtomicU64::new(0),
            search_index: Mutex::new(None),
            transfer_active: AtomicBool::new(false),
            next_transfer_id: AtomicU64::new(1),
            transfer_decision_tx: Mutex::new(None),
            transfer_cancel_tx: Mutex::new(None),
            total_bytes_parsed: AtomicU64::new(0),
            peak_channel_len: AtomicUsize::new(0),
            peak_queued_bytes: AtomicUsize::new(0),
            peak_cmd_channel_len: AtomicUsize::new(0),
            dirty_notifications: AtomicU64::new(0),
        });

        let worker_shared = Arc::clone(&shared);
        let worker_rt = runtime.clone();
        runtime.spawn(async move {
            let (transport_watch_tx, transport_watch_rx) =
                watch::channel::<Option<Arc<dyn SessionTransport>>>(None);

            // Spawn a dedicated FIFO drainer task for chunked large pastes and backpressure
            // overflow so the GPUI UI thread and VTE worker never block on `cmd_tx`.
            let drain_shared = Arc::clone(&worker_shared);
            let drain_close_rx = close_rx.clone();
            let drain_task = worker_rt.spawn(async move {
                run_command_overflow_drainer(drain_shared, drain_close_rx).await;
            });

            // Spawn an independent FIFO command pump for writes & resizes so interactive input
            // is NEVER delayed behind VTE parsing bursts and survives seamless transport swaps.
            let io_shared = Arc::clone(&worker_shared);
            let io_close_rx = close_rx.clone();
            let io_task = worker_rt.spawn(async move {
                run_transport_io_pump(transport_watch_rx, cmd_rx, io_shared, io_close_rx).await;
            });

            let mut active_transport = transport;
            let mut close_rx_outer = close_rx.clone();

            'lifecycle: loop {
                if worker_shared.closed.load(Ordering::Acquire) || *close_rx_outer.borrow() {
                    break 'lifecycle;
                }

                let start_size = worker_shared.engine.lock().size();
                let start_res = tokio::select! {
                    biased;
                    _ = close_rx_outer.changed() => {
                        if *close_rx_outer.borrow() {
                            break 'lifecycle;
                        }
                        continue 'lifecycle;
                    }
                    maybe_next = replace_rx.recv() => {
                        match maybe_next {
                            Some(next) => {
                                let _ = active_transport.close().await;
                                active_transport = next;
                                continue 'lifecycle;
                            }
                            None => break 'lifecycle,
                        }
                    }
                    res = active_transport.start(start_size) => res,
                };

                let streams = match start_res {
                    Ok(s) => s,
                    Err(err) => {
                        let msg = err.to_string();
                        tracing::error!(
                            %session_id,
                            transport = %active_transport.target().transport_id,
                            error = %msg,
                            "session transport failed to start"
                        );
                        let _ =
                            control_tx.send((session_id, SessionControlEvent::Error(msg.clone())));
                        let _ = control_tx.send((
                            session_id,
                            SessionControlEvent::StateChanged(ConnectionState::Failed {
                                error: msg,
                            }),
                        ));
                        // Park cleanly so seamless reconnect can attach a replacement transport
                        // without losing existing terminal scrollback, or exit on `close()` / drop.
                        tokio::select! {
                            biased;
                            _ = close_rx_outer.changed() => break 'lifecycle,
                            maybe_next = replace_rx.recv() => match maybe_next {
                                Some(next) => {
                                    active_transport = next;
                                    continue 'lifecycle;
                                }
                                None => break 'lifecycle,
                            }
                        }
                    }
                };

                tracing::info!(
                    %session_id,
                    transport = %active_transport.target().transport_id,
                    "session transport started"
                );
                let transport_arc: Arc<dyn SessionTransport> = Arc::from(active_transport);
                let next_shell = transport_arc.resolved_shell_program().map(Arc::<str>::from);
                worker_shared
                    .resolved_shell_program
                    .store(Arc::new(next_shell));
                *worker_shared.transport.write() = Some(Arc::clone(&transport_arc));
                worker_shared.sync_os_cwd_if_subscribed();
                let _ = transport_watch_tx.send(Some(Arc::clone(&transport_arc)));

                // If `close()` was requested before `start()` finished, tear down immediately.
                if worker_shared.closed.load(Ordering::Acquire) || *close_rx_outer.borrow() {
                    *worker_shared.transport.write() = None;
                    let _ = transport_watch_tx.send(None);
                    let _ = transport_arc.close().await;
                    break 'lifecycle;
                }

                let outcome = run_engine_worker_loop(
                    Arc::clone(&worker_shared),
                    streams,
                    config,
                    control_tx.clone(),
                    close_rx.clone(),
                    &mut replace_rx,
                )
                .await;

                // Detach and close the previous transport before swapping or parking.
                *worker_shared.transport.write() = None;
                let _ = transport_watch_tx.send(None);
                let _ = transport_arc.close().await;

                // Clear any stale OSC 9;4 progress left behind when a transport disconnects,
                // exits, or hot-swaps so parked/reconnected sessions never carry old indicators.
                if !matches!(outcome, WorkerLoopOutcome::Closed) {
                    let cleared_progress = {
                        let mut eng = worker_shared.engine.lock();
                        let cleared = eng.clear_progress();
                        worker_shared.sync_mode_atomics(&eng);
                        cleared
                    };
                    if cleared_progress {
                        let ev = TerminalProtocolEvent::ProgressChanged(TerminalProgress::HIDDEN)
                            .into_plugin_event(session_id);
                        let _ = control_tx.send((session_id, SessionControlEvent::PluginEvent(ev)));
                    }
                }

                match outcome {
                    WorkerLoopOutcome::Closed => break 'lifecycle,
                    WorkerLoopOutcome::Replace(next) => {
                        tracing::info!(
                            %session_id,
                            next_transport = %next.target().transport_id,
                            "hot-swapping session transport"
                        );
                        active_transport = next;
                    }
                    WorkerLoopOutcome::StreamsEnded => {
                        tracing::info!(
                            %session_id,
                            "session transport streams ended; parking worker for reconnect"
                        );
                        // Keep the engine + scrollback alive for seamless reconnect (`replace_transport`)
                        // until either a replacement arrives, `close()` is called, or all handles drop.
                        tokio::select! {
                            biased;
                            _ = close_rx_outer.changed() => break 'lifecycle,
                            maybe_next = replace_rx.recv() => match maybe_next {
                                Some(next) => {
                                    active_transport = next;
                                }
                                None => break 'lifecycle,
                            }
                        }
                    }
                }
            }

            tracing::debug!(%session_id, "session worker stopped");
            worker_shared.closed.store(true, Ordering::Release);
            let _ = worker_shared.close_tx.send(true);
            worker_shared.clear_pending_commands();
            *worker_shared.transport.write() = None;
            let _ = transport_watch_tx.send(None);
            drain_task.abort();
            io_task.abort();
        });

        Self { shared, replace_tx }
    }

    /// Returns the owning session identifier.
    #[inline]
    pub fn session_id(&self) -> SessionId {
        self.shared.session_id
    }

    /// Synchronizes any deferred hidden-tab snapshot under the engine mutex.
    ///
    /// Called only on visibility catch-up (`set_visible(true)`) or when an explicit reader
    /// queries a hidden tab whose `snapshot_stale` flag is set; visible tabs never hit this path.
    #[inline(never)]
    fn sync_if_stale_under_lock(&self) {
        let _wait_guard = UiWaitGuard::enter(&self.shared.ui_waiting);
        let mut eng = self.shared.engine.lock();
        let was_stale = self.shared.snapshot_stale.swap(false, Ordering::AcqRel);
        if !was_stale && eng.generation() == self.shared.latest_snapshot.load().generation {
            return;
        }
        if eng.is_sync_update_active() {
            let _ = eng.flush_expired_sync_update(Instant::now());
        }
        if eng.sync_update_deadline().is_some() {
            self.shared.snapshot_stale.store(true, Ordering::Release);
            return;
        }
        self.shared.sync_prompt_if_subscribed(&eng);
        self.shared.sync_visible_images(&eng);
        self.shared.sync_minimap_if_requested(&mut eng);
        let snap = eng.sync_snapshot();
        self.shared.sync_mode_atomics(&eng);
        drop(eng);
        self.shared.latest_snapshot.store(snap);
    }

    /// Lock-free read of the latest published terminal snapshot (`ArcSwap::load_full`).
    ///
    /// For visible panes this is a single atomic check + `ArcSwap::load_full`. For hidden panes
    /// with deferred output, lazily synchronizes the snapshot on demand.
    #[inline]
    pub fn latest_snapshot(&self) -> Arc<TerminalSnapshot> {
        if self.shared.snapshot_stale.load(Ordering::Acquire) {
            self.sync_if_stale_under_lock();
        }
        self.shared.latest_snapshot.load_full()
    }

    /// Lock-free read of viewport-visible inline image placements (zero allocations when empty).
    #[inline]
    pub fn latest_visible_images(&self) -> Arc<[VisibleImagePlacement]> {
        if self.shared.snapshot_stale.load(Ordering::Acquire) {
            self.sync_if_stale_under_lock();
        }
        if !self.shared.images_populated.load(Ordering::Acquire) {
            return empty_visible_images();
        }
        Arc::clone(&self.shared.latest_visible_images.load())
    }

    /// Updates this session's bounded inline graphics memory budget in bytes.
    pub fn set_inline_graphics_budget(&self, max_bytes: usize) {
        self.with_engine(|engine| engine.set_inline_graphics_budget(max_bytes));
    }

    /// Returns the earliest deadline for an actively playing Kitty inline animation, or `None`
    /// when idle/paused/stopped (zero idle wakeups).
    pub fn next_animation_deadline(&self) -> Option<Instant> {
        if !self.shared.images_populated.load(Ordering::Acquire) {
            return None;
        }
        let _wait_guard = UiWaitGuard::enter(&self.shared.ui_waiting);
        let eng = self.shared.engine.lock();
        eng.next_animation_deadline()
    }

    /// Advances due Kitty graphics animations at `now`, republishing visible images iff changed.
    pub fn advance_animations(&self, now: Instant) -> bool {
        if !self.shared.images_populated.load(Ordering::Acquire) {
            return false;
        }
        let _wait_guard = UiWaitGuard::enter(&self.shared.ui_waiting);
        let mut eng = self.shared.engine.lock();
        if !eng.advance_animations(now) {
            return false;
        }
        self.shared.sync_visible_images(&eng);
        let snap = eng.sync_snapshot();
        drop(eng);
        self.shared.latest_snapshot.store(snap);
        true
    }

    /// Updates this session's semantic double-click word separator characters.
    pub fn set_word_separators(&self, separators: &str) {
        self.with_engine(|engine| engine.set_word_separators(separators));
    }

    /// Updates this session's Unicode East Asian Ambiguous character width policy (`narrow` | `wide`).
    pub fn set_ambiguous_width(&self, width: pawsh_core::AmbiguousWidth) {
        self.with_engine(|engine| engine.set_ambiguous_width(width));
    }

    /// Exports up to `max_lines` of primary screen/scrollback history as ANSI SGR text for
    /// optional workspace scrollback persistence.
    pub fn export_scrollback_tail_ansi(&self, max_lines: usize) -> String {
        self.with_engine(|engine| engine.export_scrollback_tail_ansi(max_lines))
    }

    /// Replays previously persisted ANSI scrollback history into this session cleanly without
    /// triggering bells, notifications, or PTY responses.
    pub fn restore_scrollback_ansi(&self, data: &[u8]) {
        self.with_engine(|engine| engine.restore_scrollback_ansi(data));
    }

    /// Lock-free read of the mirrored DEC/xterm terminal mode flags (`AtomicU32`).
    #[inline]
    pub fn mode_flags(&self) -> TerminalModeFlags {
        TerminalModeFlags::from_bits_truncate(self.shared.mode_flags.load(Ordering::Acquire))
    }

    /// Lock-free input encoding using the atomically mirrored raw `TermMode` bits,
    /// Kitty Keyboard Protocol flags, xterm `modifyOtherKeys` mode, and extra DEC mouse modes
    /// (`9` X10 compat, `1015` URXVT, `1016` SGR-Pixel).
    #[inline]
    pub fn encode_input(&self, event: &TerminalInputEvent) -> Vec<u8> {
        let raw_bits = self.shared.raw_term_mode.load(Ordering::Acquire);
        let mode = TerminalEngine::term_mode_from_bits(raw_bits);
        let (kitty, mok) = TerminalEngine::unpack_protocol_state(
            self.shared.protocol_state.load(Ordering::Acquire),
        );
        let extra_mouse =
            ExtraMouseModes::unpack_u8(self.shared.extra_mouse_modes.load(Ordering::Acquire));
        encode_input_with_extra_mouse_modes(event, mode, kitty, mok, extra_mouse)
    }

    /// Computes and encodes cursor movement escape sequences for a mouse click at viewport cell
    /// `(col, row)`, returning `None` when no movement should be sent.
    pub fn encode_click_cursor_move(
        &self,
        col: usize,
        row: usize,
        explicit_alt: bool,
    ) -> Option<Vec<u8>> {
        self.with_engine(|engine| engine.encode_click_cursor_move(col, row, explicit_alt))
    }

    /// Lock-free read of the latest OSC 9;4 progress bar state (`AtomicU16`).
    #[inline]
    pub fn progress(&self) -> TerminalProgress {
        TerminalProgress::from_packed_u16(self.shared.progress_packed.load(Ordering::Acquire))
    }

    /// Clears any stale OSC 9;4 progress indicator in the underlying terminal engine and
    /// lock-free atomic mirror (e.g., when a foreground process exits or session disconnects).
    pub fn clear_progress(&self) -> bool {
        let cleared = self.with_engine(TerminalEngine::clear_progress);
        let hidden = TerminalProgress::HIDDEN.to_packed_u16();
        if self.shared.progress_packed.load(Ordering::Relaxed) != hidden {
            self.shared.progress_packed.store(hidden, Ordering::Release);
        }
        cleared
    }

    /// Lock-free read of the active Kitty Keyboard Protocol enhancement flags.
    #[inline]
    pub fn kitty_keyboard_flags(&self) -> KittyKeyboardFlags {
        TerminalEngine::unpack_protocol_state(self.shared.protocol_state.load(Ordering::Acquire)).0
    }

    /// Lock-free read of the active xterm `modifyOtherKeys` mode.
    #[inline]
    pub fn modify_other_keys_mode(&self) -> ModifyOtherKeysMode {
        TerminalEngine::unpack_protocol_state(self.shared.protocol_state.load(Ordering::Acquire)).1
    }

    /// Updates the theme palette used by this session's engine when answering OSC 4/10/11/12 queries.
    pub fn set_theme_palette(&self, palette: &ThemePalette) {
        self.with_engine(|engine| engine.set_theme_palette(palette));
    }

    /// Updates the default foreground, background, and cursor colors used to answer OSC 10/11/12 queries.
    pub fn set_theme_colors(&self, fg: RgbColor, bg: RgbColor, cursor: RgbColor) {
        self.with_engine(|engine| engine.set_theme_colors(fg, bg, cursor));
    }

    /// Updates cell pixel geometry used when answering CSI 14t and CSI 16t queries.
    pub fn set_cell_pixel_size(&self, cell_width_px: u16, cell_height_px: u16) {
        self.with_engine(|engine| engine.set_cell_pixel_size(cell_width_px, cell_height_px));
    }

    /// Replies to an approved OSC 52 clipboard read request by writing the formatted response to the transport.
    pub fn respond_clipboard_load(&self, request: &ClipboardLoadRequest, clipboard_text: &str) {
        let reply = request.format_response(clipboard_text);
        self.write_bytes(reply);
    }

    /// Subscribes a non-blocking, bounded line observer without locking the terminal engine.
    pub fn subscribe_line_observer(&self, capacity: usize) -> ObserverSubscription<ObservedLine> {
        self.shared.observers.subscribe_line(capacity)
    }

    /// Removes a previously registered line observer.
    pub fn unsubscribe_line_observer(&self, id: ObserverId) -> bool {
        self.shared.observers.unsubscribe_line(id)
    }

    /// Subscribes a non-blocking, bounded raw-output observer without locking the terminal engine.
    pub fn subscribe_raw_output_observer(
        &self,
        capacity: usize,
    ) -> ObserverSubscription<ObservedRawOutput> {
        self.shared.observers.subscribe_raw_output(capacity)
    }

    /// Removes a previously registered raw-output observer.
    pub fn unsubscribe_raw_output_observer(&self, id: ObserverId) -> bool {
        self.shared.observers.unsubscribe_raw_output(id)
    }

    /// Exports terminal scrollback/viewport content using [`ExportOptions`].
    pub fn export_transcript(&self, options: &ExportOptions) -> String {
        self.with_engine(|engine| engine.export_transcript(options))
    }

    /// Exports terminal scrollback/viewport content as plain UTF-8 text.
    pub fn export_plain_text(&self, scope: ExportScope) -> String {
        self.with_engine(|engine| engine.export_plain_text(scope))
    }

    /// Exports terminal scrollback/viewport content as raw ANSI SGR + OSC 8 text.
    pub fn export_ansi(&self, scope: ExportScope) -> String {
        self.with_engine(|engine| engine.export_ansi(scope))
    }

    /// Exports terminal scrollback/viewport content as a standalone styled HTML5 document.
    pub fn export_html(
        &self,
        scope: ExportScope,
        palette: &ThemePalette,
        title: Option<&str>,
    ) -> String {
        self.with_engine(|engine| engine.export_html(scope, palette, title))
    }

    /// Enters Vi / Copy Mode on this session and publishes the updated cursor snapshot.
    pub fn enter_vi_mode(&self) {
        self.with_engine(TerminalEngine::enter_vi_mode);
    }

    /// Exits Vi / Copy Mode on this session.
    pub fn exit_vi_mode(&self) {
        self.with_engine(TerminalEngine::exit_vi_mode);
    }

    /// Toggles Vi / Copy Mode and returns the resulting active state.
    pub fn toggle_vi_mode(&self) -> bool {
        self.with_engine(TerminalEngine::toggle_vi_mode)
    }

    /// Returns `true` when Vi / Copy Mode is currently active (lock-free).
    #[inline]
    pub fn is_vi_mode(&self) -> bool {
        self.mode_flags().contains(TerminalModeFlags::VI_MODE)
    }

    /// Returns a snapshot of this session's current Vi / Copy Mode state.
    pub fn vi_state(&self) -> ViModeState {
        self.with_engine(|engine| engine.vi_state())
    }

    /// Dispatches a keyboard event into Vi / Copy Mode and publishes any resulting visual change.
    pub fn vi_handle_key(&self, code: KeyCode, modifiers: Modifiers) -> ViKeyOutcome {
        self.with_engine(|engine| engine.vi_handle_key(code, modifiers))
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

    /// Updates pane visibility. Background/hidden tabs defer snapshot construction and suppress
    /// UI wakeups completely; re-showing a tab immediately catches up if newer output arrived.
    pub fn set_visible(&self, visible: bool) {
        if visible {
            self.shared
                .background_activity_latched
                .store(false, Ordering::Release);
        }
        let prev = self.shared.is_visible.swap(visible, Ordering::AcqRel);
        if visible && !prev {
            self.sync_if_stale_under_lock();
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
        let mutated = engine.generation() != before_gen;
        if mutated || engine.is_sync_update_active() {
            self.shared.sync_mode_atomics(&engine);
        }
        let new_snap = if !mutated {
            None
        } else if self.shared.is_visible.load(Ordering::Acquire) {
            self.shared.snapshot_stale.store(false, Ordering::Release);
            self.shared.sync_prompt_if_subscribed(&engine);
            self.shared.sync_visible_images(&engine);
            self.shared.sync_minimap_if_requested(&mut engine);
            Some(engine.sync_snapshot())
        } else {
            self.shared.snapshot_stale.store(true, Ordering::Release);
            None
        };
        drop(engine);

        if let Some(snap) = new_snap {
            self.shared.publish_and_maybe_notify(snap);
        }
        out
    }

    /// Hot-swaps the underlying [`SessionTransport`] (e.g. after seamless SSH reconnect)
    /// while preserving 100% of the live [`TerminalEngine`] scrollback, grid, selection,
    /// CWD, and OSC 133 command blocks.
    pub fn replace_transport(
        &self,
        new_transport: Box<dyn SessionTransport>,
    ) -> Result<(), TransportError> {
        if self.shared.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        self.replace_tx
            .send(new_transport)
            .map_err(|_| TransportError::Closed)
    }

    /// Returns a cloned snapshot of all currently tracked OSC 133 command blocks.
    pub fn command_blocks(&self) -> Vec<CommandBlock> {
        self.with_engine(|engine| engine.command_blocks().to_vec())
    }

    /// Returns the most recently reported OSC 7 current working directory, if any (lock-free).
    #[inline]
    pub fn cwd(&self) -> Option<String> {
        self.latest_snapshot().cwd.as_deref().map(ToOwned::to_owned)
    }

    /// Returns the currently executing OSC 133 command line text, if any (lock-free).
    #[inline]
    pub fn running_command(&self) -> Option<String> {
        self.shared
            .latest_running_command
            .load()
            .as_deref()
            .map(ToOwned::to_owned)
    }

    /// Returns `true` if the currently executing OSC 133 command is an interactive remote session
    /// launcher (`ssh`, `mosh`, `telnet`, `docker exec`, `kubectl exec`, etc.) (lock-free).
    #[inline]
    pub fn is_running_remote_command(&self) -> bool {
        self.shared
            .latest_running_command
            .load()
            .as_deref()
            .is_some_and(crate::engine::is_interactive_remote_command)
    }

    /// Returns `true` if any OSC 133 semantic shell marker has been observed in this session (lock-free).
    #[inline]
    pub fn has_osc133(&self) -> bool {
        self.shared.has_osc133.load(Ordering::Acquire)
    }

    /// Queries the active transport for the current foreground process name (local PTY fallback
    /// when OSC 133 shell integration is unavailable).
    pub fn foreground_process_name(&self) -> Option<String> {
        let transport = {
            let guard = self.shared.transport.read();
            guard.as_ref().map(Arc::clone)
        }?;
        transport.foreground_process_name()
    }

    /// Queries the active transport directly for the shell process's current working directory
    /// (Linux `/proc/<pid>/cwd`, macOS `proc_pidinfo`). Prefer [`Self::cached_working_directory`]
    /// on the GPUI render hot path.
    pub fn working_directory(&self) -> Option<String> {
        let transport = {
            let guard = self.shared.transport.read();
            guard.as_ref().map(Arc::clone)
        }?;
        transport.working_directory()
    }

    /// Lock-free read of the cached OS process working directory sampled on the background worker
    /// thread when `ON_INTELLISENSE` is subscribed.
    #[inline]
    pub fn cached_working_directory(&self) -> Option<Arc<str>> {
        self.shared.latest_os_cwd.load().as_ref().clone()
    }

    /// Lock-free read of the resolved local shell executable program (e.g. `"pwsh.exe"`,
    /// `"/bin/zsh"`), if provided by the underlying transport.
    #[inline]
    pub fn resolved_shell_program(&self) -> Option<Arc<str>> {
        self.shared.resolved_shell_program.load().as_ref().clone()
    }

    /// Batched foreground-process poll across multiple session workers.
    ///
    /// On Windows, resolves all local PTY sessions with a single `CreateToolhelp32Snapshot`
    /// call (decoding UTF-16 image names only for actual shell descendants), falling back to
    /// [`Self::foreground_process_name`] for non-local/custom transports.
    pub fn poll_foreground_process_names(workers: &[&Self]) -> Vec<Option<String>> {
        poll_foreground_process_names(workers)
    }

    /// Toggles the collapsed state of an OSC 133 command block and immediately publishes
    /// the updated projected snapshot if changed.
    pub fn toggle_block_collapsed(&self, id: CommandBlockId) -> bool {
        self.with_engine(|engine| engine.toggle_block_collapsed(id))
    }

    /// Explicitly sets the collapsed state of an OSC 133 command block and publishes
    /// the updated projected snapshot if changed.
    pub fn set_block_collapsed(&self, id: CommandBlockId, collapsed: bool) -> bool {
        self.with_engine(|engine| engine.set_block_collapsed(id, collapsed))
    }

    /// Extracts the command line text for `id`, or `None` if no such block exists.
    pub fn extract_block_command(&self, id: CommandBlockId) -> Option<String> {
        self.with_engine(|engine| engine.extract_block_command(id))
    }

    /// Extracts the full command output text for `id` directly from the retained grid.
    pub fn extract_block_output(&self, id: CommandBlockId) -> Option<String> {
        self.with_engine(|engine| engine.extract_block_output(id))
    }

    /// Lock-free read of the latest published prompt snapshot when `ON_INTELLISENSE` is subscribed.
    ///
    /// Performs a one-time cold-start engine sync only if IntelliSense was toggled on while the
    /// session was idle (before the next PTY output chunk arrived).
    pub fn latest_prompt_snapshot(&self) -> Option<PromptSnapshot> {
        if (self.shared.active_hooks.load(Ordering::Relaxed) & HOOK_ON_INTELLISENSE_BIT) == 0 {
            return None;
        }
        if self.shared.snapshot_stale.load(Ordering::Acquire) {
            self.sync_if_stale_under_lock();
        }
        if !self.shared.prompt_populated.load(Ordering::Acquire) {
            self.with_engine(|engine| {
                self.shared.sync_prompt_if_subscribed(engine);
            });
        }
        (**self.shared.latest_prompt.load()).clone()
    }

    /// Extracts the active command line text preceding the cursor when at a verified prompt.
    pub fn active_prompt_input(&self) -> Option<String> {
        if (self.shared.active_hooks.load(Ordering::Relaxed) & HOOK_ON_INTELLISENSE_BIT) != 0 {
            return self.latest_prompt_snapshot().map(|p| p.input.to_string());
        }
        self.with_engine(|engine| engine.active_prompt_input())
    }

    /// Returns the active prompt snapshot (`input`, `line_after_cursor`, `cwd_hint`) regardless
    /// of whether IntelliSense hooks are subscribed (fast lock-free path when subscribed, engine
    /// read otherwise), enabling Core ghost text under `--no-default-features`.
    pub fn active_prompt_snapshot_any(&self) -> Option<PromptSnapshot> {
        if (self.shared.active_hooks.load(Ordering::Relaxed) & HOOK_ON_INTELLISENSE_BIT) != 0 {
            return self.latest_prompt_snapshot();
        }
        self.with_engine(|engine| engine.active_prompt_snapshot())
    }

    /// Extracts the active command line text preceding the cursor (for IntelliSense).
    pub fn active_line_before_cursor(&self) -> String {
        self.with_engine(|engine| engine.active_line_before_cursor())
    }

    /// Arms echo-verified prompt command capture on this session's engine for a non-OSC-133
    /// `Enter` submission (returns `false` on alt-screen, OSC 133 shells, or password/non-shell prompts).
    pub fn arm_prompt_command_capture(&self, input_started_with_space: bool) -> bool {
        self.with_engine(|engine| engine.arm_prompt_command_capture(input_started_with_space))
    }

    /// Cancels any armed non-OSC-133 prompt command capture (e.g. on `Ctrl+C` / `Ctrl+U` / `Ctrl+D`).
    pub fn cancel_prompt_command_capture(&self) {
        self.with_engine(TerminalEngine::cancel_prompt_command_capture);
    }

    /// Returns the scrollback row immediately above the current viewport's top row
    /// for sub-pixel smooth scrolling overscan (`None` at oldest edge, alt-screen, or
    /// when any OSC 133 command block is collapsed).
    pub fn overscan_top_row(&self) -> Option<Arc<pawsh_core::TerminalRow>> {
        self.with_engine(|engine| engine.overscan_top_row())
    }

    /// Returns lightweight scrollback and monotonic absolute-line metrics for this session.
    ///
    /// Lock-free via `latest_snapshot()` whenever no OSC 133 command block is collapsed.
    #[inline]
    pub fn scroll_metrics(&self) -> SessionScrollMetrics {
        if self.shared.has_collapsed_blocks.load(Ordering::Acquire) {
            return self.with_engine(|engine| engine.scroll_metrics());
        }
        let snap = self.latest_snapshot();
        let screen_rows = snap.size.rows as usize;
        SessionScrollMetrics {
            display_offset: snap.display_offset,
            history_size: snap.history_size,
            screen_rows,
            abs_top_line: snap.abs_top_line,
            total_lines: snap.history_size.saturating_add(screen_rows),
            generation: snap.generation,
        }
    }

    /// Ensures monotonic `abs_line` is visible in the viewport (vertically centering it when
    /// currently outside visible rows) and publishes a fresh snapshot if scrolled.
    pub fn scroll_to_abs_line(&self, abs_line: u64) -> bool {
        self.with_engine(|engine| engine.scroll_to_abs_line(abs_line))
    }

    /// Sets the scrollback `display_offset` directly (`0` = live bottom) and publishes a
    /// fresh snapshot if changed.
    pub fn set_scroll_offset(&self, display_offset: usize) -> bool {
        self.with_engine(|engine| engine.set_display_offset(display_offset))
    }

    /// Selects all retained scrollback history and live screen lines.
    pub fn select_all(&self) {
        self.with_engine(TerminalEngine::select_all);
    }

    /// Jumps the viewport up to the previous retained OSC 133 prompt mark.
    pub fn jump_to_prev_prompt(&self) -> PromptJumpOutcome {
        self.with_engine(TerminalEngine::jump_to_prev_prompt)
    }

    /// Jumps the viewport down to the next retained OSC 133 prompt mark (or live bottom).
    pub fn jump_to_next_prompt(&self) -> PromptJumpOutcome {
        self.with_engine(TerminalEngine::jump_to_next_prompt)
    }

    /// Selects the text range of the last completed OSC 133 command block's output (`C..D`).
    pub fn select_last_output(&self) -> SelectOutputOutcome {
        self.with_engine(TerminalEngine::select_last_output)
    }

    /// Returns `(block_id, output_text)` for the last completed OSC 133 command block.
    pub fn last_completed_output(&self) -> Option<(CommandBlockId, String)> {
        self.with_engine(|engine| engine.last_completed_output())
    }

    /// Returns `(block_id, command_text)` for the last executed OSC 133 command block.
    pub fn last_executed_command(&self) -> Option<(CommandBlockId, String)> {
        self.with_engine(|engine| engine.last_executed_command())
    }

    /// Lock-free read of the latest published [`MinimapSnapshot`], if minimap publication
    /// has been primed for this session (`None` when Standard scrollbar mode is active).
    #[inline]
    pub fn latest_minimap(&self) -> Option<Arc<MinimapSnapshot>> {
        if self.shared.snapshot_stale.load(Ordering::Acquire) {
            self.sync_if_stale_under_lock();
        }
        self.shared
            .latest_minimap
            .load()
            .as_ref()
            .as_ref()
            .map(|published| Arc::clone(&published.snapshot))
    }

    /// Configures background lock-free minimap publication bucket budget (`0` disables
    /// background sampling and clears any published minimap snapshot).
    pub fn set_minimap_buckets(&self, max_buckets: usize) {
        let next = if max_buckets == 0 {
            0
        } else {
            max_buckets.clamp(1, MAX_MINIMAP_BUCKETS)
        };
        let prev = self
            .shared
            .minimap_requested_buckets
            .swap(next, Ordering::AcqRel);
        if next == 0 {
            if prev != 0 {
                self.shared.latest_minimap.store(Arc::new(None));
            }
            return;
        }
        if prev != next {
            self.shared
                .minimap_requested_hl_rev
                .store(0, Ordering::Release);
        }
    }

    /// Returns a strided [`MinimapSnapshot`] (`O(max_buckets <= 512)`), reading lock-free
    /// from `ArcSwap` whenever the published snapshot matches `max_buckets` (zero mutex
    /// contention with active VTE streams).
    pub fn sample_minimap(&self, max_buckets: usize) -> Arc<MinimapSnapshot> {
        self.sample_minimap_with_highlighter(max_buckets, None)
    }

    /// Returns a strided [`MinimapSnapshot`] incorporating an optional active [`RowHighlighter`].
    ///
    /// Serves directly from `ArcSwap` with **zero** `Mutex<TerminalEngine>` contention during
    /// `PawshWorkbench::render()` once primed; only acquires the engine mutex on cold-start,
    /// bucket-count resize, or highlighter revision change (and uses non-blocking `try_lock`
    /// for live highlighted updates so heavy VTE bursts never stall the UI thread).
    pub fn sample_minimap_with_highlighter(
        &self,
        max_buckets: usize,
        highlighter: Option<&dyn RowHighlighter>,
    ) -> Arc<MinimapSnapshot> {
        let clamped = max_buckets.clamp(1, MAX_MINIMAP_BUCKETS);
        let active_hl = highlighter.filter(|h| h.is_enabled());
        let highlight_rev = active_hl.map_or(0, |h| h.revision().max(1));

        if self.shared.snapshot_stale.load(Ordering::Acquire) {
            self.sync_if_stale_under_lock();
        }

        if self
            .shared
            .minimap_requested_buckets
            .load(Ordering::Relaxed)
            != clamped
        {
            self.shared
                .minimap_requested_buckets
                .store(clamped, Ordering::Release);
        }
        if self.shared.minimap_requested_hl_rev.load(Ordering::Relaxed) != highlight_rev {
            self.shared
                .minimap_requested_hl_rev
                .store(highlight_rev, Ordering::Release);
        }

        let published = self.shared.latest_minimap.load();
        if let Some(ref pub_mm) = **published
            && pub_mm.max_buckets == clamped
            && pub_mm.highlight_rev == highlight_rev
        {
            let cur_content_gen = self.shared.content_generation.load(Ordering::Acquire);
            let cur_prompt_rev = self.shared.prompt_marks_rev.load(Ordering::Acquire);
            if pub_mm.content_generation == cur_content_gen
                && pub_mm.prompt_marks_rev == cur_prompt_rev
            {
                return Arc::clone(&pub_mm.snapshot);
            }
            if let Some(mut eng) = self.shared.engine.try_lock() {
                let snap = eng.sample_minimap_with_highlighter(clamped, active_hl);
                let cg = eng.content_generation();
                let pr = eng.minimap_prompt_marks_revision();
                if self.shared.content_generation.load(Ordering::Relaxed) != cg {
                    self.shared.content_generation.store(cg, Ordering::Release);
                }
                if self.shared.prompt_marks_rev.load(Ordering::Relaxed) != pr {
                    self.shared.prompt_marks_rev.store(pr, Ordering::Release);
                }
                self.shared
                    .latest_minimap
                    .store(Arc::new(Some(PublishedMinimap {
                        max_buckets: clamped,
                        highlight_rev,
                        content_generation: cg,
                        prompt_marks_rev: pr,
                        snapshot: Arc::clone(&snap),
                    })));
                return snap;
            }
            return Arc::clone(&pub_mm.snapshot);
        }
        drop(published);

        self.with_engine(|engine| {
            let snap = engine.sample_minimap_with_highlighter(clamped, active_hl);
            let cg = engine.content_generation();
            let pr = engine.minimap_prompt_marks_revision();
            if self.shared.content_generation.load(Ordering::Relaxed) != cg {
                self.shared.content_generation.store(cg, Ordering::Release);
            }
            if self.shared.prompt_marks_rev.load(Ordering::Relaxed) != pr {
                self.shared.prompt_marks_rev.store(pr, Ordering::Release);
            }
            self.shared
                .latest_minimap
                .store(Arc::new(Some(PublishedMinimap {
                    max_buckets: clamped,
                    highlight_rev,
                    content_generation: cg,
                    prompt_marks_rev: pr,
                    snapshot: Arc::clone(&snap),
                })));
            snap
        })
    }

    /// Executes a high-performance console search against this session's scrollback & live grid
    /// using a lazily materialized chunked [`SearchIndex`].
    ///
    /// - Synchronizes dirty/missing pages in cooperative bounded slices (`EXTRACT_SLICE_ROWS`),
    ///   yielding whenever UI threads wait on the engine mutex so 120 Hz rendering never stalls.
    /// - Runs SIMD page scanning completely unlocked from the terminal engine.
    /// - Aborts immediately and returns `None` if `cancel.load(Relaxed) != cancel_seq`.
    pub fn search_session(
        &self,
        query: &SearchQuery,
        cancel: &AtomicU64,
        cancel_seq: u64,
    ) -> Option<SearchMatchSnapshot> {
        if cancel.load(Ordering::Relaxed) != cancel_seq {
            return None;
        }
        if query.is_empty() {
            let generation = self.latest_snapshot().generation;
            return Some(SearchMatchSnapshot::empty(query.clone(), generation));
        }

        // Validate regex syntax upfront so invalid patterns fail instantaneously without
        // touching scrollback memory or acquiring the engine mutex.
        if let Err(err) = SearchIndex::validate_query(query) {
            let generation = self.latest_snapshot().generation;
            return Some(SearchMatchSnapshot {
                query: query.clone(),
                matches: Arc::from([]),
                active_index: None,
                capped: false,
                generation,
                error: Some(err),
            });
        }

        let mut index_guard = self.shared.search_index.lock();
        let index = index_guard.get_or_insert_with(SearchIndex::new);

        // Cooperatively synchronize missing/tail pages in bounded slices while yielding to UI.
        loop {
            if cancel.load(Ordering::Relaxed) != cancel_seq {
                return None;
            }
            if self.shared.ui_waiting.load(Ordering::Acquire) > 0 {
                std::thread::yield_now();
                continue;
            }
            let done = {
                let engine = self.shared.engine.lock();
                index.sync_slice_from_engine(&engine, EXTRACT_SLICE_ROWS)
            };
            if done {
                break;
            }
            if self.shared.ui_waiting.load(Ordering::Acquire) > 0 {
                std::thread::yield_now();
            }
        }

        // Execute SIMD search completely unlocked from the terminal engine.
        index.execute_query(query, cancel, cancel_seq)
    }

    /// Drops the lazily materialized per-session [`SearchIndex`], freeing all cached search pages.
    pub fn clear_search_cache(&self) {
        *self.shared.search_index.lock() = None;
    }

    /// Enqueues raw wire bytes to the underlying transport in strict FIFO order without ever
    /// blocking the calling thread (safe on the GPUI UI thread even for multi-megabyte pastes).
    #[inline]
    pub fn write_bytes(&self, data: Vec<u8>) {
        self.shared.enqueue_write(data);
    }

    /// Zero-allocation slice write for small interactive keystrokes and control replies,
    /// taking the zero-hop local PTY fast path when no prior commands are queued or in-flight.
    #[inline]
    pub fn write_slice(&self, data: &[u8]) {
        self.shared.enqueue_write_slice(data);
    }

    /// Streams raw wire bytes in bounded [`MAX_WRITE_CHUNK_BYTES`] slices with direct async
    /// backpressure when the bounded command channel is saturated, preserving strict FIFO order
    /// with concurrent [`Self::write_bytes`] calls.
    pub async fn write_bytes_async(&self, data: Vec<u8>) -> Result<(), TransportError> {
        if data.is_empty() {
            return Ok(());
        }
        if self.shared.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }

        let bytes = Bytes::from(data);
        let max_backlog = self
            .shared
            .cmd_capacity
            .saturating_mul(MAX_WRITE_CHUNK_BYTES);
        let mut offset = 0usize;
        let mut close_rx = self.shared.close_tx.subscribe();

        while offset < bytes.len() {
            if self.shared.closed.load(Ordering::Acquire) || *close_rx.borrow() {
                return Err(TransportError::Closed);
            }

            let space_notified = self.shared.pending_space_notify.notified();
            tokio::pin!(space_notified);
            space_notified.as_mut().enable();

            let mut pushed = false;
            let mut notify_drainer = false;
            {
                let mut q = self.shared.pending_cmds.lock();
                if q.queued_bytes < max_backlog {
                    let end = (offset + MAX_WRITE_CHUNK_BYTES).min(bytes.len());
                    let chunk = bytes.slice(offset..end);
                    if q.items.is_empty() && !q.draining {
                        self.shared.in_flight_cmds.fetch_add(1, Ordering::AcqRel);
                        match self.shared.cmd_tx.try_send(TransportCommand::Write(chunk)) {
                            Ok(()) => {
                                offset = end;
                                pushed = true;
                            }
                            Err(mpsc::error::TrySendError::Full(TransportCommand::Write(
                                full_chunk,
                            ))) => {
                                self.shared.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                                q.queued_bytes = q.queued_bytes.saturating_add(full_chunk.len());
                                q.items.push_back(PendingCommandItem::Write {
                                    data: full_chunk,
                                    offset: 0,
                                });
                                offset = end;
                                pushed = true;
                                notify_drainer = true;
                            }
                            Err(
                                mpsc::error::TrySendError::Closed(_)
                                | mpsc::error::TrySendError::Full(TransportCommand::Resize(_)),
                            ) => {
                                self.shared.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                                return Err(TransportError::Closed);
                            }
                        }
                    } else {
                        q.queued_bytes = q.queued_bytes.saturating_add(chunk.len());
                        q.items.push_back(PendingCommandItem::Write {
                            data: chunk,
                            offset: 0,
                        });
                        offset = end;
                        pushed = true;
                        notify_drainer = true;
                    }
                }
            }

            if notify_drainer {
                self.shared.pending_cmd_notify.notify_one();
            }
            if !pushed {
                tokio::select! {
                    biased;
                    _ = close_rx.changed() => {
                        if *close_rx.borrow() {
                            return Err(TransportError::Closed);
                        }
                    }
                    () = space_notified => {}
                }
            }
        }
        Ok(())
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
            self.shared.enqueue_resize(size);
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
        let _ = self.cancel_active_transfer();
        // Level-triggered watch signal guarantees `run_engine_worker_loop` wakes immediately,
        // drops `streams.output_rx` (unblocking any bounded PTY reader), aborts `io_task`,
        // and runs `transport.close().await` in strict deadlock-free order.
        self.shared.clear_pending_commands();
        let _ = self.shared.close_tx.send(true);
    }

    /// Returns `true` while an in-band ZMODEM or trzsz file transfer owns this session's I/O stream.
    #[inline]
    pub fn is_transfer_active(&self) -> bool {
        self.shared.transfer_active.load(Ordering::Acquire)
    }

    /// Delivers the user's file-picker or drag-and-drop [`TransferDecision`] to the active
    /// ZMODEM/trzsz transfer matching `transfer_id`. Returns `true` if delivered.
    pub fn respond_transfer_decision(&self, transfer_id: u64, decision: TransferDecision) -> bool {
        let tx = {
            let mut slot = self.shared.transfer_decision_tx.lock();
            if slot.as_ref().is_some_and(|(id, _)| *id == transfer_id) {
                slot.take().map(|(_, tx)| tx)
            } else {
                None
            }
        };
        tx.is_some_and(|sender| sender.send(decision).is_ok())
    }

    /// Requests cancellation of any active in-band ZMODEM/trzsz transfer on this session
    /// (transmitting `ZCAN` or trzsz `#FAIL:` and releasing the hijacked stream cleanly).
    pub fn cancel_active_transfer(&self) -> bool {
        let decision_tx = self.shared.transfer_decision_tx.lock().take();
        if let Some((_, tx)) = decision_tx {
            let _ = tx.send(TransferDecision::Cancel);
        }
        let cancel_slot = self.shared.transfer_cancel_tx.lock().clone();
        if let Some((_, tx)) = cancel_slot {
            let _ = tx.send(true);
            return true;
        }
        false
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

    /// Configured bounded capacity (in commands/chunks) of the transport command channel.
    #[inline]
    pub fn command_channel_capacity(&self) -> usize {
        self.shared.cmd_capacity
    }

    /// Peak observed queue length (in commands/chunks) on the bounded command channel.
    #[inline]
    pub fn peak_command_channel_len(&self) -> usize {
        self.shared.peak_cmd_channel_len.load(Ordering::Relaxed)
    }

    /// Current bytes waiting in the non-blocking paste overflow cursor ahead of `cmd_tx`.
    #[inline]
    pub fn pending_command_bytes(&self) -> usize {
        self.shared.pending_cmds.lock().queued_bytes
    }

    /// Total number of `on_frame_dirty` notifications fired (gated by `dirty_gate` + visibility).
    #[inline]
    pub fn dirty_notifications(&self) -> u64 {
        self.shared.dirty_notifications.load(Ordering::Relaxed)
    }
}

/// Batched cross-platform foreground-process poller across multiple [`SessionWorkerHandle`]s.
///
/// On Windows, batches all local PTY sessions into a single `CreateToolhelp32Snapshot` scan
/// (decoding UTF-16 names only for actual shell descendants), falling back to per-transport
/// `foreground_process_name()` for non-local/custom transports.
pub fn poll_foreground_process_names(workers: &[&SessionWorkerHandle]) -> Vec<Option<String>> {
    if workers.is_empty() {
        return Vec::new();
    }

    #[cfg(target_os = "windows")]
    {
        let session_ids: Vec<SessionId> = workers.iter().map(|w| w.session_id()).collect();
        let local_pids = crate::pty::lookup_local_pty_pids(&session_ids);

        let mut pid_indices: Vec<usize> = Vec::new();
        let mut pid_list: Vec<u32> = Vec::new();
        for (idx, (worker, maybe_pid)) in workers.iter().zip(local_pids.iter()).enumerate() {
            if !worker.is_closed()
                && let Some(pid) = *maybe_pid
            {
                pid_indices.push(idx);
                pid_list.push(pid);
            }
        }

        let mut out: Vec<Option<String>> = vec![None; workers.len()];
        if !pid_list.is_empty() {
            let batched = crate::pty::foreground_process_names_for_pids(&pid_list);
            for (slot_idx, name) in pid_indices.into_iter().zip(batched) {
                out[slot_idx] = name;
            }
        }

        // Fall back to direct transport query for any active worker not backed by LocalPtyTransport.
        for (idx, (worker, maybe_pid)) in workers.iter().zip(local_pids.iter()).enumerate() {
            if maybe_pid.is_none() && !worker.is_closed() {
                out[idx] = worker.foreground_process_name();
            }
        }
        out
    }

    #[cfg(not(target_os = "windows"))]
    {
        workers
            .iter()
            .map(|worker| worker.foreground_process_name())
            .collect()
    }
}

async fn run_command_overflow_drainer(
    shared: Arc<WorkerShared>,
    mut close_rx: watch::Receiver<bool>,
) {
    loop {
        if shared.closed.load(Ordering::Acquire) || *close_rx.borrow() {
            shared.clear_pending_commands();
            break;
        }

        let notified = shared.pending_cmd_notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        let next_cmd = {
            let mut q = shared.pending_cmds.lock();
            if let Some(cmd) = q.pop_next_chunk(MAX_WRITE_CHUNK_BYTES) {
                q.draining = true;
                Some((cmd, InFlightCmdGuard::enter(&shared.in_flight_cmds)))
            } else {
                q.draining = false;
                None
            }
        };

        if let Some((cmd, in_flight_guard)) = next_cmd {
            let permit = loop {
                tokio::select! {
                    biased;
                    _ = close_rx.changed() => {
                        if *close_rx.borrow() {
                            break None;
                        }
                    }
                    res = shared.cmd_tx.reserve() => break res.ok(),
                }
            };
            if let Some(permit) = permit {
                permit.send(cmd);
                // Ownership of the in-flight slot transfers to `run_transport_io_pump`.
                in_flight_guard.disarm();
            } else {
                drop(in_flight_guard);
                shared.clear_pending_commands();
                break;
            }
            shared.pending_space_notify.notify_waiters();
        } else {
            shared.pending_space_notify.notify_waiters();
            tokio::select! {
                biased;
                _ = close_rx.changed() => {
                    if *close_rx.borrow() {
                        shared.clear_pending_commands();
                        break;
                    }
                }
                () = notified => {}
            }
        }
    }
}

async fn run_transport_io_pump(
    mut transport_rx: watch::Receiver<Option<Arc<dyn SessionTransport>>>,
    mut cmd_rx: mpsc::Receiver<TransportCommand>,
    shared: Arc<WorkerShared>,
    mut close_rx: watch::Receiver<bool>,
) {
    let mut write_buf: Vec<u8> = Vec::with_capacity(1024);

    loop {
        if shared.closed.load(Ordering::Acquire) || *close_rx.borrow() {
            break;
        }

        let cmd = tokio::select! {
            biased;
            _ = close_rx.changed() => {
                if *close_rx.borrow() {
                    break;
                }
                continue;
            }
            maybe_cmd = cmd_rx.recv() => match maybe_cmd {
                Some(c) => c,
                None => break,
            }
        };
        let mut in_flight_guard = InFlightCmdGuard::adopt(&shared.in_flight_cmds);

        // Track bounded command channel high-water mark (current item + remaining queued items).
        let queued = cmd_rx.len().saturating_add(1).min(shared.cmd_capacity);
        shared
            .peak_cmd_channel_len
            .fetch_max(queued, Ordering::Relaxed);

        // Mark current transport snapshot as seen before dispatching so `transport_rx.changed()`
        // cancels any hung write/resize immediately on `replace_transport`.
        let transport = transport_rx.borrow_and_update().clone();
        let Some(transport) = transport else {
            // Transport is currently disconnected or mid-reconnect; skip stale writes
            // (new transport starts with the latest engine dimensions automatically).
            continue;
        };

        match cmd {
            TransportCommand::Write(first) => {
                let mut pending_resize: Option<TerminalSize> = None;
                let mut coalesced = false;

                // Coalesce immediately queued consecutive writes while preserving resize order.
                // Avoid copying single-write keystrokes into `write_buf` when no second write waits.
                while if coalesced {
                    write_buf.len() < 64 * 1024
                } else {
                    first.len() < 64 * 1024
                } {
                    match cmd_rx.try_recv() {
                        Ok(TransportCommand::Write(more)) => {
                            in_flight_guard.add_adopted(1);
                            if !coalesced {
                                write_buf.clear();
                                write_buf.extend_from_slice(&first);
                                coalesced = true;
                            }
                            write_buf.extend_from_slice(&more);
                        }
                        Ok(TransportCommand::Resize(sz)) => {
                            in_flight_guard.add_adopted(1);
                            pending_resize = Some(sz);
                            break;
                        }
                        Err(_) => break,
                    }
                }

                let payload: &[u8] = if coalesced { &write_buf } else { &first };
                let aborted = tokio::select! {
                    biased;
                    _ = close_rx.changed() => *close_rx.borrow(),
                    _ = transport_rx.changed() => false,
                    res = transport.write(payload) => {
                        if let Err(err) = res
                            && !matches!(err, TransportError::Closed)
                            && !shared.closed.load(Ordering::Acquire)
                        {
                            tracing::warn!(session_id = %shared.session_id, %err, "transport write failed");
                        }
                        false
                    }
                };
                if aborted {
                    break;
                }
                if let Some(sz) = pending_resize {
                    let aborted = tokio::select! {
                        biased;
                        _ = close_rx.changed() => *close_rx.borrow(),
                        _ = transport_rx.changed() => false,
                        res = transport.resize(sz) => {
                            if let Err(err) = res
                                && !matches!(err, TransportError::Closed)
                                && !shared.closed.load(Ordering::Acquire)
                            {
                                tracing::warn!(session_id = %shared.session_id, cols = sz.cols, rows = sz.rows, %err, "transport resize failed");
                            }
                            false
                        }
                    };
                    if aborted {
                        break;
                    }
                }
            }
            TransportCommand::Resize(mut latest) => {
                // Coalesce rapid back-to-back resize requests to the most recent size.
                let mut pending_write: Option<Bytes> = None;
                while let Ok(next) = cmd_rx.try_recv() {
                    in_flight_guard.add_adopted(1);
                    match next {
                        TransportCommand::Resize(sz) => latest = sz,
                        TransportCommand::Write(bytes) => {
                            pending_write = Some(bytes);
                            break;
                        }
                    }
                }
                let aborted = tokio::select! {
                    biased;
                    _ = close_rx.changed() => *close_rx.borrow(),
                    _ = transport_rx.changed() => false,
                    res = transport.resize(latest) => {
                        if let Err(err) = res
                            && !matches!(err, TransportError::Closed)
                            && !shared.closed.load(Ordering::Acquire)
                        {
                            tracing::warn!(session_id = %shared.session_id, cols = latest.cols, rows = latest.rows, %err, "transport resize failed");
                        }
                        false
                    }
                };
                if aborted {
                    break;
                }
                if let Some(bytes) = pending_write {
                    let aborted = tokio::select! {
                        biased;
                        _ = close_rx.changed() => *close_rx.borrow(),
                        _ = transport_rx.changed() => false,
                        res = transport.write(&bytes) => {
                            if let Err(err) = res
                                && !matches!(err, TransportError::Closed)
                                && !shared.closed.load(Ordering::Acquire)
                            {
                                tracing::warn!(session_id = %shared.session_id, %err, "transport write failed");
                            }
                            false
                        }
                    };
                    if aborted {
                        break;
                    }
                }
            }
        }
    }
}

struct ActiveWorkerTransfer {
    wire_tx: mpsc::Sender<Bytes>,
    done_rx: oneshot::Receiver<Vec<u8>>,
    trailing_unsent: Vec<Bytes>,
}

fn start_worker_transfer(
    shared: &Arc<WorkerShared>,
    control_tx: &mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    mut detected: DetectedTransfer,
    extra_chunks: &[Bytes],
) -> ActiveWorkerTransfer {
    let transfer_id = shared.next_transfer_id.fetch_add(1, Ordering::Relaxed);
    let session_id = shared.session_id;
    let (wire_tx, wire_rx) = mpsc::channel::<Bytes>(128);
    let (decision_tx, decision_rx) = oneshot::channel::<TransferDecision>();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let (done_tx, done_rx) = oneshot::channel::<Vec<u8>>();

    for chunk in extra_chunks {
        detected.initial_wire_bytes.extend_from_slice(chunk);
    }

    *shared.transfer_decision_tx.lock() = Some((transfer_id, decision_tx));
    *shared.transfer_cancel_tx.lock() = Some((transfer_id, cancel_tx));
    shared.transfer_active.store(true, Ordering::Release);

    let write_shared = Arc::clone(shared);
    let io = ChannelTransferIo::new(
        wire_rx,
        Arc::new(move |bytes| {
            write_shared.enqueue_write_raw(bytes);
        }),
    );

    let ev_tx = control_tx.clone();
    let ctx = TransferSessionContext {
        transfer_id,
        decision_rx,
        cancel_rx,
        on_event: Arc::new(move |ev| {
            let _ = ev_tx.send((
                session_id,
                SessionControlEvent::PluginEvent(ev.into_plugin_event(session_id)),
            ));
        }),
    };

    tokio::spawn(async move {
        let leftover = run_detected_transfer(detected, io, ctx).await;
        let _ = done_tx.send(leftover);
    });

    ActiveWorkerTransfer {
        wire_tx,
        done_rx,
        trailing_unsent: Vec::new(),
    }
}

fn abort_worker_transfer(shared: &WorkerShared, active: &mut Option<ActiveWorkerTransfer>) {
    if active.take().is_some() {
        let decision_tx = shared.transfer_decision_tx.lock().take();
        if let Some((_, tx)) = decision_tx {
            let _ = tx.send(TransferDecision::Cancel);
        }
        let cancel_tx = shared.transfer_cancel_tx.lock().take();
        if let Some((_, tx)) = cancel_tx {
            let _ = tx.send(true);
        }
        shared.transfer_active.store(false, Ordering::Release);
    }
}

async fn run_engine_worker_loop(
    shared: Arc<WorkerShared>,
    mut streams: pawsh_core::TransportStreams,
    config: WorkerConfig,
    control_tx: mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    mut close_rx: watch::Receiver<bool>,
    replace_rx: &mut mpsc::UnboundedReceiver<Box<dyn SessionTransport>>,
) -> WorkerLoopOutcome {
    let session_id = shared.session_id;
    let max_burst = config.max_burst_bytes.max(4 * 1024);
    let yield_slice = config.yield_slice_bytes.max(1024);
    let coalesce_dur = Duration::from_micros(config.max_coalesce_us);

    let mut burst: Vec<Bytes> = Vec::with_capacity(64);
    let mut deferred_exit: Vec<SessionControlEvent> = Vec::new();
    let mut output_closed = false;
    let mut control_closed = false;
    let mut pending_sync_deadline: Option<Instant> = None;
    let mut transfer_detector = TransferDetector::new();
    let mut active_transfer: Option<ActiveWorkerTransfer> = None;

    loop {
        if shared.closed.load(Ordering::Acquire) || *close_rx.borrow() {
            abort_worker_transfer(&shared, &mut active_transfer);
            return WorkerLoopOutcome::Closed;
        }
        if output_closed && control_closed {
            break;
        }

        let sync_sleep = async {
            match pending_sync_deadline {
                Some(deadline) => {
                    tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
                }
                None => std::future::pending::<()>().await,
            }
        };

        let detect_deadline = if active_transfer.is_none() {
            transfer_detector.pending_deadline()
        } else {
            None
        };
        let detect_sleep = async {
            match detect_deadline {
                Some(deadline) => {
                    tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
                }
                None => std::future::pending::<()>().await,
            }
        };

        let has_active_transfer = active_transfer.is_some();
        let transfer_done_fut = async {
            if let Some(active) = active_transfer.as_mut() {
                (&mut active.done_rx).await.ok()
            } else {
                std::future::pending::<Option<Vec<u8>>>().await
            }
        };

        tokio::select! {
            biased;

            _ = close_rx.changed() => {
                if *close_rx.borrow() {
                    abort_worker_transfer(&shared, &mut active_transfer);
                    return WorkerLoopOutcome::Closed;
                }
            }

            maybe_next = replace_rx.recv() => {
                abort_worker_transfer(&shared, &mut active_transfer);
                return match maybe_next {
                    Some(next) => WorkerLoopOutcome::Replace(next),
                    None => WorkerLoopOutcome::Closed,
                };
            }

            maybe_leftover = transfer_done_fut, if has_active_transfer => {
                let unsent = active_transfer
                    .take()
                    .map_or_default(|a| a.trailing_unsent);
                let _ = shared.transfer_decision_tx.lock().take();
                let _ = shared.transfer_cancel_tx.lock().take();
                shared.transfer_active.store(false, Ordering::Release);
                transfer_detector.reset();

                let mut replay_chunks: Vec<Bytes> = Vec::new();
                if let Some(leftover) = maybe_leftover
                    && !leftover.is_empty()
                {
                    replay_chunks.push(Bytes::from(leftover));
                }
                replay_chunks.extend(unsent);
                if !replay_chunks.is_empty() {
                    let replay_bytes: usize = replay_chunks.iter().map(Bytes::len).sum();
                    pending_sync_deadline = parse_burst_and_flush(
                        &shared,
                        &replay_chunks,
                        yield_slice,
                        &control_tx,
                        session_id,
                    )
                    .await;
                    shared
                        .total_bytes_parsed
                        .fetch_add(replay_bytes as u64, Ordering::Relaxed);
                }
            }

            () = sync_sleep, if pending_sync_deadline.is_some() => {
                pending_sync_deadline = None;
                flush_and_publish_engine_state(&shared, &control_tx, session_id, true);
            }

            () = detect_sleep, if detect_deadline.is_some() => {
                let flushed = transfer_detector.flush_expired(Instant::now());
                if !flushed.is_empty() {
                    let flushed_len = flushed.len();
                    let slice = [Bytes::from(flushed)];
                    pending_sync_deadline = parse_burst_and_flush(
                        &shared,
                        &slice,
                        yield_slice,
                        &control_tx,
                        session_id,
                    )
                    .await;
                    shared
                        .total_bytes_parsed
                        .fetch_add(flushed_len as u64, Ordering::Relaxed);
                }
            }

            maybe_ctrl = streams.control_rx.recv(), if !control_closed => {
                if let Some(ev) = maybe_ctrl {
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
                        SessionControlEvent::StateChanged(_)
                        | SessionControlEvent::TitleChanged(_)
                        | SessionControlEvent::CwdChanged(_)
                        | SessionControlEvent::CommandBlockChanged { .. }
                        | SessionControlEvent::Bell
                        | SessionControlEvent::BackgroundActivity
                        | SessionControlEvent::ClipboardStore(_)
                        | SessionControlEvent::Notice(_)
                        | SessionControlEvent::PluginEvent(_)
                        | SessionControlEvent::Error(_) => {
                            let _ = control_tx.send((session_id, ev));
                        }
                    }
                } else {
                    control_closed = true;
                    if output_closed {
                        break;
                    }
                }
            }

            maybe_chunk = streams.output_rx.recv(), if !output_closed => {
                let Some(first) = maybe_chunk else {
                    output_closed = true;
                    abort_worker_transfer(&shared, &mut active_transfer);
                    let remaining_cand = transfer_detector.flush_expired(Instant::now() + Duration::from_secs(60));
                    if !remaining_cand.is_empty() {
                        let slice = [Bytes::from(remaining_cand)];
                        let _ = parse_burst_and_flush(&shared, &slice, yield_slice, &control_tx, session_id).await;
                    }
                    // Flush any deferred Exited / Disconnected events now that output EOF arrived.
                    for ev in std::mem::take(&mut deferred_exit) {
                        let _ = control_tx.send((session_id, ev));
                    }
                    if control_closed {
                        break;
                    }
                    continue;
                };

                // When an active ZMODEM/trzsz transfer owns the byte stream, route incoming wire
                // bytes straight to the background transfer worker and pause normal grid updates!
                if let Some(active) = active_transfer.as_mut() {
                    let mut pending = Some(first);
                    while let Some(chunk) = pending.take() {
                        tokio::select! {
                            biased;
                            _ = close_rx.changed() => {
                                if *close_rx.borrow() {
                                    abort_worker_transfer(&shared, &mut active_transfer);
                                    return WorkerLoopOutcome::Closed;
                                }
                            }
                            res = active.wire_tx.send(chunk) => {
                                if let Err(mpsc::error::SendError(unsent)) = res {
                                    active.trailing_unsent.push(unsent);
                                    break;
                                }
                            }
                        }
                        if let Ok(more) = streams.output_rx.try_recv() {
                            pending = Some(more);
                        }
                    }
                    continue;
                }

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

                // Phase 2: Adaptive coalescing — ONLY wait up to `max_coalesce_us` during genuine
                // primary-screen bulk output floods without pending terminal queries or frame
                // boundaries. Never delay alternate-screen TUI redraws (e.g. Neovim `j`/`k` scroll
                // + OSC 10 queries), where a `tokio::time::timeout(1.5ms)` on Windows' default
                // 15.625 ms timer tick causes 6–15.6 ms tail latency and VSync frame misses!
                let in_alt_screen = (shared.mode_flags.load(Ordering::Acquire)
                    & TerminalModeFlags::ALT_SCREEN.bits())
                    != 0;
                if !in_alt_screen
                    && (burst.len() >= COALESCE_MIN_CHUNKS || burst_bytes >= COALESCE_MIN_BYTES)
                    && burst_bytes < max_burst
                    && !coalesce_dur.is_zero()
                    && !burst_needs_immediate_flush(&burst)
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

                // SIMD fast-path: skip transfer detector copies completely when no `*` or `:` appears.
                let fast_bypass = transfer_detector.is_idle()
                    && burst.iter().all(|c| transfer_detector.can_bypass_fast(c));
                if fast_bypass {
                    pending_sync_deadline = parse_burst_and_flush(
                        &shared,
                        &burst,
                        yield_slice,
                        &control_tx,
                        session_id,
                    )
                    .await;
                    shared
                        .total_bytes_parsed
                        .fetch_add(burst_bytes as u64, Ordering::Relaxed);
                } else {
                    let now = Instant::now();
                    let mut passthrough_burst: Vec<Bytes> = Vec::with_capacity(burst.len());
                    let mut parsed_bytes = 0usize;
                    let mut detected_trigger: Option<(DetectedTransfer, usize)> = None;
                    for (idx, chunk) in burst.iter().enumerate() {
                        let res = transfer_detector.feed(chunk, now);
                        if !res.passthrough.is_empty() {
                            parsed_bytes += res.passthrough.len();
                            passthrough_burst.push(Bytes::from(res.passthrough));
                        }
                        if let Some(detected) = res.detected {
                            detected_trigger = Some((detected, idx + 1));
                            break;
                        }
                    }
                    if !passthrough_burst.is_empty() {
                        pending_sync_deadline = parse_burst_and_flush(
                            &shared,
                            &passthrough_burst,
                            yield_slice,
                            &control_tx,
                            session_id,
                        )
                        .await;
                        shared
                            .total_bytes_parsed
                            .fetch_add(parsed_bytes as u64, Ordering::Relaxed);
                    }
                    if let Some((detected, next_chunk_idx)) = detected_trigger {
                        let extra = if next_chunk_idx < burst.len() {
                            &burst[next_chunk_idx..]
                        } else {
                            &[]
                        };
                        active_transfer = Some(start_worker_transfer(
                            &shared,
                            &control_tx,
                            detected,
                            extra,
                        ));
                    }
                }

                // Edge-triggered background output hint: fires at most ONCE per hidden period
                // and incurs zero work when visible or when `ON_OUTPUT_BURST` has no subscribers.
                if active_transfer.is_none()
                    && !shared.is_visible.load(Ordering::Acquire)
                    && (shared.active_hooks.load(Ordering::Relaxed) & HOOK_ON_OUTPUT_BURST_BIT) != 0
                    && !shared
                        .background_activity_latched
                        .swap(true, Ordering::AcqRel)
                {
                    let _ = control_tx.send((session_id, SessionControlEvent::BackgroundActivity));
                }

                if output_closed {
                    abort_worker_transfer(&shared, &mut active_transfer);
                    if pending_sync_deadline.take().is_some() {
                        flush_and_publish_engine_state(&shared, &control_tx, session_id, true);
                    }
                    for ev in std::mem::take(&mut deferred_exit) {
                        let _ = control_tx.send((session_id, ev));
                    }
                    if control_closed {
                        break;
                    }
                }
            }
        }
    }

    abort_worker_transfer(&shared, &mut active_transfer);
    // Flush any pending DEC 2026 sync buffer and deferred exit signals on natural stream EOF.
    if pending_sync_deadline.is_some() {
        flush_and_publish_engine_state(&shared, &control_tx, session_id, true);
    }
    for ev in deferred_exit {
        let _ = control_tx.send((session_id, ev));
    }
    WorkerLoopOutcome::StreamsEnded
}

/// Returns `true` when any chunk in `burst` contains an interactive terminal query or
/// frame-completion escape sequence that must be parsed and answered immediately rather than
/// waiting in Phase 2 adaptive coalescing (OSC 4/10/11/12/52 queries `ESC ] ...;?`, CSI
/// DA/DSR/DECRQM/XTWINOPS/Kitty-keyboard queries, Kitty APC / DCS queries, DEC 2026 ESU
/// `\x1b[?2026l`, or alt-screen enter `\x1b[?1049h` / `\x1b[?1047h` / `\x1b[?47h`).
fn burst_needs_immediate_flush(burst: &[Bytes]) -> bool {
    burst.iter().any(|chunk| chunk_needs_immediate_flush(chunk))
}

fn chunk_needs_immediate_flush(chunk: &[u8]) -> bool {
    let mut i = 0usize;
    while let Some(rel) = memchr::memchr(0x1b, &chunk[i..]) {
        let esc = i + rel;
        let Some(&next) = chunk.get(esc + 1) else {
            // Trailing ESC may introduce a query split across pipe reads; flush immediately.
            return true;
        };
        match next {
            b']' => {
                // OSC: inspect up to BEL / ST terminator for `;?` queries (OSC 4/10/11/12/52).
                let rest = &chunk[esc + 2..];
                let mut j = 0usize;
                let mut saw_terminator = false;
                while j < rest.len() {
                    let b = rest[j];
                    if b == 0x07 {
                        saw_terminator = true;
                        break;
                    }
                    if b == 0x1b && rest.get(j + 1) == Some(&b'\\') {
                        saw_terminator = true;
                        break;
                    }
                    if b == b';' && rest.get(j + 1) == Some(&b'?') {
                        return true;
                    }
                    j += 1;
                }
                if !saw_terminator && rest.len() <= 32 {
                    return true;
                }
                i = esc + 2 + j;
            }
            b'_' | b'P' => {
                // Kitty graphics APC (`ESC _`) or DCS (`ESC P`, e.g. XTGETTCAP / DECRQSS).
                return true;
            }
            b'[' => {
                // CSI: scan parameter bytes (0x30..=0x3f) and intermediate bytes (0x20..=0x2f)
                // until final byte (0x40..=0x7e). Standard SGR (`\x1b[38;2;...m`) and cursor moves
                // fall straight through so primary-screen colored log floods still coalesce cleanly.
                let rest = &chunk[esc + 2..];
                let mut j = 0usize;
                while j < rest.len() && (0x20..=0x3f).contains(&rest[j]) {
                    j += 1;
                }
                let Some(&final_byte) = rest.get(j) else {
                    return true;
                };
                let params = &rest[..j];
                let is_query_or_boundary = match final_byte {
                    b'c' | b'n' | b't' | b'u' => true,
                    b'p' => params.ends_with(b"$"),
                    b'm' => params.starts_with(b"?"),
                    b'l' => matches!(params, b"?2026" | b"?1049" | b"?1047" | b"?47"),
                    b'h' => matches!(params, b"?1049" | b"?1047" | b"?47"),
                    _ => false,
                };
                if is_query_or_boundary {
                    return true;
                }
                i = esc + 2 + j + 1;
            }
            _ => {
                i = esc + 2;
            }
        }
    }
    false
}

struct FlushedEngineState {
    snap: Option<Arc<TerminalSnapshot>>,
    sync_deadline: Option<Instant>,
    #[allow(
        clippy::option_option,
        reason = "tri-state: None = unchanged, Some(None) = title cleared, Some(Some(t)) = new title"
    )]
    title_change: Option<Option<String>>,
    bell: bool,
    cwd_change: Option<String>,
    block_events: Vec<(CommandBlockId, pawsh_core::Osc133Marker)>,
    clipboard_store: Option<String>,
    clipboard_loads: Vec<ClipboardLoadRequest>,
    progress_change: Option<TerminalProgress>,
    notifications: Vec<pawsh_core::TerminalNotification>,
    captured_prompt_commands: Vec<CapturedPromptCommand>,
}

fn drain_and_sync_engine_locked(
    eng: &mut TerminalEngine,
    shared: &WorkerShared,
    force_sync_flush: bool,
) -> FlushedEngineState {
    if force_sync_flush {
        let _ = eng.force_flush_sync_update();
    } else if eng.is_sync_update_active() {
        let _ = eng.flush_expired_sync_update(Instant::now());
    }
    // Dispatch synchronous terminal query replies (OSC 4/10/11/12, DSR/CPR, DA1/DA2, DECRQM,
    // XTWINOPS, Kitty queries) IMMEDIATELY before prompt/image/minimap/snapshot materialization
    // so TUI roundtrips (like Neovim's OSC 10 redraw probe) never wait behind render-prep work.
    let pty_writes = eng.take_pty_writes();
    for reply in &pty_writes {
        shared.enqueue_write_slice(reply);
    }

    let sync_deadline = eng.sync_update_deadline();
    let title_change = eng.take_title_change();
    let bell = eng.take_bell();
    let cwd_change = eng.take_cwd_change();
    let block_events = eng.take_block_events();
    let clipboard_store = eng.take_clipboard_store();
    let clipboard_loads = eng.take_clipboard_loads();
    let progress_change = eng.take_progress_change();
    let notifications = eng.take_notifications();
    let captured_prompt_commands = eng.take_captured_prompt_commands();

    // Hidden background tabs defer snapshot/image/prompt materialization until re-shown or queried,
    // while still draining all control events, PTY replies, and lock-free mode mirrors immediately.
    let snap = if sync_deadline.is_some() {
        None
    } else if shared.is_visible.load(Ordering::Acquire) {
        shared.snapshot_stale.store(false, Ordering::Release);
        shared.sync_prompt_if_subscribed(eng);
        shared.sync_visible_images(eng);
        shared.sync_minimap_if_requested(eng);
        Some(eng.sync_snapshot())
    } else {
        shared.snapshot_stale.store(true, Ordering::Release);
        None
    };
    shared.sync_mode_atomics(eng);

    FlushedEngineState {
        snap,
        sync_deadline,
        title_change,
        bell,
        cwd_change,
        block_events,
        clipboard_store,
        clipboard_loads,
        progress_change,
        notifications,
        captured_prompt_commands,
    }
}

fn dispatch_flushed_engine_state(
    flushed: FlushedEngineState,
    shared: &WorkerShared,
    control_tx: &mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    session_id: SessionId,
) -> Option<Instant> {
    if let Some(snap) = flushed.snap {
        shared.sync_os_cwd_if_subscribed();
        shared.publish_and_maybe_notify(snap);
    }

    if let Some(Some(new_title)) = flushed.title_change {
        let _ = control_tx.send((session_id, SessionControlEvent::TitleChanged(new_title)));
    }
    if flushed.bell {
        let _ = control_tx.send((session_id, SessionControlEvent::Bell));
    }
    if let Some(clip) = flushed.clipboard_store {
        let _ = control_tx.send((session_id, SessionControlEvent::ClipboardStore(clip)));
    }
    for req in flushed.clipboard_loads {
        let ev = TerminalProtocolEvent::ClipboardLoad(req).into_plugin_event(session_id);
        let _ = control_tx.send((session_id, SessionControlEvent::PluginEvent(ev)));
    }
    if let Some(progress) = flushed.progress_change {
        let ev = TerminalProtocolEvent::ProgressChanged(progress).into_plugin_event(session_id);
        let _ = control_tx.send((session_id, SessionControlEvent::PluginEvent(ev)));
    }
    for notif in flushed.notifications {
        let ev = TerminalProtocolEvent::Notification(notif).into_plugin_event(session_id);
        let _ = control_tx.send((session_id, SessionControlEvent::PluginEvent(ev)));
    }
    for captured in flushed.captured_prompt_commands {
        let ev =
            TerminalProtocolEvent::PromptCommandSubmitted(captured).into_plugin_event(session_id);
        let _ = control_tx.send((session_id, SessionControlEvent::PluginEvent(ev)));
    }
    if let Some(new_cwd) = flushed.cwd_change {
        let _ = control_tx.send((session_id, SessionControlEvent::CwdChanged(new_cwd)));
    }
    for (block_id, marker) in flushed.block_events {
        let _ = control_tx.send((
            session_id,
            SessionControlEvent::CommandBlockChanged { block_id, marker },
        ));
    }

    flushed.sync_deadline
}

fn flush_and_publish_engine_state(
    shared: &WorkerShared,
    control_tx: &mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    session_id: SessionId,
    force_sync_flush: bool,
) -> Option<Instant> {
    let flushed = {
        let mut eng = shared.engine.lock();
        drain_and_sync_engine_locked(&mut eng, shared, force_sync_flush)
    };
    dispatch_flushed_engine_state(flushed, shared, control_tx, session_id)
}

async fn parse_burst_and_flush(
    shared: &WorkerShared,
    burst: &[Bytes],
    yield_slice: usize,
    control_tx: &mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    session_id: SessionId,
) -> Option<Instant> {
    let mut chunk_idx = 0usize;
    let mut offset = 0usize;

    while chunk_idx < burst.len() {
        if shared.ui_waiting.load(Ordering::Acquire) > 0 {
            tokio::task::yield_now().await;
        }

        let mut slice_budget = yield_slice;
        let final_flushed = {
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

            if chunk_idx >= burst.len() {
                // Final slice: drain side-effects and sync snapshot under the exact same lock!
                Some(drain_and_sync_engine_locked(&mut eng, shared, false))
            } else {
                // Intermediate slice of a large burst: flush any synchronous query replies
                // immediately so OSC/DSR/DA probes never wait for subsequent yield slices.
                let interim_replies = eng.take_pty_writes();
                for reply in &interim_replies {
                    shared.enqueue_write_slice(reply);
                }
                shared.sync_mode_atomics(&eng);
                None
            }
        };

        if let Some(flushed) = final_flushed {
            return dispatch_flushed_engine_state(flushed, shared, control_tx, session_id);
        }

        if shared.ui_waiting.load(Ordering::Acquire) > 0 {
            tokio::task::yield_now().await;
        }
    }

    flush_and_publish_engine_state(shared, control_tx, session_id, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use pawsh_core::{
        CommandBlockState, DEFAULT_OUTPUT_CHANNEL_CAPACITY, LocalShellConfig, Osc133Marker,
        SessionNotice, SessionTarget, TransportStreams,
    };

    struct MockTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
        writes: Arc<Mutex<Vec<Vec<u8>>>>,
        resizes: Arc<Mutex<Vec<TerminalSize>>>,
        closed: Arc<AtomicBool>,
        fg_process: Arc<Mutex<Option<String>>>,
    }

    struct MockTransportHandle {
        transport: Box<MockTransport>,
        out_tx: mpsc::Sender<Bytes>,
        ctrl_tx: mpsc::UnboundedSender<SessionControlEvent>,
        writes: Arc<Mutex<Vec<Vec<u8>>>>,
        resizes: Arc<Mutex<Vec<TerminalSize>>>,
        closed: Arc<AtomicBool>,
        fg_process: Arc<Mutex<Option<String>>>,
    }

    impl MockTransportHandle {
        fn new(session_id: SessionId) -> Self {
            let (out_tx, out_rx) = mpsc::channel(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
            let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
            let writes = Arc::new(Mutex::new(Vec::new()));
            let resizes = Arc::new(Mutex::new(Vec::new()));
            let closed = Arc::new(AtomicBool::new(false));
            let fg_process = Arc::new(Mutex::new(None));
            let transport = Box::new(MockTransport {
                session_id,
                target: SessionTarget::local(&LocalShellConfig::default()),
                out_rx: Mutex::new(Some(out_rx)),
                ctrl_rx: Mutex::new(Some(ctrl_rx)),
                writes: Arc::clone(&writes),
                resizes: Arc::clone(&resizes),
                closed: Arc::clone(&closed),
                fg_process: Arc::clone(&fg_process),
            });
            Self {
                transport,
                out_tx,
                ctrl_tx,
                writes,
                resizes,
                closed,
                fg_process,
            }
        }
    }

    #[async_trait]
    impl SessionTransport for MockTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }

        fn target(&self) -> &SessionTarget {
            &self.target
        }

        async fn start(
            &mut self,
            initial_size: TerminalSize,
        ) -> Result<TransportStreams, TransportError> {
            self.resizes.lock().push(initial_size);
            let output_rx = self.out_rx.lock().take().ok_or(TransportError::Closed)?;
            let control_rx = self.ctrl_rx.lock().take().ok_or(TransportError::Closed)?;
            Ok(TransportStreams {
                output_rx,
                control_rx,
            })
        }

        async fn write(&self, data: &[u8]) -> Result<(), TransportError> {
            self.writes.lock().push(data.to_vec());
            Ok(())
        }

        async fn resize(&self, size: TerminalSize) -> Result<(), TransportError> {
            self.resizes.lock().push(size);
            Ok(())
        }

        async fn close(&self) -> Result<(), TransportError> {
            self.closed.store(true, Ordering::Release);
            Ok(())
        }

        fn foreground_process_name(&self) -> Option<String> {
            self.fg_process.lock().clone()
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_replace_transport_preserves_scrollback_blocks_and_cwd_across_swap() {
        let sid = SessionId::new();
        let MockTransportHandle {
            transport: t1,
            out_tx: out1,
            ctrl_tx: ctrl1,
            closed: closed1,
            ..
        } = MockTransportHandle::new(sid);
        let (event_tx, mut event_rx) = mpsc::unbounded_channel();

        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            t1,
            WorkerConfig {
                initial_size: TerminalSize::new(80, 12),
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            event_tx,
        );

        let _ = ctrl1.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));
        let _ = ctrl1.send(SessionControlEvent::Notice(SessionNotice::info(
            "initial-notice",
            1500,
        )));

        // Stream OSC 7 + 30 lines of scrollback + a full OSC 133 command block on transport #1.
        let mut payload = String::from("\x1b]7;file://prod/var/log/app\x07");
        for i in 0..25 {
            let _ = std::fmt::Write::write_fmt(
                &mut payload,
                format_args!("before-reconnect-line-{i:02}\r\n"),
            );
        }
        payload.push_str(
            "\x1b]133;A\x07$ \x1b]133;B\x07uname -a\r\n\x1b]133;C\x07Linux prod 6.8\r\nsecond-out\r\n\x1b]133;D;0\x07",
        );
        out1.send(Bytes::from(payload)).await.unwrap();

        // Wait until Notice, CwdChanged, and CommandFinished arrive on control channel.
        let mut saw_notice = false;
        let mut saw_cwd = false;
        let mut saw_finished = false;
        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);
        while !(saw_notice && saw_cwd && saw_finished) {
            tokio::select! {
                () = &mut deadline => panic!("timed out waiting for t1 events"),
                ev = event_rx.recv() => match ev {
                    Some((_, SessionControlEvent::Notice(n))) if n.message == "initial-notice" => {
                        saw_notice = true;
                    }
                    Some((_, SessionControlEvent::CwdChanged(c))) if c == "/var/log/app" => {
                        saw_cwd = true;
                    }
                    Some((_, SessionControlEvent::CommandBlockChanged {
                        marker: Osc133Marker::CommandFinished { exit_code: Some(0) },
                        ..
                    })) => {
                        saw_finished = true;
                    }
                    Some(_) => {}
                    None => break,
                }
            }
        }

        // Verify worker query/collapse APIs before disconnect.
        assert_eq!(worker.cwd().as_deref(), Some("/var/log/app"));
        let blocks_before = worker.command_blocks();
        assert_eq!(blocks_before.len(), 1);
        let b0 = blocks_before[0].id;
        assert_eq!(
            worker.extract_block_command(b0).as_deref(),
            Some("uname -a")
        );
        assert_eq!(
            worker.extract_block_output(b0).as_deref(),
            Some("Linux prod 6.8\nsecond-out")
        );
        assert!(worker.toggle_block_collapsed(b0));
        assert!(worker.latest_snapshot().visible_blocks[0].collapsed);
        assert!(worker.set_block_collapsed(b0, false));
        let history_before = worker.latest_snapshot().history_size;
        assert!(history_before >= 15);

        // Simulate abrupt transport #1 disconnect (streams drop).
        let _ = ctrl1.send(SessionControlEvent::StateChanged(
            ConnectionState::Disconnected {
                reason: Some("sleep wake".to_string()),
            },
        ));
        drop(out1);
        drop(ctrl1);

        // Wait for Disconnected notification; worker must NOT be closed so reconnect can attach.
        let deadline2 = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline2);
        loop {
            tokio::select! {
                () = &mut deadline2 => panic!("timed out waiting for Disconnected"),
                ev = event_rx.recv() => match ev {
                    Some((_, SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. }))) => break,
                    Some(_) => {}
                    None => panic!("event_rx closed prematurely"),
                }
            }
        }
        assert!(!worker.is_closed());

        // Resize while disconnected, then attach replacement transport #2.
        worker.resize(TerminalSize::new(100, 20));
        let MockTransportHandle {
            transport: t2,
            out_tx: out2,
            ctrl_tx: ctrl2,
            writes: writes2,
            resizes: resizes2,
            ..
        } = MockTransportHandle::new(sid);
        worker
            .replace_transport(t2)
            .expect("replace_transport after disconnect must succeed");

        let _ = ctrl2.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));
        out2.send(Bytes::from("\x1b]133;A\x07$ \x1b]133;B\x07git st"))
            .await
            .unwrap();

        let deadline3 = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline3);
        loop {
            tokio::select! {
                () = &mut deadline3 => panic!("timed out waiting for t2 block marker"),
                ev = event_rx.recv() => match ev {
                    Some((_, SessionControlEvent::CommandBlockChanged {
                        marker: Osc133Marker::CommandStart,
                        ..
                    })) | None => break,
                    Some(_) => {}
                }
            }
        }

        // Verify 100% of scrollback, previous command blocks, CWD, and active line survived!
        assert!(
            closed1.load(Ordering::Acquire),
            "old transport must be closed"
        );
        assert_eq!(
            resizes2.lock().first().copied(),
            Some(TerminalSize::new(100, 20))
        );
        assert_eq!(worker.cwd().as_deref(), Some("/var/log/app"));
        assert_eq!(worker.active_line_before_cursor(), "git st");
        let blocks_after = worker.command_blocks();
        assert_eq!(blocks_after.len(), 2);
        assert_eq!(blocks_after[0].id, b0);
        assert_eq!(
            blocks_after[0].state,
            CommandBlockState::Finished { exit_code: Some(0) }
        );
        let kept_scrollback = worker.with_engine(|e| e.search_text("before-reconnect-line-00"));
        assert!(
            !kept_scrollback.is_empty(),
            "scrollback from before reconnect must be preserved verbatim"
        );

        // Writes must flow cleanly to transport #2!
        worker.write_bytes(b"atus\r".to_vec());
        let deadline4 = tokio::time::sleep(Duration::from_secs(3));
        tokio::pin!(deadline4);
        loop {
            if writes2.lock().iter().any(|w| w.as_slice() == b"atus\r") {
                break;
            }
            tokio::select! {
                () = &mut deadline4 => panic!("timed out waiting for write on replacement transport"),
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }

        // Mid-flight live replacement (transport #2 -> transport #3 without disconnecting #2 first).
        let MockTransportHandle {
            transport: t3,
            out_tx: out3,
            ctrl_tx: ctrl3,
            writes: writes3,
            ..
        } = MockTransportHandle::new(sid);
        worker
            .replace_transport(t3)
            .expect("mid-flight replace_transport must succeed");
        let _ = ctrl3.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));
        out3.send(Bytes::from("\r\nreconnected-live-3\r\n"))
            .await
            .unwrap();

        let deadline5 = tokio::time::sleep(Duration::from_secs(3));
        tokio::pin!(deadline5);
        loop {
            if !worker
                .with_engine(|e| e.search_text("reconnected-live-3"))
                .is_empty()
            {
                break;
            }
            tokio::select! {
                () = &mut deadline5 => panic!("timed out waiting for t3 output"),
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }
        worker.write_bytes(b"ping3\r".to_vec());
        let deadline6 = tokio::time::sleep(Duration::from_secs(3));
        tokio::pin!(deadline6);
        loop {
            if writes3.lock().iter().any(|w| w.as_slice() == b"ping3\r") {
                break;
            }
            tokio::select! {
                () = &mut deadline6 => panic!("timed out waiting for write on t3"),
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }

        drop(out2);
        drop(ctrl2);
        drop(out3);
        drop(ctrl3);

        // Explicit close must reject subsequent replace_transport calls.
        worker.close();
        assert!(worker.is_closed());
        let t4 = MockTransportHandle::new(sid).transport;
        assert!(matches!(
            worker.replace_transport(t4),
            Err(TransportError::Closed)
        ));
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_streams_pty_output_updates_snapshot_and_gates_visibility() {
        use crate::LocalPtyTransport;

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
                () = &mut deadline => panic!("timed out waiting for worker title/exit"),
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
        assert!(
            !matches.is_empty(),
            "hello_worker must be parsed before Exited"
        );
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_emits_osc52_clipboard_and_edge_triggered_background_activity() {
        let sid = SessionId::new();
        let mock = MockTransportHandle::new(sid);
        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel();
        let active_hooks = Arc::new(AtomicU64::new(HOOK_ON_OUTPUT_BURST_BIT));

        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            mock.transport,
            WorkerConfig {
                max_coalesce_us: 0,
                ..Default::default()
            },
            Arc::clone(&active_hooks),
            Arc::new(|| {}),
            ctrl_tx,
        );

        // 1. OSC 52 (`\x1b]52;c;<base64("hello osc52")>\x07`) emits ClipboardStore.
        // base64("hello osc52") == "aGVsbG8gb3NjNTI="
        mock.out_tx
            .send(Bytes::from_static(b"\x1b]52;c;aGVsbG8gb3NjNTI=\x07"))
            .await
            .unwrap();

        let clip = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some((_, ev)) = ctrl_rx.recv().await {
                if let SessionControlEvent::ClipboardStore(text) = ev {
                    return text;
                }
            }
            panic!("control channel closed before ClipboardStore");
        })
        .await
        .expect("timed out waiting for OSC 52 ClipboardStore");
        assert_eq!(clip, "hello osc52");

        // 2. Hide pane -> multiple background output bursts emit EXACTLY ONE BackgroundActivity.
        worker.set_visible(false);
        mock.out_tx
            .send(Bytes::from_static(b"bg line 1\r\n"))
            .await
            .unwrap();
        let ev1 = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some((_, ev)) = ctrl_rx.recv().await {
                if matches!(ev, SessionControlEvent::BackgroundActivity) {
                    return ev;
                }
            }
            panic!("closed before BackgroundActivity");
        })
        .await
        .expect("timed out waiting for first BackgroundActivity");
        assert!(matches!(ev1, SessionControlEvent::BackgroundActivity));

        // Second & third bursts while still hidden must NOT re-emit.
        mock.out_tx
            .send(Bytes::from_static(b"bg line 2\r\n"))
            .await
            .unwrap();
        mock.out_tx
            .send(Bytes::from_static(b"bg line 3\r\n"))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        while let Ok((_, ev)) = ctrl_rx.try_recv() {
            assert!(
                !matches!(ev, SessionControlEvent::BackgroundActivity),
                "latch failed: emitted duplicate BackgroundActivity while hidden"
            );
        }

        // 3. Re-showing resets the latch; hiding again allows a fresh single hint.
        worker.set_visible(true);
        worker.set_visible(false);
        mock.out_tx
            .send(Bytes::from_static(b"bg line 4\r\n"))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some((_, ev)) = ctrl_rx.recv().await {
                if matches!(ev, SessionControlEvent::BackgroundActivity) {
                    return;
                }
            }
            panic!("closed before second BackgroundActivity");
        })
        .await
        .expect("timed out waiting for re-armed BackgroundActivity");

        // 4. Cooperative worker search_session, sample_minimap, and clear_search_cache.
        let cancel = AtomicU64::new(1);
        let snap = worker
            .search_session(
                &SearchQuery {
                    pattern: "bg line".to_string(),
                    case_sensitive: false,
                    whole_word: false,
                    use_regex: false,
                },
                &cancel,
                1,
            )
            .expect("search should complete");
        assert_eq!(snap.matches.len(), 4);

        let minimap = worker.sample_minimap(128);
        assert!(minimap.total_lines >= 24);
        assert!(minimap.buckets.iter().any(|b| b.has_content));

        worker.clear_search_cache();
        worker.close();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_tracks_osc133_running_command_and_delegates_foreground_process() {
        let sid = SessionId::new();
        let mock = MockTransportHandle::new(sid);
        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel();

        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            mock.transport,
            WorkerConfig {
                max_coalesce_us: 0,
                ..Default::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            ctrl_tx,
        );

        assert!(!worker.has_osc133());
        assert_eq!(worker.running_command(), None);

        // Wait until transport is mounted by sending a harmless OSC 133 prompt + running command.
        mock.out_tx
            .send(Bytes::from_static(
                b"\x1b]133;A\x07$ \x1b]133;B\x07cargo test --workspace\x1b]133;C\x07\r\n",
            ))
            .await
            .unwrap();

        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some((_, ev)) = ctrl_rx.recv().await {
                if matches!(
                    ev,
                    SessionControlEvent::CommandBlockChanged {
                        marker: Osc133Marker::CommandExecuted,
                        ..
                    }
                ) {
                    return;
                }
            }
            panic!("control channel closed before CommandExecuted");
        })
        .await
        .expect("timed out waiting for CommandExecuted");

        assert!(worker.has_osc133());
        assert_eq!(
            worker.running_command().as_deref(),
            Some("cargo test --workspace")
        );

        // Foreground process fallback delegates to the active transport.
        *mock.fg_process.lock() = Some("cargo".to_string());
        assert_eq!(worker.foreground_process_name().as_deref(), Some("cargo"));
        *mock.fg_process.lock() = None;
        assert_eq!(worker.foreground_process_name(), None);

        // OSC 133 D clears the running command immediately.
        mock.out_tx
            .send(Bytes::from_static(b"\x1b]133;D;0\x07"))
            .await
            .unwrap();

        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some((_, ev)) = ctrl_rx.recv().await {
                if matches!(
                    ev,
                    SessionControlEvent::CommandBlockChanged {
                        marker: Osc133Marker::CommandFinished { exit_code: Some(0) },
                        ..
                    }
                ) {
                    return;
                }
            }
            panic!("control channel closed before CommandFinished");
        })
        .await
        .expect("timed out waiting for CommandFinished");

        assert_eq!(worker.running_command(), None);
        worker.close();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_hidden_tab_defers_snapshots_and_batched_fg_poll_works() {
        let sid1 = SessionId::new();
        let sid2 = SessionId::new();
        let mock1 = MockTransportHandle::new(sid1);
        let mock2 = MockTransportHandle::new(sid2);
        let (ctrl_tx1, mut ctrl_rx1) = mpsc::unbounded_channel();
        let (ctrl_tx2, _ctrl_rx2) = mpsc::unbounded_channel();
        let dirty_count = Arc::new(AtomicUsize::new(0));
        let dirty_cb = {
            let c = Arc::clone(&dirty_count);
            Arc::new(move || {
                c.fetch_add(1, Ordering::AcqRel);
            })
        };

        let w1 = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid1,
            mock1.transport,
            WorkerConfig {
                max_coalesce_us: 0,
                ..Default::default()
            },
            Arc::new(AtomicU64::new(0)),
            dirty_cb,
            ctrl_tx1,
        );
        let w2 = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid2,
            mock2.transport,
            WorkerConfig {
                max_coalesce_us: 0,
                ..Default::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            ctrl_tx2,
        );

        // Hide worker 1 and stream OSC 7 + OSC 133 + output bursts.
        w1.set_visible(false);
        let initial_gen = w1.shared.latest_snapshot.load().generation;
        mock1
            .out_tx
            .send(Bytes::from_static(
                b"\x1b]7;file://box/tmp/bg\x07\x1b]133;A\x07$ \x1b]133;B\x07make all\x1b]133;C\x07\r\nhidden_line\r\n",
            ))
            .await
            .unwrap();

        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some((_, ev)) = ctrl_rx1.recv().await {
                if matches!(
                    ev,
                    SessionControlEvent::CommandBlockChanged {
                        marker: Osc133Marker::CommandExecuted,
                        ..
                    }
                ) {
                    return;
                }
            }
            panic!("control channel closed before CommandExecuted");
        })
        .await
        .expect("timed out waiting for hidden CommandExecuted");

        // Snapshot build was deferred while hidden (`snapshot_stale == true`, ArcSwap unchanged, 0 UI wakeups),
        // while lock-free `has_osc133()` & `running_command()` are already up to date!
        assert_eq!(dirty_count.load(Ordering::Acquire), 0);
        assert!(w1.shared.snapshot_stale.load(Ordering::Acquire));
        assert_eq!(w1.shared.latest_snapshot.load().generation, initial_gen);
        assert!(w1.has_osc133());
        assert_eq!(w1.running_command().as_deref(), Some("make all"));

        // Re-showing catches up immediately: syncs snapshot, fires exactly 1 dirty notification,
        // and serves lock-free `cwd()` + `scroll_metrics()`.
        w1.set_visible(true);
        assert!(!w1.shared.snapshot_stale.load(Ordering::Acquire));
        assert_eq!(dirty_count.load(Ordering::Acquire), 1);
        assert!(w1.take_dirty());
        assert_eq!(w1.cwd().as_deref(), Some("/tmp/bg"));
        let metrics = w1.scroll_metrics();
        assert!(metrics.generation > initial_gen);
        assert_eq!(metrics.screen_rows, 24);

        // Batched foreground-process poll across multiple workers (mock fallback path).
        *mock1.fg_process.lock() = Some("make".to_string());
        *mock2.fg_process.lock() = Some("vim".to_string());
        let polled = poll_foreground_process_names(&[&w1, &w2]);
        assert_eq!(
            polled,
            vec![Some("make".to_string()), Some("vim".to_string())]
        );

        w1.close();
        w2.close();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_publishes_lock_free_prompt_snapshot_only_when_hook_active() {
        let sid = SessionId::new();
        let mock = MockTransportHandle::new(sid);
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let hooks = Arc::new(AtomicU64::new(0));
        let notify = Arc::new(Notify::new());
        let notify_cb = Arc::clone(&notify);

        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            mock.transport,
            WorkerConfig {
                initial_size: TerminalSize::new(100, 12),
                ..WorkerConfig::default()
            },
            Arc::clone(&hooks),
            Arc::new(move || notify_cb.notify_one()),
            event_tx,
        );

        // Hook inactive -> stays None without publishing prompt snapshots.
        mock.out_tx
            .send(Bytes::from_static(b"PS E:\\GitHub\\Pawsh> git ch"))
            .await
            .unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(2), notify.notified()).await;
        assert_eq!(worker.latest_prompt_snapshot(), None);

        // Toggle hook ON while idle -> cold-start sync populates snapshot lock-freely.
        hooks.store(HOOK_ON_INTELLISENSE_BIT, Ordering::Release);
        let cold = worker
            .latest_prompt_snapshot()
            .expect("cold-start sync should populate prompt snapshot");
        assert_eq!(cold.input.as_ref(), "git ch");
        assert_eq!(cold.cwd_hint.as_deref(), Some("E:\\GitHub\\Pawsh"));

        // Further output updates snapshot automatically.
        let _ = worker.take_dirty();
        mock.out_tx.send(Bytes::from_static(b"eck")).await.unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(2), notify.notified()).await;
        let updated = worker
            .latest_prompt_snapshot()
            .expect("updated prompt snapshot");
        assert_eq!(updated.input.as_ref(), "git check");

        worker.close();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_emits_protocol_events_observers_and_dec2026_timeout_flush() {
        use pawsh_core::{
            ClipboardTarget, NotificationProtocol, TerminalProgress, TerminalProgressState,
        };

        let sid = SessionId::new();
        let mock = MockTransportHandle::new(sid);
        let (event_tx, mut event_rx) = mpsc::unbounded_channel();

        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            mock.transport,
            WorkerConfig {
                initial_size: TerminalSize::with_cell_px(80, 12, 8, 16),
                max_coalesce_us: 0,
                ..Default::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            event_tx,
        );

        let mut line_sub = worker.subscribe_line_observer(64);
        let mut raw_sub = worker.subscribe_raw_output_observer(64);

        // Configure shorter DEC 2026 timeout for fast deterministic async flush verification
        worker.with_engine(|e| e.set_sync_update_timeout(Duration::from_millis(60)));

        // Send OSC 9;4 progress, OSC 777 notification, OSC 52 clipboard load, and line output
        mock.out_tx
            .send(Bytes::from_static(
                b"\x1b]9;4;1;65\x07\x1b]777;notify;CI;Passed\x1b\\\x1b]52;c;?\x07hello line\r\n",
            ))
            .await
            .unwrap();

        let mut saw_progress = false;
        let mut saw_notif = false;
        let mut clip_req = None;
        let deadline = tokio::time::sleep(Duration::from_secs(3));
        tokio::pin!(deadline);
        while !(saw_progress && saw_notif && clip_req.is_some()) {
            tokio::select! {
                () = &mut deadline => panic!("timed out waiting for protocol events"),
                ev = event_rx.recv() => match ev {
                    Some((_, SessionControlEvent::PluginEvent(pe))) => {
                        match TerminalProtocolEvent::from_plugin_event(&pe) {
                            Some(TerminalProtocolEvent::ProgressChanged(p)) => {
                                assert_eq!(p, TerminalProgress::new(TerminalProgressState::Normal, Some(65)));
                                saw_progress = true;
                            }
                            Some(TerminalProtocolEvent::Notification(n)) => {
                                assert_eq!(n.protocol, NotificationProtocol::Osc777);
                                assert_eq!(n.title.as_deref(), Some("CI"));
                                assert_eq!(n.body, "Passed");
                                saw_notif = true;
                            }
                            Some(TerminalProtocolEvent::ClipboardLoad(req)) => {
                                assert_eq!(req.target, ClipboardTarget::Clipboard);
                                clip_req = Some(req);
                            }
                            Some(TerminalProtocolEvent::PromptCommandSubmitted(_)) | None => {}
                        }
                    }
                    Some(_) => {}
                    None => break,
                }
            }
        }

        // Lock-free progress mirror updated
        assert_eq!(
            worker.progress(),
            TerminalProgress::new(TerminalProgressState::Normal, Some(65))
        );

        // Observer hooks received both raw bytes and ANSI-stripped line
        let observed_line = tokio::time::timeout(Duration::from_secs(2), line_sub.rx.recv())
            .await
            .expect("line timeout")
            .expect("line event");
        assert_eq!(observed_line.text, "hello line");
        let observed_raw = tokio::time::timeout(Duration::from_secs(2), raw_sub.rx.recv())
            .await
            .expect("raw timeout")
            .expect("raw event");
        assert!(!observed_raw.data.is_empty());

        // Approve OSC 52 clipboard load -> wire reply reaches mock transport
        worker.respond_clipboard_load(clip_req.as_ref().unwrap(), "secret");
        let deadline_w = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(deadline_w);
        loop {
            if mock
                .writes
                .lock()
                .iter()
                .any(|w| w.as_slice() == b"\x1b]52;c;c2VjcmV0\x07")
            {
                break;
            }
            tokio::select! {
                () = &mut deadline_w => panic!("timed out waiting for OSC 52 reply write"),
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }

        // DEC 2026 stalled BSU auto-flushes via async safety timer without needing ESU!
        mock.out_tx
            .send(Bytes::from_static(b"\x1b[?2026hsync_timeout_ok\r\n"))
            .await
            .unwrap();
        let deadline_s = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(deadline_s);
        loop {
            if worker
                .export_plain_text(ExportScope::All)
                .contains("sync_timeout_ok")
            {
                break;
            }
            tokio::select! {
                () = &mut deadline_s => panic!("timed out waiting for DEC 2026 timeout flush"),
                () = tokio::time::sleep(Duration::from_millis(15)) => {}
            }
        }

        worker.close();
    }

    #[tokio::test]
    async fn worker_publishes_lock_free_inline_images_and_kitty_query_reply() {
        let session_id = SessionId::new();
        let mock = MockTransportHandle::new(session_id);
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let active_hooks = Arc::new(AtomicU64::new(0));
        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            session_id,
            mock.transport,
            WorkerConfig::default(),
            active_hooks,
            Arc::new(|| {}),
            event_tx,
        );

        // Zero-allocation empty fast path initially.
        assert_eq!(worker.latest_visible_images().len(), 0);
        assert!(
            !worker
                .mode_flags()
                .contains(TerminalModeFlags::HAS_INLINE_GRAPHICS)
        );

        // 1) Kitty query (`a=q`) writes `\x1b_Gi=9;OK\x1b\\` back to transport.
        mock.out_tx
            .send(Bytes::from_static(
                b"\x1b_Ga=q,i=9,s=1,v=1,f=32;//8A/w==\x1b\\",
            ))
            .await
            .unwrap();
        let deadline_q = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(deadline_q);
        loop {
            if mock
                .writes
                .lock()
                .iter()
                .any(|w| w.as_slice() == b"\x1b_Gi=9;OK\x1b\\")
            {
                break;
            }
            tokio::select! {
                () = &mut deadline_q => panic!("timed out waiting for Kitty OK write"),
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }

        // 2) Kitty `a=T` publishes lock-free visible placement + HAS_INLINE_GRAPHICS flag.
        mock.out_tx
            .send(Bytes::from_static(
                b"\x1b_Ga=T,i=12,f=32,s=1,v=1,c=4,r=2,q=1;//8A/w==\x1b\\",
            ))
            .await
            .unwrap();
        let deadline_img = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(deadline_img);
        loop {
            let imgs = worker.latest_visible_images();
            if imgs.len() == 1 && imgs[0].image_id == 12 {
                assert_eq!((imgs[0].cols, imgs[0].rows), (4, 2));
                assert!(
                    worker
                        .mode_flags()
                        .contains(TerminalModeFlags::HAS_INLINE_GRAPHICS)
                );
                break;
            }
            tokio::select! {
                () = &mut deadline_img => panic!("timed out waiting for visible inline image"),
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }

        // 3) Kitty delete all (`a=d,d=A`) clears lock-free visible images back to empty.
        mock.out_tx
            .send(Bytes::from_static(b"\x1b_Ga=d,d=A\x1b\\"))
            .await
            .unwrap();
        let deadline_clr = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(deadline_clr);
        loop {
            if worker.latest_visible_images().is_empty()
                && !worker
                    .mode_flags()
                    .contains(TerminalModeFlags::HAS_INLINE_GRAPHICS)
            {
                break;
            }
            tokio::select! {
                () = &mut deadline_clr => panic!("timed out waiting for inline image clear"),
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }

        worker.close();
    }

    #[tokio::test]
    async fn worker_clears_progress_on_clear_progress_and_transport_eof() {
        use pawsh_core::{TerminalProgress, TerminalProgressState, TerminalProtocolEvent};

        let rt = tokio::runtime::Handle::current();
        let sid = SessionId::new();
        let (control_tx, mut control_rx) = mpsc::unbounded_channel();
        let mock = MockTransportHandle::new(sid);
        let worker = SessionWorkerHandle::spawn(
            &rt,
            sid,
            mock.transport,
            WorkerConfig {
                initial_size: TerminalSize::new(80, 10),
                max_coalesce_us: 0,
                ..Default::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            control_tx,
        );

        // Emit Paused progress and wait until the worker mirrors it.
        mock.out_tx
            .send(Bytes::from_static(b"\x1b]9;4;4;45\x07"))
            .await
            .unwrap();
        let deadline = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(deadline);
        loop {
            if worker.progress() == TerminalProgress::new(TerminalProgressState::Paused, Some(45)) {
                break;
            }
            tokio::select! {
                () = &mut deadline => panic!("timed out waiting for paused progress"),
                _ = control_rx.recv() => {}
            }
        }

        // Manual clear_progress() resets both engine state and lock-free atomic mirror.
        assert!(worker.clear_progress());
        assert_eq!(worker.progress(), TerminalProgress::HIDDEN);
        assert!(!worker.clear_progress());

        // Set progress again and close the transport output stream (EOF without OSC 9;4;0).
        mock.out_tx
            .send(Bytes::from_static(b"\x1b]9;4;1;60\x07"))
            .await
            .unwrap();
        let deadline2 = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(deadline2);
        loop {
            if worker.progress() == TerminalProgress::new(TerminalProgressState::Normal, Some(60)) {
                break;
            }
            tokio::select! {
                () = &mut deadline2 => panic!("timed out waiting for normal progress"),
                _ = control_rx.recv() => {}
            }
        }
        drop(mock.out_tx);
        drop(mock.ctrl_tx);

        // Transport stream EOF must emit ProgressChanged(HIDDEN) and clear worker.progress().
        let deadline3 = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(deadline3);
        let mut saw_hidden = false;
        while !saw_hidden {
            tokio::select! {
                () = &mut deadline3 => panic!("timed out waiting for EOF hidden progress"),
                ev = control_rx.recv() => {
                    if let Some((_, SessionControlEvent::PluginEvent(pe))) = ev
                        && let Some(TerminalProtocolEvent::ProgressChanged(p)) =
                            TerminalProtocolEvent::from_plugin_event(&pe)
                        && p == TerminalProgress::HIDDEN
                    {
                        saw_hidden = true;
                    }
                }
            }
        }
        assert_eq!(worker.progress(), TerminalProgress::HIDDEN);
        worker.close();
    }

    #[tokio::test]
    async fn worker_publishes_minimap_lock_free_via_arcswap_and_never_blocks_on_engine_mutex() {
        let rt = tokio::runtime::Handle::current();
        let sid = SessionId::new();
        let (control_tx, _control_rx) = mpsc::unbounded_channel();
        let mock = MockTransportHandle::new(sid);
        let worker = SessionWorkerHandle::spawn(
            &rt,
            sid,
            mock.transport,
            WorkerConfig {
                initial_size: TerminalSize::new(64, 8),
                max_coalesce_us: 0,
                ..Default::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            control_tx,
        );

        // Inactive by default: zero background minimap snapshots published until requested.
        assert!(worker.latest_minimap().is_none());

        // First call primes `latest_minimap` via ArcSwap.
        let initial = worker.sample_minimap(64);
        assert!(worker.latest_minimap().is_some());
        assert!(Arc::ptr_eq(&initial, &worker.sample_minimap(64)));

        // Streaming PTY output updates `latest_minimap` automatically on the background worker thread.
        mock.out_tx
            .send(Bytes::from_static(b"\x1b[31mERROR_LINE_ONE\x1b[0m\r\n"))
            .await
            .unwrap();
        let deadline = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(deadline);
        let updated = loop {
            let mm = worker.sample_minimap(64);
            if !Arc::ptr_eq(&mm, &initial) && mm.buckets[0].has_content {
                break mm;
            }
            tokio::select! {
                () = &mut deadline => panic!("timed out waiting for worker-published minimap"),
                () = tokio::time::sleep(Duration::from_millis(5)) => {}
            }
        };
        assert!(updated.buckets[0].has_content);

        // Even while `shared.engine` mutex is actively held, `sample_minimap` returns lock-free
        // from `ArcSwap` with zero deadlock or contention.
        {
            let _held_lock = worker.shared.engine.lock();
            let lock_free = worker.sample_minimap(64);
            assert!(Arc::ptr_eq(&lock_free, &updated));
            let latest = worker.latest_minimap().expect("published minimap present");
            assert!(Arc::ptr_eq(&latest, &updated));
        }

        // Disabling minimap clears the published snapshot so Standard scrollbar mode pays zero cost.
        worker.set_minimap_buckets(0);
        assert!(worker.latest_minimap().is_none());

        worker.close();
    }

    #[tokio::test]
    async fn worker_minimap_with_highlighter_hits_arcswap_and_never_stalls_when_contended() {
        use pawsh_core::{HighlightSpan, HighlightStyle};

        struct FixedHighlighter(u64);
        impl RowHighlighter for FixedHighlighter {
            fn revision(&self) -> u64 {
                self.0
            }
            fn is_enabled(&self) -> bool {
                true
            }
            fn highlight_row(
                &self,
                row_text: &str,
                _col_map: Option<&[u16]>,
                out: &mut Vec<HighlightSpan>,
            ) {
                if let Some(pos) = row_text.find("WARN") {
                    out.push(HighlightSpan::new(
                        u16::try_from(pos).unwrap_or(0),
                        u16::try_from(pos + 4).unwrap_or(4),
                        HighlightStyle {
                            fg: Some(RgbColor::new(250, 204, 21)),
                            bold: true,
                            ..HighlightStyle::default()
                        },
                        0,
                    ));
                }
            }
        }

        let rt = tokio::runtime::Handle::current();
        let sid = SessionId::new();
        let (control_tx, _control_rx) = mpsc::unbounded_channel();
        let mock = MockTransportHandle::new(sid);
        let worker = SessionWorkerHandle::spawn(
            &rt,
            sid,
            mock.transport,
            WorkerConfig {
                initial_size: TerminalSize::new(64, 8),
                max_coalesce_us: 0,
                ..Default::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            control_tx,
        );

        worker.with_engine(|eng| eng.process_bytes(b"status WARN ok\r\n"));
        let hl1 = FixedHighlighter(1);
        let mm1 = worker.sample_minimap_with_highlighter(64, Some(&hl1));
        assert!(mm1.buckets[0].has_content);

        // Steady-state hit: same revision & content_generation returns ArcSwap snapshot even
        // while `shared.engine` mutex is actively held.
        {
            let _held = worker.shared.engine.lock();
            let hit = worker.sample_minimap_with_highlighter(64, Some(&hl1));
            assert!(Arc::ptr_eq(&mm1, &hit));
        }

        // Content mutates while mutex is held: non-blocking `try_lock` falls back to last
        // published snapshot instead of stalling the UI thread.
        worker.with_engine(|eng| eng.process_bytes(b"second WARN line\r\n"));
        {
            let _held = worker.shared.engine.lock();
            let nonblocking = worker.sample_minimap_with_highlighter(64, Some(&hl1));
            assert!(Arc::ptr_eq(&mm1, &nonblocking));
        }

        // Once unlocked, next read refreshes cleanly and reflects the new line.
        let refreshed = worker.sample_minimap_with_highlighter(64, Some(&hl1));
        assert!(!Arc::ptr_eq(&mm1, &refreshed));
        assert!(refreshed.buckets[1].has_content);

        // Bumping highlighter revision invalidates and refreshes cleanly.
        let hl2 = FixedHighlighter(2);
        let mm2 = worker.sample_minimap_with_highlighter(64, Some(&hl2));
        assert!(!Arc::ptr_eq(&refreshed, &mm2));

        worker.close();
    }

    #[tokio::test]
    async fn worker_sample_minimap_refreshes_stale_unhighlighted_content_and_prompt_marks() {
        use pawsh_core::PromptMarkStatus;

        let rt = tokio::runtime::Handle::current();
        let sid = SessionId::new();
        let (control_tx, _control_rx) = mpsc::unbounded_channel();
        let mock = MockTransportHandle::new(sid);
        let worker = SessionWorkerHandle::spawn(
            &rt,
            sid,
            mock.transport,
            WorkerConfig {
                initial_size: TerminalSize::new(64, 8),
                max_coalesce_us: 0,
                ..Default::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            control_tx,
        );

        // Emit a running OSC 133 command and prime unhighlighted minimap publication.
        worker.with_engine(|eng| {
            eng.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07false\r\n\x1b]133;C\x07");
        });
        let mm1 = worker.sample_minimap(64);
        assert_eq!(mm1.prompt_marks.len(), 1);
        assert_eq!(mm1.prompt_marks[0].status, PromptMarkStatus::Running);

        // Finish command with `D;1` (updates prompt marks to Failed without extra text) and verify
        // unhighlighted `sample_minimap` refreshes cleanly instead of serving stale `Running`.
        worker.with_engine(|eng| {
            eng.process_bytes(b"\x1b]133;D;1\x07");
        });
        let mm2 = worker.sample_minimap(64);
        assert!(!Arc::ptr_eq(&mm1, &mm2));
        assert_eq!(mm2.prompt_marks.len(), 1);
        assert_eq!(mm2.prompt_marks[0].status, PromptMarkStatus::Failed);

        // Simulate a stale `PublishedMinimap` whose `content_generation` lags behind
        // `shared.content_generation`: unhighlighted `sample_minimap` must refresh immediately
        // instead of returning stale content forever.
        worker.with_engine(|eng| {
            for i in 0..20 {
                eng.process_bytes(format!("scroll line {i:02}\r\n").as_bytes());
            }
        });
        let before_clear = worker.sample_minimap(64);
        assert!(before_clear.history_size > 0);
        worker.with_engine(TerminalEngine::clear_scrollback);
        let after_clear = worker.sample_minimap(64);
        assert_eq!(after_clear.history_size, 0);

        // Even if `latest_minimap` holds an older `content_generation` snapshot (e.g. race
        // across highlighter toggle / hidden-tab wake), `sample_minimap` checks generation
        // and refreshes via non-blocking `try_lock`.
        let stale_pub = PublishedMinimap {
            max_buckets: 64,
            highlight_rev: 0,
            content_generation: 0,
            prompt_marks_rev: 0,
            snapshot: Arc::clone(&before_clear),
        };
        worker
            .shared
            .latest_minimap
            .store(Arc::new(Some(stale_pub)));
        let recovered = worker.sample_minimap(64);
        assert_eq!(
            recovered.history_size, 0,
            "unhighlighted sample_minimap must refresh stale published snapshots"
        );

        worker.close();
    }

    struct SlowWriteTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
        received: Arc<Mutex<Vec<u8>>>,
        resizes: Arc<Mutex<Vec<TerminalSize>>>,
        write_delay: Duration,
    }

    #[async_trait]
    impl SessionTransport for SlowWriteTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }

        fn target(&self) -> &SessionTarget {
            &self.target
        }

        async fn start(
            &mut self,
            initial_size: TerminalSize,
        ) -> Result<TransportStreams, TransportError> {
            self.resizes.lock().push(initial_size);
            let output_rx = self.out_rx.lock().take().ok_or(TransportError::Closed)?;
            let control_rx = self.ctrl_rx.lock().take().ok_or(TransportError::Closed)?;
            Ok(TransportStreams {
                output_rx,
                control_rx,
            })
        }

        async fn write(&self, data: &[u8]) -> Result<(), TransportError> {
            if !self.write_delay.is_zero() {
                tokio::time::sleep(self.write_delay).await;
            }
            self.received.lock().extend_from_slice(data);
            Ok(())
        }

        async fn resize(&self, size: TerminalSize) -> Result<(), TransportError> {
            self.resizes.lock().push(size);
            Ok(())
        }

        async fn close(&self) -> Result<(), TransportError> {
            Ok(())
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_bounded_command_channel_streams_multi_mb_paste_without_blocking_ui_or_reordering()
     {
        let sid = SessionId::new();
        let (out_tx, out_rx) = mpsc::channel(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let received = Arc::new(Mutex::new(Vec::new()));
        let resizes = Arc::new(Mutex::new(Vec::new()));

        let transport = Box::new(SlowWriteTransport {
            session_id: sid,
            target: SessionTarget::local(&LocalShellConfig::default()),
            out_rx: Mutex::new(Some(out_rx)),
            ctrl_rx: Mutex::new(Some(ctrl_rx)),
            received: Arc::clone(&received),
            resizes: Arc::clone(&resizes),
            write_delay: Duration::from_millis(1),
        });

        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let bounded_cap = 8usize;
        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            transport,
            WorkerConfig {
                command_channel_capacity: bounded_cap,
                max_coalesce_us: 0,
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            event_tx,
        );
        assert_eq!(worker.command_channel_capacity(), bounded_cap);

        // Wait until transport.start() completes so writes aren't dropped while connecting.
        for _ in 0..100 {
            if !resizes.lock().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        // Build a deterministic 4 MiB paste payload (~256 chunks of 16 KiB -> 32x channel capacity).
        let paste_len = 4 * 1024 * 1024;
        let mut paste = Vec::with_capacity(paste_len);
        for i in 0..paste_len {
            paste.push(u8::try_from(i % 251).unwrap());
        }
        let trailer1 = b"__PAWSH_TRAILER_ONE__\r".to_vec();
        let trailer2 = b"__PAWSH_TRAILER_TWO__\r".to_vec();

        // Synchronous `write_bytes` (UI thread hot path) MUST return immediately (zero UI stall!).
        let start = Instant::now();
        worker.write_bytes(paste.clone());
        worker.write_bytes(trailer1.clone());
        worker.write_bytes(trailer2.clone());
        let enqueue_elapsed = start.elapsed();
        assert!(
            enqueue_elapsed < Duration::from_millis(100),
            "synchronous write_bytes must never block UI thread; took {enqueue_elapsed:?}"
        );

        // Concurrently blast PTY stdout while the 4 MiB paste drains (verifies zero deadlock!).
        for i in 0..16u32 {
            out_tx
                .send(Bytes::from(format!("stdout-concurrent-{i}\r\n")))
                .await
                .unwrap();
        }

        let expected_len = paste.len() + trailer1.len() + trailer2.len();
        let deadline = tokio::time::sleep(Duration::from_secs(10));
        tokio::pin!(deadline);
        loop {
            if received.lock().len() >= expected_len {
                break;
            }
            tokio::select! {
                () = &mut deadline => panic!(
                    "timed out waiting for 4 MiB paste to drain (got {} / {} bytes)",
                    received.lock().len(),
                    expected_len
                ),
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }

        // Verify 100% complete, byte-for-byte FIFO delivery with bounded command channel!
        let got = received.lock().clone();
        assert_eq!(got.len(), expected_len);
        assert_eq!(&got[..paste.len()], paste.as_slice());
        assert_eq!(
            &got[paste.len()..paste.len() + trailer1.len()],
            trailer1.as_slice()
        );
        assert_eq!(&got[paste.len() + trailer1.len()..], trailer2.as_slice());
        assert!(
            worker.peak_command_channel_len() <= bounded_cap,
            "peak command channel len {} exceeded bounded capacity {bounded_cap}",
            worker.peak_command_channel_len()
        );
        assert_eq!(worker.pending_command_bytes(), 0);
        assert!(
            !worker
                .with_engine(|e| e.search_text("stdout-concurrent-15"))
                .is_empty(),
            "concurrent stdout must parse without full-duplex deadlock"
        );

        // Also exercise async backpressured `write_bytes_async` + clean abort on `close()`.
        let async_payload = vec![0x5Au8; 512 * 1024];
        worker
            .write_bytes_async(async_payload.clone())
            .await
            .expect("write_bytes_async succeeds");
        let total_with_async = expected_len + async_payload.len();
        let deadline2 = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline2);
        loop {
            if received.lock().len() >= total_with_async {
                break;
            }
            tokio::select! {
                () = &mut deadline2 => panic!("timed out waiting for async paste"),
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }
        assert_eq!(&received.lock()[expected_len..], async_payload.as_slice());

        // Enqueue another huge paste and immediately close -> must clear pending buffer cleanly!
        worker.write_bytes(vec![0xAAu8; 2 * 1024 * 1024]);
        worker.close();
        assert!(worker.is_closed());
        assert_eq!(worker.pending_command_bytes(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_emits_prompt_command_submitted_for_non_osc133_remote_shell() {
        let sid = SessionId::new();
        let mock = MockTransportHandle::new(sid);
        let (event_tx, mut event_rx) = mpsc::unbounded_channel();

        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            mock.transport,
            WorkerConfig {
                initial_size: TerminalSize::with_cell_px(80, 12, 8, 16),
                max_coalesce_us: 0,
                ..Default::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            event_tx,
        );

        // Remote Debian bash prompt without OSC 133.
        mock.out_tx
            .send(Bytes::from_static(b"root@localhost:/opt# pwd"))
            .await
            .unwrap();

        let deadline = tokio::time::sleep(Duration::from_secs(3));
        tokio::pin!(deadline);
        loop {
            if worker
                .active_prompt_snapshot_any()
                .is_some_and(|s| s.input.as_ref() == "pwd")
            {
                break;
            }
            tokio::select! {
                () = &mut deadline => panic!("timed out waiting for remote prompt to render"),
                () = tokio::time::sleep(Duration::from_millis(5)) => {}
            }
        }

        assert!(worker.arm_prompt_command_capture(false));
        mock.out_tx
            .send(Bytes::from_static(b"\r\n/opt\r\nroot@localhost:/opt# "))
            .await
            .unwrap();

        let deadline2 = tokio::time::sleep(Duration::from_secs(3));
        tokio::pin!(deadline2);
        let mut captured = None;
        while captured.is_none() {
            tokio::select! {
                () = &mut deadline2 => panic!("timed out waiting for PromptCommandSubmitted"),
                ev = event_rx.recv() => match ev {
                    Some((ev_sid, SessionControlEvent::PluginEvent(pe))) => {
                        assert_eq!(ev_sid, sid);
                        if let Some(TerminalProtocolEvent::PromptCommandSubmitted(cmd)) =
                            TerminalProtocolEvent::from_plugin_event(&pe)
                        {
                            captured = Some(cmd);
                        }
                    }
                    Some(_) => {}
                    None => break,
                }
            }
        }

        let cmd = captured.expect("PromptCommandSubmitted event emitted");
        assert_eq!(cmd.command, "pwd");
        assert_eq!(cmd.cwd.as_deref(), Some("/opt"));
        assert!(!cmd.started_with_space);
        worker.close();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_records_line_timestamps_and_suppresses_in_alt_screen() {
        let sid = SessionId::new();
        let (out_tx, out_rx) = mpsc::channel(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let transport = Box::new(SlowWriteTransport {
            session_id: sid,
            target: SessionTarget::local(&LocalShellConfig::default()),
            out_rx: Mutex::new(Some(out_rx)),
            ctrl_rx: Mutex::new(Some(ctrl_rx)),
            received: Arc::new(Mutex::new(Vec::new())),
            resizes: Arc::new(Mutex::new(Vec::new())),
            write_delay: Duration::ZERO,
        });
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            transport,
            WorkerConfig {
                initial_size: TerminalSize::new(60, 6),
                max_coalesce_us: 0,
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            event_tx,
        );
        worker.set_visible(true);

        out_tx
            .send(Bytes::from_static(b"local-or-remote line 0\r\nline 1"))
            .await
            .unwrap();
        for _ in 0..50 {
            let snap = worker.latest_snapshot();
            if snap.rows[0].timestamp_unix_ms > 0 && snap.rows[1].timestamp_unix_ms > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let primary = worker.latest_snapshot();
        assert!(primary.rows[0].timestamp_unix_ms > 0);
        assert!(primary.rows[1].timestamp_unix_ms > 0);
        assert_eq!(primary.rows[2].timestamp_unix_ms, 0);
        let saved_ts0 = primary.rows[0].timestamp_unix_ms;

        // Alt screen suppresses all row timestamps.
        out_tx
            .send(Bytes::from_static(b"\x1b[?1049hTUI SCREEN"))
            .await
            .unwrap();
        for _ in 0..50 {
            if worker
                .latest_snapshot()
                .mode
                .contains(TerminalModeFlags::ALT_SCREEN)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let alt = worker.latest_snapshot();
        assert!(alt.mode.contains(TerminalModeFlags::ALT_SCREEN));
        assert!(alt.rows.iter().all(|r| r.timestamp_unix_ms == 0));

        // Exiting alt screen restores primary row timestamps intact.
        out_tx
            .send(Bytes::from_static(b"\x1b[?1049l"))
            .await
            .unwrap();
        for _ in 0..50 {
            if !worker
                .latest_snapshot()
                .mode
                .contains(TerminalModeFlags::ALT_SCREEN)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let restored = worker.latest_snapshot();
        assert_eq!(restored.rows[0].timestamp_unix_ms, saved_ts0);
        worker.close();
    }

    #[test]
    fn burst_immediate_flush_detects_queries_and_frame_boundaries_without_disabling_sgr_coalescing()
    {
        // Plain text, heavy truecolor SGR, and cursor moves must keep coalescing enabled on primary screen.
        assert!(!chunk_needs_immediate_flush(b"plain ascii log output\r\n"));
        assert!(!chunk_needs_immediate_flush(
            b"\x1b[1;38;2;255;128;0;48;5;236mfn render()\x1b[0m\x1b[12;4H\x1b[K\r\n"
        ));
        assert!(!chunk_needs_immediate_flush(b"\x1b]0;Window Title\x07"));

        // OSC color/clipboard queries (`;?`), CSI queries, Kitty APC, DCS, DEC 2026 ESU, and
        // alt-screen entry must flush immediately without Phase 2 sleep.
        assert!(chunk_needs_immediate_flush(b"redraw\x1b]10;?\x07"));
        assert!(chunk_needs_immediate_flush(b"redraw\x1b]11;?\x1b\\"));
        assert!(chunk_needs_immediate_flush(b"\x1b]4;1;?\x07"));
        assert!(chunk_needs_immediate_flush(b"\x1b]52;c;?\x07"));
        assert!(chunk_needs_immediate_flush(b"\x1b[c"));
        assert!(chunk_needs_immediate_flush(b"\x1b[6n"));
        assert!(chunk_needs_immediate_flush(b"\x1b[?2026$p"));
        assert!(chunk_needs_immediate_flush(b"\x1b[16t"));
        assert!(chunk_needs_immediate_flush(b"\x1b[?u"));
        assert!(chunk_needs_immediate_flush(b"\x1b[?4m"));
        assert!(chunk_needs_immediate_flush(b"\x1b_Ga=q,i=1;\x1b\\"));
        assert!(chunk_needs_immediate_flush(b"\x1bP+q544e\x1b\\"));
        assert!(chunk_needs_immediate_flush(b"frame\x1b[?2026l"));
        assert!(chunk_needs_immediate_flush(b"\x1b[?1049h"));
    }

    struct FastMockTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
        write_tx: mpsc::UnboundedSender<(bool, Vec<u8>)>,
        events: Arc<Mutex<Vec<String>>>,
        async_write_delay: Duration,
    }

    #[async_trait]
    impl SessionTransport for FastMockTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }

        fn target(&self) -> &SessionTarget {
            &self.target
        }

        async fn start(
            &mut self,
            _initial_size: TerminalSize,
        ) -> Result<TransportStreams, TransportError> {
            Ok(TransportStreams {
                output_rx: self.out_rx.lock().take().expect("output_rx once"),
                control_rx: self.ctrl_rx.lock().take().expect("control_rx once"),
            })
        }

        async fn write(&self, data: &[u8]) -> Result<(), TransportError> {
            if !self.async_write_delay.is_zero() {
                tokio::time::sleep(self.async_write_delay).await;
            }
            self.events
                .lock()
                .push(format!("async:{}", String::from_utf8_lossy(data)));
            let _ = self.write_tx.send((false, data.to_vec()));
            Ok(())
        }

        fn try_write_fast(&self, data: &[u8]) -> Option<Result<(), TransportError>> {
            self.events
                .lock()
                .push(format!("fast:{}", String::from_utf8_lossy(data)));
            let _ = self.write_tx.send((true, data.to_vec()));
            Some(Ok(()))
        }

        async fn resize(&self, size: TerminalSize) -> Result<(), TransportError> {
            self.events
                .lock()
                .push(format!("resize:{}x{}", size.cols, size.rows));
            Ok(())
        }

        async fn close(&self) -> Result<(), TransportError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn worker_alt_screen_osc10_query_answers_immediately_with_default_coalescing_and_fast_path()
     {
        let sid = SessionId::new();
        let (out_tx, out_rx) = mpsc::channel(64);
        let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let (reply_tx, mut reply_rx) = mpsc::unbounded_channel();
        let events = Arc::new(Mutex::new(Vec::new()));
        let transport = Box::new(FastMockTransport {
            session_id: sid,
            target: SessionTarget::local(&LocalShellConfig::default()),
            out_rx: Mutex::new(Some(out_rx)),
            ctrl_rx: Mutex::new(Some(ctrl_rx)),
            write_tx: reply_tx,
            events: Arc::clone(&events),
            async_write_delay: Duration::ZERO,
        });
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        // Deliberately use `WorkerConfig::default()` (`max_coalesce_us = 1_500`) to guard against
        // Windows 15.6 ms timer tick regressions on multi-chunk / >= 4 KiB alt-screen redraws!
        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            transport,
            WorkerConfig {
                initial_size: TerminalSize::new(160, 50),
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            event_tx,
        );
        worker.set_visible(true);

        // Enter alternate screen (Neovim) and wait for lock-free mode atomic to reflect ALT_SCREEN.
        out_tx
            .send(Bytes::from_static(b"\x1b[?1049h\x1b[2;48r"))
            .await
            .unwrap();
        for _ in 0..100 {
            if worker.mode_flags().contains(TerminalModeFlags::ALT_SCREEN) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert!(worker.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));

        // Send 12 simulated Neovim `j` redraw frames, each split into 2 chunks totaling > 4 KiB
        // plus an OSC 10 foreground query (`\x1b]10;?\x07`).
        let mut chunk_a = String::with_capacity(3072);
        chunk_a.push_str("\x1b[48;1H\n\x1b[48;1H");
        for i in 0..45 {
            chunk_a.push_str("\x1b[38;2;180;210;240mfn step_");
            chunk_a.push_str(&i.to_string());
            chunk_a.push_str("() -> usize { 42 } // ");
        }
        let chunk_a = Bytes::from(chunk_a);
        let chunk_b = Bytes::from(format!(
            "\x1b[49;1H{}\x1b]10;?\x07",
            "statusline:12:34:56 | main.rs | ".repeat(64)
        ));
        assert!(chunk_a.len() + chunk_b.len() > 4 * 1024);

        let started = Instant::now();
        for _ in 0..12 {
            out_tx.send(chunk_a.clone()).await.unwrap();
            out_tx.send(chunk_b.clone()).await.unwrap();
            let (used_fast, reply) = tokio::time::timeout(Duration::from_secs(2), reply_rx.recv())
                .await
                .expect("OSC 10 reply must not time out")
                .expect("reply channel open");
            assert!(
                used_fast,
                "OSC 10 reply should take zero-hop try_write_fast path when idle"
            );
            assert!(
                reply.starts_with(b"\x1b]10;rgb:"),
                "unexpected OSC 10 reply: {:?}",
                String::from_utf8_lossy(&reply)
            );
        }
        let total = started.elapsed();
        // If Phase 2 coalescing (1.5 ms, or ~15.6 ms per tick on Windows) fired on these
        // 12 multi-chunk >= 4 KiB frames, total would exceed 18 ms (Linux/macOS) or ~180 ms (Windows).
        assert!(
            total < Duration::from_millis(120),
            "12 multi-chunk alt-screen OSC 10 roundtrips took {total:?} (Phase 2 coalescing stall?)"
        );

        worker.close();
    }

    #[tokio::test]
    async fn worker_try_write_fast_preserves_strict_fifo_with_inflight_async_write_and_resize() {
        let sid = SessionId::new();
        let (_out_tx, out_rx) = mpsc::channel(16);
        let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let (reply_tx, mut reply_rx) = mpsc::unbounded_channel();
        let events = Arc::new(Mutex::new(Vec::new()));
        let transport = Box::new(FastMockTransport {
            session_id: sid,
            target: SessionTarget::local(&LocalShellConfig::default()),
            out_rx: Mutex::new(Some(out_rx)),
            ctrl_rx: Mutex::new(Some(ctrl_rx)),
            write_tx: reply_tx,
            events: Arc::clone(&events),
            async_write_delay: Duration::from_millis(25),
        });
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            transport,
            WorkerConfig::default(),
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            event_tx,
        );

        // Wait until transport is attached.
        for _ in 0..100 {
            if worker.shared.transport.read().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert!(worker.shared.transport.read().is_some());

        // 1. When idle, a small `write_slice` takes the zero-hop fast path immediately.
        worker.write_slice(b"j");
        let (used_fast, bytes) = reply_rx.recv().await.unwrap();
        assert!(used_fast);
        assert_eq!(bytes, b"j");

        // 2. Enqueue a large (> PTY_FAST_WRITE_MAX_BYTES) async write followed immediately by a
        //    resize and a small `write_slice("k")`. The small write MUST NOT overtake the large
        //    in-flight write or the resize!
        let large_payload = vec![b'X'; PTY_FAST_WRITE_MAX_BYTES + 64];
        worker.write_bytes(large_payload.clone());
        worker.resize(TerminalSize::new(100, 35));
        worker.write_slice(b"k");

        // Drain until `k` arrives on the transport.
        let mut received_all = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(Some((_, chunk))) =
                tokio::time::timeout(Duration::from_millis(100), reply_rx.recv()).await
            {
                received_all.extend_from_slice(&chunk);
                if received_all.ends_with(b"k") {
                    break;
                }
            }
        }
        let log = events.lock().clone();
        let large_idx = log
            .iter()
            .position(|e| e.starts_with("async:XXXX"))
            .expect("large write recorded");
        let resize_idx = log
            .iter()
            .position(|e| e == "resize:100x35")
            .expect("resize recorded");
        let k_idx = log
            .iter()
            .position(|e| e.ends_with(":k"))
            .expect("trailing 'k' recorded");
        assert!(
            large_idx < resize_idx && resize_idx < k_idx,
            "FIFO ordering violated: {log:?}"
        );

        // 3. Once the async pump drains to idle (`in_flight_cmds == 0`), subsequent small writes
        //    resume taking the zero-hop fast path cleanly.
        for _ in 0..100 {
            if worker.shared.in_flight_cmds.load(Ordering::Acquire) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        worker.write_slice(b"z");
        let (used_fast_after, bytes_after) = reply_rx.recv().await.unwrap();
        assert!(used_fast_after);
        assert_eq!(bytes_after, b"z");

        worker.close();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_lock_free_encode_input_mirrors_legacy_alt_screen_and_extra_mouse_modes() {
        use pawsh_core::{Modifiers, MouseButton, MouseEventKind, TerminalInputEvent};

        let sid = SessionId::new();
        let MockTransportHandle {
            transport, out_tx, ..
        } = MockTransportHandle::new(sid);
        let (event_tx, _event_rx) = mpsc::unbounded_channel();

        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            transport,
            WorkerConfig {
                initial_size: TerminalSize::new(140, 30),
                max_coalesce_us: 0,
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            event_tx,
        );
        worker.set_visible(true);

        let wheel_down_wide = TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelDown),
            col: 120,
            row: 12,
            modifiers: Modifiers::default(),
            pixel: Some((960, 240)),
        };

        // 1. Legacy `?47h` alt screen + `?1h` AppCursor: lock-free `mode_flags()` & `encode_input()`
        //    must reflect ALT_SCREEN and emit `\x1bOB` immediately.
        out_tx
            .send(Bytes::from_static(b"\x1b[?47h\x1b[?1hALT47"))
            .await
            .expect("send ?47h");
        for _ in 0..100 {
            if worker.mode_flags().contains(TerminalModeFlags::ALT_SCREEN) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(worker.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));
        assert_eq!(worker.encode_input(&wheel_down_wide), b"\x1bOB");

        // 2. URXVT `1015` + `1000` mouse mode mirrored atomically via `extra_mouse_modes`.
        out_tx
            .send(Bytes::from_static(b"\x1b[?1000h\x1b[?1015h"))
            .await
            .expect("send ?1015h");
        for _ in 0..100 {
            if worker.encode_input(&wheel_down_wide) == b"\x1b[97;121;13M" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(worker.encode_input(&wheel_down_wide), b"\x1b[97;121;13M");

        // 3. SGR-Pixel `1016` overrides URXVT and emits pixel coordinates lock-free.
        out_tx
            .send(Bytes::from_static(b"\x1b[?1016h"))
            .await
            .expect("send ?1016h");
        for _ in 0..100 {
            if worker.encode_input(&wheel_down_wide) == b"\x1b[<65;960;240M" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(worker.encode_input(&wheel_down_wide), b"\x1b[<65;960;240M");

        // 4. Disable `1016` and `1000`, enable DECSET `9` (X10 compat) -> emits 6-byte ASCII safe packet.
        out_tx
            .send(Bytes::from_static(b"\x1b[?1016l\x1b[?1000l\x1b[?9h"))
            .await
            .expect("send ?9h");
        for _ in 0..100 {
            let enc = worker.encode_input(&wheel_down_wide);
            if enc.len() == 6 && enc.starts_with(b"\x1b[M") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let decset9_enc = worker.encode_input(&wheel_down_wide);
        assert_eq!(decset9_enc.len(), 6);
        assert!(decset9_enc.starts_with(b"\x1b[Ma"));
        assert!(
            decset9_enc[3..].iter().all(|&b| (0x20..=0x7E).contains(&b)),
            "DECSET 9 wheel coordinates must remain 7-bit printable ASCII: {decset9_enc:?}"
        );

        // 5. Leave `?47l` + `?9l` + `?1l` -> returns to primary screen cleanly.
        out_tx
            .send(Bytes::from_static(b"\x1b[?9l\x1b[?1l\x1b[?47l"))
            .await
            .expect("send ?47l");
        for _ in 0..100 {
            if !worker.mode_flags().contains(TerminalModeFlags::ALT_SCREEN) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(!worker.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));
        assert_eq!(worker.encode_input(&wheel_down_wide), b"");

        worker.close();
    }
}
