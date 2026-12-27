//! Non-blocking runtime bridge connecting [`pawsh_plugin_api::TerminalOutputObserverRegistry`]
//! (used by `pawsh.triggers`, `pawsh.recorder`, and `pawsh.ai`) to every active session's
//! [`SessionWorkerHandle`] (`subscribe_line_observer` / `subscribe_raw_output_observer`).
//!
//! ## Performance & Threading Invariants
//! - **Zero overhead when idle / no observer plugins active**: when
//!   `observers.is_empty()` is true, zero subscriptions are installed on `SessionWorkerHandle`,
//!   keeping `pawsh-term`'s `ObserverHub::observe_bytes` on its ~1ns atomic fast path.
//! - **Raw I/O chunks stay completely off GPUI**: `subscribe_raw_output_observer` feeds
//!   `observers.notify_raw_chunk(&ev)` directly on the Tokio I/O runtime (zero UI thread hops,
//!   zero `cx.notify()` calls during high-throughput output floods).
//! - **Completed output lines forward boundedly to GPUI**: `subscribe_line_observer` converts
//!   each [`ObservedLine`] with a strictly monotonic per-session `line_seq` (avoiding
//!   deduplication collisions on bursty lines within the same millisecond) and pushes into a
//!   bounded [`ObserverLineQueue`] (`OBSERVER_LINE_CHANNEL_CAPACITY`) without ever blocking
//!   the PTY reader! The queue also supports synchronous draining right before dispatching
//!   `HostEvent::CommandFinished` so `pawsh.ai` always sees the complete failed command tail.
//! - **Clean teardown**: `detach_session`, `cleanup_session`, and `Drop` unsubscribe every
//!   [`ObserverId`] and abort all bridge tasks immediately on pane/tab close or window teardown.

use parking_lot::Mutex;
use pawsh_core::{PaneId, SessionId};
use pawsh_plugin_api::{
    ObserverInterest, TerminalLineEvent, TerminalOutputObserverRegistry, TerminalRawChunkEvent,
};
use pawsh_term::observers::{DEFAULT_OBSERVER_CAPACITY, ObserverId};
use pawsh_term::worker::SessionWorkerHandle;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::runtime::Runtime;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// Bounded capacity for completed output lines queued from Tokio worker observers to GPUI.
pub const OBSERVER_LINE_CHANNEL_CAPACITY: usize = 512;

/// Completed output line ready for GPUI-thread dispatch via `PluginHost::dispatch_line_output`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObserverLineForward {
    pub pane_id: Option<PaneId>,
    pub event: TerminalLineEvent,
}

/// Bounded lock-minimal MPSC queue shared between Tokio line-observer tasks and the workbench's
/// GPUI pump task (plus synchronous pre-`CommandFinished` drains).
#[derive(Clone)]
pub struct ObserverLineQueue {
    inner: Arc<ObserverLineQueueInner>,
}

struct ObserverLineQueueInner {
    items: Mutex<VecDeque<ObserverLineForward>>,
    notify: Notify,
    dropped: AtomicU64,
}

impl ObserverLineQueue {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(ObserverLineQueueInner {
                items: Mutex::new(VecDeque::with_capacity(64)),
                notify: Notify::new(),
                dropped: AtomicU64::new(0),
            }),
        }
    }

    /// Pushes one line without blocking; drops newest when full and increments `dropped_count()`.
    pub fn push_bounded(&self, item: ObserverLineForward) -> bool {
        let mut guard = self.inner.items.lock();
        if guard.len() >= OBSERVER_LINE_CHANNEL_CAPACITY {
            self.inner.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let was_empty = guard.is_empty();
        guard.push_back(item);
        drop(guard);
        if was_empty {
            self.inner.notify.notify_one();
        }
        true
    }

    /// Awaits until at least one line is available in the queue.
    pub async fn wait_for_items(&self) {
        loop {
            let notified = self.inner.notify.notified();
            if !self.inner.items.lock().is_empty() {
                return;
            }
            notified.await;
        }
    }

    /// Drains up to `max_items` queued lines in FIFO order.
    pub fn drain_up_to(&self, max_items: usize) -> Vec<ObserverLineForward> {
        let mut guard = self.inner.items.lock();
        if guard.is_empty() || max_items == 0 {
            return Vec::new();
        }
        let take = guard.len().min(max_items);
        let mut out = Vec::with_capacity(take);
        for _ in 0..take {
            if let Some(item) = guard.pop_front() {
                out.push(item);
            }
        }
        out
    }

    /// Total lines dropped due to extreme UI backpressure.
    #[inline]
    #[must_use]
    pub fn dropped_count(&self) -> u64 {
        self.inner.dropped.load(Ordering::Relaxed)
    }

    /// Returns `true` when no lines are currently pending.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.items.lock().is_empty()
    }
}

