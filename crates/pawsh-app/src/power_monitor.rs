//! Lightweight cross-platform sleep/hibernation wake & network route change detector.
//!
//! Runs strictly on Pawsh's background `"pawsh-io"` Tokio runtime with zero packets sent
//! and zero UI-thread polling, emitting [`PowerNetEvent`]s whenever:
//! - The OS resumes from sleep or hibernation (detected via monotonic/wall-clock jump), OR
//! - The machine's default outbound route / local interface IP changes (kernel UDP route
//!   lookup — sends 0 bytes over the wire).

use parking_lot::Mutex;
use std::net::{IpAddr, UdpSocket};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};
use tokio::runtime::Handle;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

/// Polling cadence for lightweight clock-drift & local-route checks.
const MONITOR_INTERVAL: Duration = Duration::from_secs(2);
/// Clock jump threshold indicating the host resumed from sleep/hibernation.
const WAKE_JUMP_THRESHOLD: Duration = Duration::from_secs(6);
/// Minimum interval between consecutive wake/network notifications.
const DEBOUNCE_WINDOW: Duration = Duration::from_millis(1200);
/// Broadcast ring capacity for low-frequency power/network events shared across windows.
const BROADCAST_CAPACITY: usize = 16;

/// Low-frequency OS power & network transition events forwarded to transports and plugins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerNetEvent {
    /// OS resumed from suspend, sleep, or hibernation.
    SystemWake,
    /// Host network interface / outbound route changed (`online == true` when a route exists).
    NetworkChanged { online: bool },
}

/// Process-wide singleton power/network monitor shared across every open Pawsh window so N
/// windows run at most **one** 2s background route/wake task instead of N duplicate tasks.
struct PowerMonitorHub {
    tx: broadcast::Sender<PowerNetEvent>,
    active_subscribers: usize,
    task: Option<JoinHandle<()>>,
}

static POWER_MONITOR_HUB: OnceLock<Mutex<PowerMonitorHub>> = OnceLock::new();

fn hub() -> &'static Mutex<PowerMonitorHub> {
    POWER_MONITOR_HUB.get_or_init(|| {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Mutex::new(PowerMonitorHub {
            tx,
            active_subscribers: 0,
            task: None,
        })
    })
}

/// RAII subscription handle that decrements the process-wide subscriber count on drop and
/// aborts the shared background monitor task cleanly when the last window closes.
pub struct PowerMonitorGuard {
    _private: (),
}

impl Drop for PowerMonitorGuard {
    fn drop(&mut self) {
        let mut guard = hub().lock();
        guard.active_subscribers = guard.active_subscribers.saturating_sub(1);
        if guard.active_subscribers == 0
            && let Some(handle) = guard.task.take()
        {
            handle.abort();
        }
    }
}

/// Subscribes to the process-wide singleton sleep/wake & network-change monitor, starting the
/// shared background loop on `rt_handle` if not already running.
pub fn subscribe_power_monitor(
    rt_handle: &Handle,
) -> (broadcast::Receiver<PowerNetEvent>, PowerMonitorGuard) {
    let mut guard = hub().lock();
    guard.active_subscribers = guard.active_subscribers.saturating_add(1);
    let rx = guard.tx.subscribe();
    let needs_spawn = guard.task.as_ref().is_none_or(JoinHandle::is_finished);
    if needs_spawn {
        let tx = guard.tx.clone();
        guard.task = Some(rt_handle.spawn(run_monitor_loop(tx)));
    }
    (rx, PowerMonitorGuard { _private: () })
}

/// Backward-compatible alias for [`subscribe_power_monitor`].
pub fn spawn_power_monitor(
    rt_handle: &Handle,
) -> (broadcast::Receiver<PowerNetEvent>, PowerMonitorGuard) {
    subscribe_power_monitor(rt_handle)
}

