//! Non-blocking, bounded line-observer and raw-output observer hook points for
//! `TerminalEngine` and `SessionWorkerHandle`.
//!
//! Designed for plugins such as `pawsh-plugin-triggers` (regex/pattern triggers on completed
//! output lines) and `pawsh-plugin-recorder` (asciinema v2 session recording) without EVER
//! stalling the VTE parsing hot path:
//! - When zero observers are registered, `observe_bytes` exits after a single `Relaxed` atomic load.
//! - Dispatch strictly uses bounded `mpsc::Sender::try_send`; slow consumers drop excess events
//!   and increment their per-subscription `dropped_count()` telemetry counter.
//! - Dropped receivers are pruned automatically on the next observation pass.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_core::{SessionId, TerminalSize};
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;

/// Default bounded channel capacity for line and raw-output observer subscriptions.
pub const DEFAULT_OBSERVER_CAPACITY: usize = 256;

/// Minimum allowed bounded observer channel capacity.
pub const MIN_OBSERVER_CAPACITY: usize = 16;

/// Maximum allowed bounded observer channel capacity.
pub const MAX_OBSERVER_CAPACITY: usize = 8_192;

/// Maximum bytes buffered for a single incomplete output line before forcing a bounded flush.
const MAX_LINE_BUFFER_BYTES: usize = 16 * 1024;

/// Unique identifier for a registered line or raw-output observer subscription.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObserverId(pub u64);

/// Completed output line delivered to non-blocking line observers (e.g. triggers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedLine {
    pub session_id: SessionId,
    /// Monotonic line sequence / absolute line coordinate when emitted.
    pub abs_line: u64,
    /// ANSI-stripped UTF-8 line text with trailing `\r` removed.
    pub text: String,
    /// Original raw bytes for the line (bounded to `16 KiB`).
    pub raw: Bytes,
    /// Unix epoch timestamp in milliseconds when observed.
    pub timestamp_unix_ms: u64,
}

/// Raw PTY/SSH output chunk delivered to non-blocking raw-output observers (e.g. recorder).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedRawOutput {
    pub session_id: SessionId,
    /// Raw terminal output bytes (`Bytes::clone` is O(1) refcount bump).
    pub data: Bytes,
    /// Terminal grid dimensions at observation time.
    pub size: TerminalSize,
    /// Monotonic elapsed duration since the observer hub started.
    pub elapsed: Duration,
    /// Unix epoch timestamp in milliseconds when observed.
    pub timestamp_unix_ms: u64,
}

/// Handle owning a bounded observer [`mpsc::Receiver`] and its non-blocking drop counter.
#[derive(Debug)]
pub struct ObserverSubscription<T> {
    pub id: ObserverId,
    pub rx: mpsc::Receiver<T>,
    dropped: Arc<AtomicU64>,
}

impl<T> ObserverSubscription<T> {
    /// Total number of events dropped due to this subscriber's bounded queue being full.
    #[inline]
    pub fn dropped_count(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Consumes the subscription handle into `(id, receiver, dropped_counter)`.
    pub fn into_parts(self) -> (ObserverId, mpsc::Receiver<T>, Arc<AtomicU64>) {
        (self.id, self.rx, self.dropped)
    }
}

struct SubscriberEntry<T> {
    id: ObserverId,
    tx: mpsc::Sender<T>,
    dropped: Arc<AtomicU64>,
}

/// Lightweight streaming ANSI stripper + line splitter with bounded memory per incomplete line.
#[derive(Default)]
struct LineAccumulator {
    raw_buf: Vec<u8>,
    plain_buf: Vec<u8>,
    esc_state: StripState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum StripState {
    #[default]
    Ground,
    SawEsc,
    /// Skips the single trailing byte of a 3-byte ESC sequence (e.g. `ESC ( B`, `ESC ) 0`, `ESC # 8`).
    SkipOne,
    InCsi,
    InOsc {
        saw_esc: bool,
    },
    InDcsOrStr {
        saw_esc: bool,
    },
}

impl LineAccumulator {
    fn reset(&mut self) {
        self.raw_buf.clear();
        self.plain_buf.clear();
        self.esc_state = StripState::Ground;
    }