impl Default for ObserverLineQueue {
    fn default() -> Self {
        Self::new()
    }
}

struct SessionObserverBinding {
    worker: SessionWorkerHandle,
    line_observer_id: Option<ObserverId>,
    raw_observer_id: Option<ObserverId>,
    line_task: Option<JoinHandle<()>>,
    raw_task: Option<JoinHandle<()>>,
}

impl SessionObserverBinding {
    fn detach_line(&mut self) {
        if let Some(id) = self.line_observer_id.take() {
            self.worker.unsubscribe_line_observer(id);
        }
        if let Some(task) = self.line_task.take() {
            task.abort();
        }
    }

    fn detach_raw(&mut self) {
        if let Some(id) = self.raw_observer_id.take() {
            self.worker.unsubscribe_raw_output_observer(id);
        }
        if let Some(task) = self.raw_task.take() {
            task.abort();
        }
    }

    fn teardown(&mut self) {
        self.detach_line();
        self.detach_raw();
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.line_task.is_none() && self.raw_task.is_none()
    }
}

/// Manages per-session observer subscriptions linking live `SessionWorkerHandle`s to
/// [`TerminalOutputObserverRegistry`], attaching `line_task` and `raw_task` independently
/// according to [`ObserverInterest`] so idle/empty interest preserves `pawsh-term`'s ~1ns fast path.
pub struct SessionObserverBridge {
    runtime: Arc<Runtime>,
    observers: Arc<TerminalOutputObserverRegistry>,
    line_queue: ObserverLineQueue,
    bindings: HashMap<SessionId, SessionObserverBinding>,
    line_seq_counters: HashMap<SessionId, Arc<AtomicU64>>,
    hook_line_subscribers: bool,
}

impl SessionObserverBridge {
    /// Creates a new observer bridge and returns the shared bounded [`ObserverLineQueue`]
    /// consumed by the workbench's GPUI pump task and pre-`CommandFinished` drains.
    pub fn new(
        runtime: Arc<Runtime>,
        observers: Arc<TerminalOutputObserverRegistry>,
    ) -> (Self, ObserverLineQueue) {
        let line_queue = ObserverLineQueue::new();
        (
            Self {
                runtime,
                observers,
                line_queue: line_queue.clone(),
                bindings: HashMap::new(),
                line_seq_counters: HashMap::new(),
                hook_line_subscribers: false,
            },
            line_queue,
        )
    }

    /// Updates whether any non-observer plugin explicitly subscribes to `HookFlags::ON_LINE_OUTPUT`
    /// (e.g. external Lua/WASM plugins) so `line_task` stays attached even if observer `LINE`
    /// interest is otherwise empty.
    #[inline]
    pub fn set_hook_line_subscribers(&mut self, active: bool) {
        self.hook_line_subscribers = active;
    }

    #[inline]
    fn desired_channels(&self) -> (bool, bool) {
        let interest = self.observers.interest();
        (
            interest.wants_line() || self.hook_line_subscribers,
            interest.wants_raw_output(),
        )
    }

    /// Returns `true` when `session_id` currently has any active worker observer subscription.
    #[inline]
    #[must_use]
    pub fn is_attached(&self, session_id: SessionId) -> bool {
        self.bindings.contains_key(&session_id)
    }

