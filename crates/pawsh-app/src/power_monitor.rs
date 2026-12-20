//! Lightweight cross-platform sleep/hibernation wake & network route change detector.
//!
//! Runs strictly on Pawsh's background `"pawsh-io"` Tokio runtime with zero packets sent
//! and zero UI-thread polling, emitting [`PowerNetEvent`]s whenever:
//! - The OS resumes from sleep or hibernation (detected via monotonic/wall-clock jump), OR
//! - The machine's default outbound route / local interface IP changes (kernel UDP route
//!   lookup — sends 0 bytes over the wire).

use std::net::{IpAddr, UdpSocket};
use std::time::{Duration, Instant, SystemTime};
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Polling cadence for lightweight clock-drift & local-route checks.
const MONITOR_INTERVAL: Duration = Duration::from_secs(2);
/// Clock jump threshold indicating the host resumed from sleep/hibernation.
const WAKE_JUMP_THRESHOLD: Duration = Duration::from_secs(6);
/// Minimum interval between consecutive wake/network notifications.
const DEBOUNCE_WINDOW: Duration = Duration::from_millis(1200);

/// Low-frequency OS power & network transition events forwarded to transports and plugins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerNetEvent {
    /// OS resumed from suspend, sleep, or hibernation.
    SystemWake,
    /// Host network interface / outbound route changed (`online == true` when a route exists).
    NetworkChanged { online: bool },
}

/// RAII handle that aborts the background monitor task cleanly on drop.
pub struct PowerMonitorGuard {
    handle: JoinHandle<()>,
}

impl Drop for PowerMonitorGuard {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

/// Starts the lightweight background sleep/wake & network-change monitor on `rt_handle`.
pub fn spawn_power_monitor(
    rt_handle: &Handle,
) -> (mpsc::UnboundedReceiver<PowerNetEvent>, PowerMonitorGuard) {
    let (tx, rx) = mpsc::unbounded_channel();
    let handle = rt_handle.spawn(run_monitor_loop(tx));
    (rx, PowerMonitorGuard { handle })
}

async fn run_monitor_loop(tx: mpsc::UnboundedSender<PowerNetEvent>) {
    let mut last_mono = Instant::now();
    let mut last_wall = SystemTime::now();
    let mut last_route = probe_local_route_ip();
    let mut last_emit = Instant::now().checked_sub(DEBOUNCE_WINDOW).unwrap();

    loop {
        tokio::time::sleep(MONITOR_INTERVAL).await;
        if tx.is_closed() {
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
        if wake_detected && now_mono.saturating_duration_since(last_emit) >= DEBOUNCE_WINDOW {
            last_emit = now_mono;
            tracing::info!(
                mono_ms = mono_dt.as_millis() as u64,
                wall_ms = wall_dt.as_millis() as u64,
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
            if now_mono.saturating_duration_since(last_emit) >= DEBOUNCE_WINDOW || !wake_detected {
                last_emit = now_mono;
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
}
