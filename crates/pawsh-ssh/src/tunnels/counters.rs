//! Lock-free atomic traffic counters and zero-allocation `CountingIo<T>` wrapper
//! for SSH port-forwarding tunnels.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Per-tunnel lock-free traffic and connection counters updated on the forwarding hot path.
#[derive(Debug, Default)]
pub struct TunnelCounters {
    /// Bytes sent from local side to remote side (`local -> remote`).
    pub bytes_tx: AtomicU64,
    /// Bytes received from remote side to local side (`remote -> local`).
    pub bytes_rx: AtomicU64,
    /// Currently open forwarded TCP connections.
    pub active_connections: AtomicU32,
    /// Cumulative accepted/established connections over this tunnel's lifetime.
    pub total_connections: AtomicU64,
    /// Cumulative failed dial/open attempts.
    pub failed_connections: AtomicU64,
}

impl TunnelCounters {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn add_tx(&self, n: u64) {
        self.bytes_tx.fetch_add(n, Ordering::Relaxed);
    }

    #[inline]
    pub fn add_rx(&self, n: u64) {
        self.bytes_rx.fetch_add(n, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_failed(&self) {
        self.failed_connections.fetch_add(1, Ordering::Relaxed);
    }

    /// Increments `active_connections` & `total_connections` and returns an RAII guard
    /// that decrements `active_connections` on drop.
    pub fn enter_connection(self: &Arc<Self>) -> ActiveConnectionGuard {
        self.active_connections.fetch_add(1, Ordering::Relaxed);
        self.total_connections.fetch_add(1, Ordering::Relaxed);
        ActiveConnectionGuard {
            counters: Arc::clone(self),
        }
    }

    /// Takes an instantaneous snapshot (rates computed relative to a previous snapshot if supplied).
    pub fn snapshot(&self, prev: Option<(u64, u64, f64)>) -> TunnelStatsSnapshot {
        let bytes_tx = self.bytes_tx.load(Ordering::Relaxed);
        let bytes_rx = self.bytes_rx.load(Ordering::Relaxed);
        let (tx_bytes_per_sec, rx_bytes_per_sec) = match prev {
            Some((prev_tx, prev_rx, elapsed_secs)) if elapsed_secs > 0.001 => {
                let dt = bytes_tx.saturating_sub(prev_tx) as f64 / elapsed_secs;
                let dr = bytes_rx.saturating_sub(prev_rx) as f64 / elapsed_secs;
                (rate_to_u64(dt), rate_to_u64(dr))
            }
            _ => (0, 0),
        };
        TunnelStatsSnapshot {
            bytes_tx,
            bytes_rx,
            tx_bytes_per_sec,
            rx_bytes_per_sec,
            active_connections: self.active_connections.load(Ordering::Relaxed),
            total_connections: self.total_connections.load(Ordering::Relaxed),
            failed_connections: self.failed_connections.load(Ordering::Relaxed),
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "non-negative throughput rate is clamped to >= 0.0 and saturates on f64-to-u64 conversion"
)]
fn rate_to_u64(rate: f64) -> u64 {
    rate.max(0.0).round() as u64
}

/// RAII guard decrementing `TunnelCounters::active_connections` when a forwarded connection ends.
pub struct ActiveConnectionGuard {
    counters: Arc<TunnelCounters>,
}

impl Drop for ActiveConnectionGuard {
    fn drop(&mut self) {
        self.counters
            .active_connections
            .fetch_sub(1, Ordering::Relaxed);
    }
}

/// Point-in-time traffic and connection statistics for a tunnel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TunnelStatsSnapshot {
    pub bytes_tx: u64,
    pub bytes_rx: u64,
    pub tx_bytes_per_sec: u64,
    pub rx_bytes_per_sec: u64,
    pub active_connections: u32,
    pub total_connections: u64,
    pub failed_connections: u64,
}

/// Direction convention for [`CountingIo`]:
/// - When wrapping a **local** TCP stream (`local_reads_are_tx = true`):
///   reads from local go to remote (`bytes_tx`), writes to local came from remote (`bytes_rx`).
/// - When wrapping a **remote** SSH channel (`local_reads_are_tx = false`):
///   reads from remote came from remote (`bytes_rx`), writes to remote go to remote (`bytes_tx`).
pub struct CountingIo<T> {
    inner: T,
    counters: Arc<TunnelCounters>,
    read_is_tx: bool,
}

impl<T> CountingIo<T> {
    pub fn wrap_local(inner: T, counters: Arc<TunnelCounters>) -> Self {
        Self {
            inner,
            counters,
            read_is_tx: true,
        }
    }

    pub fn wrap_remote(inner: T, counters: Arc<TunnelCounters>) -> Self {
        Self {
            inner,
            counters,
            read_is_tx: false,
        }
    }

    pub fn into_inner(self) -> T {
        self.inner
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for CountingIo<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let res = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &res {
            let n = (buf.filled().len() - before) as u64;
            if n > 0 {
                if self.read_is_tx {
                    self.counters.add_tx(n);
                } else {
                    self.counters.add_rx(n);
                }
            }
        }
        res
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for CountingIo<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let res = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = &res
            && *n > 0
        {
            if self.read_is_tx {
                self.counters.add_rx(*n as u64);
            } else {
                self.counters.add_tx(*n as u64);
            }
        }
        res
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