    /// Returns `true` when `session_id` currently has an active line observer subscription.
    #[inline]
    #[must_use]
    pub fn is_line_attached(&self, session_id: SessionId) -> bool {
        self.bindings
            .get(&session_id)
            .is_some_and(|b| b.line_task.is_some())
    }

    /// Returns `true` when `session_id` currently has an active raw-output observer subscription.
    #[inline]
    #[must_use]
    pub fn is_raw_attached(&self, session_id: SessionId) -> bool {
        self.bindings
            .get(&session_id)
            .is_some_and(|b| b.raw_task.is_some())
    }

    /// Returns the number of sessions currently attached with live observer subscriptions.
    #[inline]
    #[must_use]
    pub fn attached_session_count(&self) -> usize {
        self.bindings.len()
    }

    fn spawn_line_binding(
        &mut self,
        session_id: SessionId,
        pane_id: Option<PaneId>,
        worker: &SessionWorkerHandle,
    ) -> (ObserverId, JoinHandle<()>) {
        let seq_counter = Arc::clone(
            self.line_seq_counters
                .entry(session_id)
                .or_insert_with(|| Arc::new(AtomicU64::new(0))),
        );
        let line_sub = worker.subscribe_line_observer(DEFAULT_OBSERVER_CAPACITY);
        let (line_observer_id, mut line_rx, _line_dropped) = line_sub.into_parts();
        let queue = self.line_queue.clone();
        let line_task = self.runtime.spawn(async move {
            while let Some(observed) = line_rx.recv().await {
                let line_seq = seq_counter.fetch_add(1, Ordering::Relaxed) + 1;
                let raw_ansi = (!observed.raw.is_empty()).then(|| Vec::from(observed.raw));
                let event = TerminalLineEvent {
                    session_id: observed.session_id,
                    pane_id,
                    line_seq,
                    abs_line: Some(observed.abs_line),
                    text: observed.text,
                    truncated: false,
                    raw_ansi,
                    in_alt_screen: false,
                    timestamp_ms: observed.timestamp_unix_ms,
                };
                queue.push_bounded(ObserverLineForward { pane_id, event });
            }
        });
        (line_observer_id, line_task)
    }

    fn spawn_raw_binding(&self, worker: &SessionWorkerHandle) -> (ObserverId, JoinHandle<()>) {
        let raw_sub = worker.subscribe_raw_output_observer(DEFAULT_OBSERVER_CAPACITY);
        let (raw_observer_id, mut raw_rx, _raw_dropped) = raw_sub.into_parts();
        let observers = Arc::clone(&self.observers);
        let raw_task = self.runtime.spawn(async move {
            while let Some(chunk) = raw_rx.recv().await {
                if chunk.data.is_empty() || !observers.has_interest(ObserverInterest::RAW_OUTPUT) {
                    continue;
                }
                let raw_event = TerminalRawChunkEvent {
                    session_id: chunk.session_id,
                    is_output: true,
                    bytes: Vec::from(chunk.data),
                    timestamp_ms: chunk.timestamp_unix_ms,
                };
                observers.notify_raw_chunk(&raw_event);
            }
        });
        (raw_observer_id, raw_task)
    }

    /// Reconciles `line_task` and `raw_task` independently for `session_id` against current
    /// [`ObserverInterest`], preserving existing tasks whose interest did not change.
    fn reconcile_session(
        &mut self,
        session_id: SessionId,
        pane_id: Option<PaneId>,
        worker: &SessionWorkerHandle,
        want_line: bool,
        want_raw: bool,
    ) {
        if !want_line && !want_raw {
            self.detach_session(session_id);
            return;
        }

        let needs_line = want_line
            && self
                .bindings
                .get(&session_id)
                .is_none_or(|b| b.line_task.is_none());
        let needs_raw = want_raw
            && self
                .bindings
                .get(&session_id)
                .is_none_or(|b| b.raw_task.is_none());

        let new_line = needs_line.then(|| self.spawn_line_binding(session_id, pane_id, worker));
        let new_raw = needs_raw.then(|| self.spawn_raw_binding(worker));

        let binding = self
            .bindings
            .entry(session_id)
            .or_insert_with(|| SessionObserverBinding {
                worker: worker.clone(),
                line_observer_id: None,
                raw_observer_id: None,
                line_task: None,
                raw_task: None,
            });

        if !want_line {
            binding.detach_line();
        } else if let Some((id, task)) = new_line {
            binding.line_observer_id = Some(id);
            binding.line_task = Some(task);
        }

        if !want_raw {
            binding.detach_raw();
        } else if let Some((id, task)) = new_raw {
            binding.raw_observer_id = Some(id);
            binding.raw_task = Some(task);
        }

        if binding.is_empty() {
            self.bindings.remove(&session_id);
        }
    }