async fn run_monitor_loop(tx: broadcast::Sender<PowerNetEvent>) {
    let mut last_mono = Instant::now();
    let mut last_wall = SystemTime::now();
    let mut last_route = probe_local_route_ip();
    let mut last_emit: Option<Instant> = None;
    let debounce_elapsed = |last: Option<Instant>, now: Instant| {
        last.is_none_or(|prev| now.saturating_duration_since(prev) >= DEBOUNCE_WINDOW)
    };

    loop {
        tokio::time::sleep(MONITOR_INTERVAL).await;
        if tx.receiver_count() == 0 {
            break;
        }

        let now_mono = Instant::now();
        let now_wall = SystemTime::now();
        let mono_dt = now_mono.saturating_duration_since(last_mono);
        let wall_dt = now_wall.duration_since(last_wall).unwrap_or(Duration::ZERO);
        last_mono = now_mono;
        last_wall = now_wall;

        let wake_detected =
            detect_sleep_wake(mono_dt, wall_dt, MONITOR_INTERVAL, WAKE_JUMP_THRESHOLD);
        if wake_detected && debounce_elapsed(last_emit, now_mono) {
            last_emit = Some(now_mono);
            tracing::info!(
                mono_ms = u64::try_from(mono_dt.as_millis()).unwrap_or(u64::MAX),
                wall_ms = u64::try_from(wall_dt.as_millis()).unwrap_or(u64::MAX),
                "system sleep/hibernation resume detected"
            );
            if tx.send(PowerNetEvent::SystemWake).is_err() {
                break;
            }
        }

        let current_route = probe_local_route_ip();
        if current_route != last_route {
            let online = current_route.is_some();
            last_route = current_route;
            if debounce_elapsed(last_emit, now_mono) || !wake_detected {
                last_emit = Some(now_mono);
                tracing::info!(online, route = ?current_route, "host network route changed");
                if tx.send(PowerNetEvent::NetworkChanged { online }).is_err() {
                    break;
                }
            }
        }
    }
}

/// Pure wake-detection heuristic: returns `true` if either monotonic sleep overran
/// significantly (Windows/Linux pause monotonic or timer queues during S3/hibernate) or
/// wall-clock jumped ahead of monotonic time by `>= threshold` (macOS/Linux `CLOCK_MONOTONIC`).
#[inline]
pub(crate) fn detect_sleep_wake(
    mono_dt: Duration,
    wall_dt: Duration,
    expected_interval: Duration,
    threshold: Duration,
) -> bool {
    let mono_overrun = mono_dt.saturating_sub(expected_interval);
    let wall_overrun = wall_dt.saturating_sub(expected_interval);
    let skew = wall_dt.saturating_sub(mono_dt);
    mono_overrun >= threshold || wall_overrun >= threshold || skew >= threshold
}

/// Performs a zero-packet kernel routing table lookup to determine the active outbound
/// local IPv4/IPv6 interface address (`None` when completely offline).
fn probe_local_route_ip() -> Option<IpAddr> {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0")
        && sock.connect("1.1.1.1:53").is_ok()
        && let Ok(addr) = sock.local_addr()
        && !addr.ip().is_unspecified()
    {
        return Some(addr.ip());
    }
    if let Ok(sock) = UdpSocket::bind("[::]:0")
        && sock.connect("[2606:4700:4700::1111]:53").is_ok()
        && let Ok(addr) = sock.local_addr()
        && !addr.ip().is_unspecified()
    {
        return Some(addr.ip());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_sleep_wake_flags_monotonic_and_wall_jumps() {
        let interval = Duration::from_secs(2);
        let threshold = Duration::from_secs(6);

        // Normal 2s tick with minor scheduler jitter -> not a wake.
        assert!(!detect_sleep_wake(
            Duration::from_millis(2050),
            Duration::from_millis(2060),
            interval,
            threshold,
        ));

        // macOS/Linux style wall-clock jump while CLOCK_MONOTONIC paused during sleep.
        assert!(detect_sleep_wake(
            Duration::from_secs(2),
            Duration::from_secs(45),
            interval,
            threshold,
        ));

        // Windows style monotonic overrun after suspend/hibernate resume.
        assert!(detect_sleep_wake(
            Duration::from_secs(15),
            Duration::from_secs(15),
            interval,
            threshold,
        ));
    }

    #[test]
    fn singleton_monitor_shares_one_task_across_windows_and_aborts_on_last_drop() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime");

        let (mut rx1, guard1) = subscribe_power_monitor(rt.handle());
        let (mut rx2, guard2) = subscribe_power_monitor(rt.handle());

        {
            let h = hub().lock();
            assert!(h.active_subscribers >= 2);
            assert!(h.task.is_some());
            // Broadcasting through the singleton hub reaches both window receivers.
            let _ = h.tx.send(PowerNetEvent::SystemWake);
        }

        assert_eq!(rx1.try_recv(), Ok(PowerNetEvent::SystemWake));
        assert_eq!(rx2.try_recv(), Ok(PowerNetEvent::SystemWake));

        drop(guard1);
        {
            let h = hub().lock();
            assert!(h.active_subscribers >= 1);
            assert!(h.task.is_some());
        }

        drop(guard2);
        {
            let h = hub().lock();
            if h.active_subscribers == 0 {
                assert!(h.task.is_none());
            }
        }
    }
}