    fn feed<F>(&mut self, bytes: &[u8], mut on_line: F)
    where
        F: FnMut(String, Bytes),
    {
        for &b in bytes {
            if b == b'\n' {
                self.flush_line(&mut on_line);
                continue;
            }
            if self.raw_buf.len() < MAX_LINE_BUFFER_BYTES {
                self.raw_buf.push(b);
            }
            self.feed_strip_byte(b);

            if self.raw_buf.len() >= MAX_LINE_BUFFER_BYTES {
                self.flush_line(&mut on_line);
            }
        }
    }

    fn flush_line<F>(&mut self, on_line: &mut F)
    where
        F: FnMut(String, Bytes),
    {
        if self.raw_buf.ends_with(b"\r") {
            self.raw_buf.pop();
        }
        while self.plain_buf.ends_with(b"\r") {
            self.plain_buf.pop();
        }
        let text = String::from_utf8_lossy(&self.plain_buf).into_owned();
        let raw = Bytes::copy_from_slice(&self.raw_buf);
        self.raw_buf.clear();
        self.plain_buf.clear();
        on_line(text, raw);
    }

    fn feed_strip_byte(&mut self, b: u8) {
        match self.esc_state {
            StripState::Ground => match b {
                0x1b => self.esc_state = StripState::SawEsc,
                // Carriage return and other C0/DEL control bytes are omitted from plain text.
                b'\r' | 0x00..=0x08 | 0x0b..=0x0c | 0x0e..=0x1a | 0x1c..=0x1f | 0x7f => {}
                _ => {
                    if self.plain_buf.len() < MAX_LINE_BUFFER_BYTES {
                        self.plain_buf.push(b);
                    }
                }
            },
            StripState::SawEsc => match b {
                b'[' => self.esc_state = StripState::InCsi,
                b']' => self.esc_state = StripState::InOsc { saw_esc: false },
                b'P' | b'_' | b'^' | b'X' => {
                    self.esc_state = StripState::InDcsOrStr { saw_esc: false };
                }
                // 3-byte ESC charset designator / DEC line attribute (e.g. `ESC ( B`, `ESC ) 0`, `ESC # 8`):
                // skip the 1-byte designator that follows before returning to Ground.
                b'(' | b')' | b'*' | b'+' | b'#' => {
                    self.esc_state = StripState::SkipOne;
                }
                _ => self.esc_state = StripState::Ground,
            },
            StripState::SkipOne => {
                self.esc_state = StripState::Ground;
            }
            StripState::InCsi => {
                if (0x40..=0x7E).contains(&b) {
                    self.esc_state = StripState::Ground;
                }
            }
            StripState::InOsc { saw_esc } => {
                if b == 0x07 || (saw_esc && b == b'\\') {
                    self.esc_state = StripState::Ground;
                } else {
                    self.esc_state = StripState::InOsc { saw_esc: b == 0x1b };
                }
            }
            StripState::InDcsOrStr { saw_esc } => {
                if saw_esc && b == b'\\' {
                    self.esc_state = StripState::Ground;
                } else {
                    self.esc_state = StripState::InDcsOrStr { saw_esc: b == 0x1b };
                }
            }
        }
    }
}

/// Shared non-blocking observer registry attached to a [`crate::TerminalEngine`] / [`crate::SessionWorkerHandle`].
pub struct ObserverHub {
    session_id: Mutex<SessionId>,
    started_at: Instant,
    next_id: AtomicU64,
    line_count: AtomicUsize,
    raw_count: AtomicUsize,
    line_subs: Mutex<Vec<SubscriberEntry<ObservedLine>>>,
    raw_subs: Mutex<Vec<SubscriberEntry<ObservedRawOutput>>>,
    line_acc: Mutex<LineAccumulator>,
    line_seq: AtomicU64,
}

impl Default for ObserverHub {
    fn default() -> Self {
        Self::new(SessionId::new())
    }
}

impl ObserverHub {
    /// Creates a new empty observer hub for `session_id`.
    pub fn new(session_id: SessionId) -> Self {
        Self {
            session_id: Mutex::new(session_id),
            started_at: Instant::now(),
            next_id: AtomicU64::new(1),
            line_count: AtomicUsize::new(0),
            raw_count: AtomicUsize::new(0),
            line_subs: Mutex::new(Vec::new()),
            raw_subs: Mutex::new(Vec::new()),
            line_acc: Mutex::new(LineAccumulator::default()),
            line_seq: AtomicU64::new(0),
        }
    }

    /// Updates the session identifier stamped onto future observed events.
    pub fn set_session_id(&self, session_id: SessionId) {
        *self.session_id.lock() = session_id;
    }