    /// Attaches line and/or raw-output observers to `worker` according to current
    /// [`ObserverInterest`]; tears down any stale binding and leaves the worker untouched
    /// (zero overhead) when interest is empty.
    pub fn attach_session(
        &mut self,
        session_id: SessionId,
        pane_id: Option<PaneId>,
        worker: &SessionWorkerHandle,
    ) {
        self.detach_session(session_id);
        let (want_line, want_raw) = self.desired_channels();
        self.reconcile_session(session_id, pane_id, worker, want_line, want_raw);
    }

    /// Unsubscribes and aborts observer tasks for `session_id` without resetting its monotonic
    /// sequence counter (appropriate for live tab detach or reconnect).
    pub fn detach_session(&mut self, session_id: SessionId) {
        if let Some(mut binding) = self.bindings.remove(&session_id) {
            binding.teardown();
        }
    }

    /// Permanently detaches observer subscriptions and drops per-session sequence state on close.
    pub fn cleanup_session(&mut self, session_id: SessionId) {
        self.detach_session(session_id);
        self.line_seq_counters.remove(&session_id);
    }

    /// Synchronizes observer subscriptions across all currently open sessions after live plugin
    /// activation/deactivation or dynamic [`ObserverInterest`] transitions (e.g. starting or
    /// stopping a `.cast` recording or toggling trigger rules mid-session).
    pub fn sync_sessions<'a>(
        &mut self,
        active_sessions: impl IntoIterator<Item = (SessionId, Option<PaneId>, &'a SessionWorkerHandle)>,
    ) {
        let (want_line, want_raw) = self.desired_channels();
        if !want_line && !want_raw {
            self.detach_all();
            return;
        }

        let mut live_ids = HashSet::new();
        let mut sessions: Vec<(SessionId, Option<PaneId>, SessionWorkerHandle)> = Vec::new();
        for (sid, pane_id, worker) in active_sessions {
            live_ids.insert(sid);
            sessions.push((sid, pane_id, worker.clone()));
        }

        let stale: Vec<SessionId> = self
            .bindings
            .keys()
            .copied()
            .filter(|sid| !live_ids.contains(sid))
            .collect();
        for sid in stale {
            self.detach_session(sid);
        }

        for (sid, pane_id, worker) in sessions {
            self.reconcile_session(sid, pane_id, &worker, want_line, want_raw);
        }
    }

    /// Unsubscribes every active binding and aborts all bridge tasks cleanly.
    pub fn detach_all(&mut self) {
        for (_, mut binding) in self.bindings.drain() {
            binding.teardown();
        }
    }
}

impl Drop for SessionObserverBridge {
    fn drop(&mut self) {
        self.detach_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use pawsh_core::{
        PluginId, SessionControlEvent, SessionTarget, SessionTransport, TerminalSize,
        TransportControl, TransportError, TransportStreams,
    };
    use pawsh_plugin_api::{HostAction, TerminalOutputObserver};
    use pawsh_term::worker::WorkerConfig;
    use std::future::Future;
    use std::pin::Pin;
    use std::time::Duration;
    use tokio::sync::mpsc;

    struct ChannelMockTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<Bytes>>>,
    }