    /// Returns `true` if at least one line observer is currently registered.
    #[inline]
    pub fn has_line_observers(&self) -> bool {
        self.line_count.load(Ordering::Relaxed) > 0
    }

    /// Returns `true` if at least one raw-output observer is currently registered.
    #[inline]
    pub fn has_raw_output_observers(&self) -> bool {
        self.raw_count.load(Ordering::Relaxed) > 0
    }

    /// Subscribes a non-blocking, bounded completed-line observer.
    pub fn subscribe_line(&self, capacity: usize) -> ObserverSubscription<ObservedLine> {
        let cap = capacity.clamp(MIN_OBSERVER_CAPACITY, MAX_OBSERVER_CAPACITY);
        let (tx, rx) = mpsc::channel(cap);
        let id = ObserverId(self.next_id.fetch_add(1, Ordering::Relaxed));
        let dropped = Arc::new(AtomicU64::new(0));
        let mut subs = self.line_subs.lock();
        subs.push(SubscriberEntry {
            id,
            tx,
            dropped: Arc::clone(&dropped),
        });
        self.line_count.store(subs.len(), Ordering::Release);
        ObserverSubscription { id, rx, dropped }
    }

    /// Removes a previously registered line observer by [`ObserverId`].
    pub fn unsubscribe_line(&self, id: ObserverId) -> bool {
        let mut subs = self.line_subs.lock();
        let before = subs.len();
        subs.retain(|s| s.id != id);
        let removed = subs.len() != before;
        self.line_count.store(subs.len(), Ordering::Release);
        if subs.is_empty() {
            self.line_acc.lock().reset();
        }
        removed
    }

    /// Subscribes a non-blocking, bounded raw-output observer.
    pub fn subscribe_raw_output(&self, capacity: usize) -> ObserverSubscription<ObservedRawOutput> {
        let cap = capacity.clamp(MIN_OBSERVER_CAPACITY, MAX_OBSERVER_CAPACITY);
        let (tx, rx) = mpsc::channel(cap);
        let id = ObserverId(self.next_id.fetch_add(1, Ordering::Relaxed));
        let dropped = Arc::new(AtomicU64::new(0));
        let mut subs = self.raw_subs.lock();
        subs.push(SubscriberEntry {
            id,
            tx,
            dropped: Arc::clone(&dropped),
        });
        self.raw_count.store(subs.len(), Ordering::Release);
        ObserverSubscription { id, rx, dropped }
    }

    /// Removes a previously registered raw-output observer by [`ObserverId`].
    pub fn unsubscribe_raw_output(&self, id: ObserverId) -> bool {
        let mut subs = self.raw_subs.lock();
        let before = subs.len();
        subs.retain(|s| s.id != id);
        let removed = subs.len() != before;
        self.raw_count.store(subs.len(), Ordering::Release);
        removed
    }

    /// Resets any partial incomplete line buffered for line observers (e.g. on terminal RIS reset).
    pub fn reset_line_buffer(&self) {
        if self.has_line_observers() {
            self.line_acc.lock().reset();
        }
    }

    /// Dispatches `bytes` to any active raw-output and/or line observers without ever blocking.
    ///
    /// Fast path when no observers are subscribed: two `Relaxed` atomic loads (~1 ns, 0 allocs).
    #[inline]
    pub fn observe_bytes(&self, bytes: &[u8], size: TerminalSize, abs_line_hint: u64) {
        if bytes.is_empty() {
            return;
        }
        let has_raw = self.raw_count.load(Ordering::Relaxed) > 0;
        let has_line = self.line_count.load(Ordering::Relaxed) > 0;
        if !has_raw && !has_line {
            return;
        }
        self.observe_bytes_slow(bytes, size, abs_line_hint, has_raw, has_line);
    }

    #[cold]
    fn observe_bytes_slow(
        &self,
        bytes: &[u8],
        size: TerminalSize,
        abs_line_hint: u64,
        has_raw: bool,
        has_line: bool,
    ) {
        let session_id = *self.session_id.lock();
        let ts = now_unix_ms();

        if has_raw {
            let event = ObservedRawOutput {
                session_id,
                data: Bytes::copy_from_slice(bytes),
                size,
                elapsed: self.started_at.elapsed(),
                timestamp_unix_ms: ts,
            };
            let mut subs = self.raw_subs.lock();
            subs.retain(|sub| match sub.tx.try_send(event.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) => {
                    sub.dropped.fetch_add(1, Ordering::Relaxed);
                    true
                }
                Err(TrySendError::Closed(_)) => false,
            });
            self.raw_count.store(subs.len(), Ordering::Release);
        }

        if has_line {
            let mut completed: Vec<(String, Bytes)> = Vec::new();
            {
                let mut acc = self.line_acc.lock();
                acc.feed(bytes, |text, raw| completed.push((text, raw)));
            }
            if !completed.is_empty() {
                let mut subs = self.line_subs.lock();
                for (text, raw) in completed {
                    let seq = self.line_seq.fetch_add(1, Ordering::Relaxed);
                    let abs_line = abs_line_hint.max(seq);
                    let ev = ObservedLine {
                        session_id,
                        abs_line,
                        text,
                        raw,
                        timestamp_unix_ms: ts,
                    };
                    subs.retain(|sub| match sub.tx.try_send(ev.clone()) {
                        Ok(()) => true,
                        Err(TrySendError::Full(_)) => {
                            sub.dropped.fetch_add(1, Ordering::Relaxed);
                            true
                        }
                        Err(TrySendError::Closed(_)) => false,
                    });
                }
                self.line_count.store(subs.len(), Ordering::Release);
                if subs.is_empty() {
                    self.line_acc.lock().reset();
                }
            }
        }
    }
}

#[inline]
fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_observer_strips_ansi_and_handles_chunk_boundaries() {
        let sid = SessionId::new();
        let hub = ObserverHub::new(sid);
        let mut sub = hub.subscribe_line(32);
        let sz = TerminalSize::new(80, 24);

        hub.observe_bytes(b"\x1b[31mERR", sz, 0);
        hub.observe_bytes(b"OR\x1b[0m: build ", sz, 0);
        hub.observe_bytes(b"failed\r\n\x1b]0;title\x07ok line\n", sz, 1);

        let l1 = sub.rx.try_recv().expect("line 1");
        assert_eq!(l1.session_id, sid);
        assert_eq!(l1.text, "ERROR: build failed");
        assert_eq!(l1.raw.as_ref(), b"\x1b[31mERROR\x1b[0m: build failed");

        let l2 = sub.rx.try_recv().expect("line 2");
        assert_eq!(l2.text, "ok line");
        assert_eq!(sub.dropped_count(), 0);
    }

    #[test]
    fn bounded_observers_never_block_and_count_drops_and_auto_prune() {
        let hub = ObserverHub::new(SessionId::new());
        let sub_raw = hub.subscribe_raw_output(MIN_OBSERVER_CAPACITY);
        let sub_line = hub.subscribe_line(MIN_OBSERVER_CAPACITY);
        let sz = TerminalSize::new(80, 24);

        for i in 0..(MIN_OBSERVER_CAPACITY + 20) {
            hub.observe_bytes(format!("line {i}\n").as_bytes(), sz, i as u64);
        }

        assert_eq!(sub_raw.dropped_count(), 20);
        assert_eq!(sub_line.dropped_count(), 20);
        assert!(hub.has_raw_output_observers());
        assert!(hub.has_line_observers());

        // Dropping receivers auto-prunes subscribers on next observation.
        drop(sub_raw);
        drop(sub_line);
        hub.observe_bytes(b"after drop\n", sz, 100);
        assert!(!hub.has_raw_output_observers());
        assert!(!hub.has_line_observers());
    }

    #[test]
    fn line_observer_skips_charset_designator_byte_after_esc_paren() {
        let hub = ObserverHub::new(SessionId::new());
        let mut sub = hub.subscribe_line(16);
        let sz = TerminalSize::new(80, 24);

        // `tput sgr0` emits `\x1b(B\x1b[m`; `B` must NOT leak into plain text, even across chunk splits.
        hub.observe_bytes(b"hello\x1b(B\x1b[m world\x1b)0!\n", sz, 0);
        hub.observe_bytes(b"split\x1b(", sz, 1);
        hub.observe_bytes(b"Btail\x1b#8end\n", sz, 1);

        let l1 = sub.rx.try_recv().expect("line 1");
        assert_eq!(l1.text, "hello world!");
        let l2 = sub.rx.try_recv().expect("line 2");
        assert_eq!(l2.text, "splittailend");
    }
}