    impl SessionTransport for ChannelMockTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }

        fn target(&self) -> &SessionTarget {
            &self.target
        }

        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self
                .out_rx
                .lock()
                .take()
                .expect("mock transport started once");
            Box::pin(async move {
                let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
                drop(ctrl_tx);
                Ok(TransportStreams {
                    output_rx: out_rx,
                    control_rx: ctrl_rx,
                })
            })
        }

        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            _data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }

        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }

        fn send_control(&self, _control: TransportControl) -> Result<(), TransportError> {
            Ok(())
        }

        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    struct RecordingObserver {
        raw_chunks: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl TerminalOutputObserver for RecordingObserver {
        fn on_line_output(&self, _event: &TerminalLineEvent) -> Vec<HostAction> {
            Vec::new()
        }

        fn on_raw_chunk(&self, event: &TerminalRawChunkEvent) {
            self.raw_chunks.lock().push(event.bytes.clone());
        }
    }

    #[test]
    fn bridge_skips_subscription_when_zero_observers_and_forwards_when_active() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio runtime"),
        );

        let sid = SessionId::new();
        let pid = PaneId::new();
        let (out_tx, out_rx) = mpsc::channel::<Bytes>(32);
        let (ctrl_tx, _ctrl_rx) = mpsc::unbounded_channel();
        let transport: Box<dyn SessionTransport> = Box::new(ChannelMockTransport {
            session_id: sid,
            target: SessionTarget::local_default(),
            out_rx: Mutex::new(Some(out_rx)),
        });
        let worker = SessionWorkerHandle::spawn(
            rt.handle(),
            sid,
            transport,
            WorkerConfig::default(),
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            ctrl_tx,
        );

        let registry = Arc::new(TerminalOutputObserverRegistry::new());
        let (mut bridge, line_queue) =
            SessionObserverBridge::new(Arc::clone(&rt), Arc::clone(&registry));

        // 1. With zero registered observers, attaching installs ZERO worker subscriptions.
        bridge.attach_session(sid, Some(pid), &worker);
        assert!(!bridge.is_attached(sid));
        assert_eq!(bridge.attached_session_count(), 0);

        // 2. Register an observer and sync: bridge attaches immediately and forwards lines + raw chunks.
        let raw_chunks = Arc::new(Mutex::new(Vec::new()));
        registry.register(
            PluginId::from("pawsh.test"),
            Arc::new(RecordingObserver {
                raw_chunks: Arc::clone(&raw_chunks),
            }),
        );
        bridge.sync_sessions([(sid, Some(pid), &worker)]);
        assert!(bridge.is_attached(sid));
        assert_eq!(bridge.attached_session_count(), 1);

        rt.block_on(async {
            out_tx
                .send(Bytes::from_static(b"line one\r\nline two\r\n"))
                .await
                .unwrap();

            let mut collected = Vec::new();
            for _ in 0..80 {
                collected.extend(line_queue.drain_up_to(64));
                if collected.len() >= 2 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(
                collected.len() >= 2,
                "expected 2 forwarded lines, got {}",
                collected.len()
            );
            assert_eq!(collected[0].pane_id, Some(pid));
            assert_eq!(collected[0].event.text, "line one");
            assert_eq!(collected[1].event.text, "line two");
            assert!(
                collected[1].event.line_seq > collected[0].event.line_seq,
                "burst lines must carry strictly monotonic line_seq"
            );

            for _ in 0..40 {
                if !raw_chunks.lock().is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let combined: Vec<u8> = raw_chunks.lock().concat();
            assert!(
                String::from_utf8_lossy(&combined).contains("line one"),
                "expected raw chunk observer to capture PTY bytes"
            );
        });

        // 3. Unregister observer & resync -> zero subscriptions again (zero overhead restored).
        registry.unregister_owner(&PluginId::from("pawsh.test"));
        bridge.sync_sessions([(sid, Some(pid), &worker)]);
        assert!(!bridge.is_attached(sid));
        assert_eq!(bridge.attached_session_count(), 0);

        worker.close();
    }

    struct DynamicInterestObserver {
        bits: Arc<std::sync::atomic::AtomicU8>,
        raw_chunks: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl TerminalOutputObserver for DynamicInterestObserver {
        fn interest(&self) -> ObserverInterest {
            ObserverInterest::from_bits_truncate(self.bits.load(Ordering::Acquire))
        }

        fn on_line_output(&self, _event: &TerminalLineEvent) -> Vec<HostAction> {
            Vec::new()
        }

        fn on_raw_chunk(&self, event: &TerminalRawChunkEvent) {
            self.raw_chunks.lock().push(event.bytes.clone());
        }
    }

    #[test]
    fn bridge_attaches_line_and_raw_channels_independently_by_dynamic_interest() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio runtime"),
        );

        let sid = SessionId::new();
        let pid = PaneId::new();
        let (out_tx, out_rx) = mpsc::channel::<Bytes>(32);
        let (ctrl_tx, _ctrl_rx) = mpsc::unbounded_channel();
        let transport: Box<dyn SessionTransport> = Box::new(ChannelMockTransport {
            session_id: sid,
            target: SessionTarget::local_default(),
            out_rx: Mutex::new(Some(out_rx)),
        });
        let worker = SessionWorkerHandle::spawn(
            rt.handle(),
            sid,
            transport,
            WorkerConfig::default(),
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            ctrl_tx,
        );

        let registry = Arc::new(TerminalOutputObserverRegistry::new());
        let (mut bridge, line_queue) =
            SessionObserverBridge::new(Arc::clone(&rt), Arc::clone(&registry));

        let interest_bits = Arc::new(std::sync::atomic::AtomicU8::new(
            ObserverInterest::EMPTY.bits(),
        ));
        let raw_chunks = Arc::new(Mutex::new(Vec::new()));
        registry.register(
            PluginId::from("pawsh.dynamic"),
            Arc::new(DynamicInterestObserver {
                bits: Arc::clone(&interest_bits),
                raw_chunks: Arc::clone(&raw_chunks),
            }),
        );

        // 1. Registered observer with EMPTY interest installs ZERO subscriptions (~1ns PTY fast path).
        bridge.sync_sessions([(sid, Some(pid), &worker)]);
        assert!(!bridge.is_attached(sid));
        assert!(!bridge.is_line_attached(sid));
        assert!(!bridge.is_raw_attached(sid));

        // 2. Enable LINE only -> line_task attaches, raw_task stays detached!
        interest_bits.store(ObserverInterest::LINE.bits(), Ordering::Release);
        registry.refresh_interest();
        bridge.sync_sessions([(sid, Some(pid), &worker)]);
        assert!(bridge.is_line_attached(sid));
        assert!(!bridge.is_raw_attached(sid));

        // 3. Upgrade mid-session to LINE | RAW_OUTPUT -> raw_task attaches alongside line_task.
        interest_bits.store(
            (ObserverInterest::LINE | ObserverInterest::RAW_OUTPUT).bits(),
            Ordering::Release,
        );
        registry.refresh_interest();
        bridge.sync_sessions([(sid, Some(pid), &worker)]);
        assert!(bridge.is_line_attached(sid));
        assert!(bridge.is_raw_attached(sid));

        rt.block_on(async {
            out_tx.send(Bytes::from_static(b"hello\r\n")).await.unwrap();
            for _ in 0..50 {
                if !line_queue.is_empty() && !raw_chunks.lock().is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        assert_ne!(line_queue.drain_up_to(8).len(), 0);
        assert_ne!(raw_chunks.lock().len(), 0);

        // 4. Downgrade to RAW_OUTPUT only -> line_task detaches, raw_task stays attached.
        interest_bits.store(ObserverInterest::RAW_OUTPUT.bits(), Ordering::Release);
        registry.refresh_interest();
        bridge.sync_sessions([(sid, Some(pid), &worker)]);
        assert!(!bridge.is_line_attached(sid));
        assert!(bridge.is_raw_attached(sid));

        // 5. Downgrade back to EMPTY -> both detach cleanly (0 sessions tracked).
        interest_bits.store(ObserverInterest::EMPTY.bits(), Ordering::Release);
        registry.refresh_interest();
        bridge.sync_sessions([(sid, Some(pid), &worker)]);
        assert!(!bridge.is_attached(sid));
        assert_eq!(bridge.attached_session_count(), 0);

        worker.close();
    }
}
