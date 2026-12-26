//! Non-blocking background telemetry collector supporting both local (`sysinfo`) and
//! remote SSH (`RemoteCommandRunner` via `ServiceRegistry`) sessions.
//!
//! All system sampling and remote SSH exec probes execute off the GPUI UI thread,
//! publishing immutable [`TelemetrySnapshot`]s read lock-free / with microsecond reads
//! during frame rendering.

use crate::parser::{
    DeltaBaseline, REMOTE_LINUX_FAST_PROBE, REMOTE_PROBE_COMMAND, compute_rate_delta,
    parse_remote_probe,
};
use crate::types::{TelemetryConfig, TelemetrySnapshot, TelemetrySource, TelemetryStatus};
use parking_lot::{Mutex, RwLock};
use pawsh_core::SessionId;
use pawsh_plugin_api::{AsyncRuntimeService, RemoteCommandRunner, ServiceRegistry};
use std::collections::HashMap;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, Networks, RefreshKind, System};
use tokio::sync::Notify;

const REMOTE_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_BACKOFF_SECS: u64 = 60;

/// Minimum polling interval when the host window is unfocused so backgrounded windows stop
/// waking the CPU and iGPU every 2 seconds.
pub const UNFOCUSED_POLL_INTERVAL: Duration = Duration::from_secs(10);

/// Active terminal session target observed by the background collector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveSessionTarget {
    pub session_id: SessionId,
    pub is_local: bool,
    pub host_label: String,
    pub connected: bool,
}

/// Resolves the [`RemoteCommandRunner`] registered in [`ServiceRegistry`] (e.g. by `pawsh.ssh`)
/// without any compile-time dependency on `pawsh-ssh`.
#[inline]
pub fn resolve_remote_runner(services: &ServiceRegistry) -> Option<Arc<dyn RemoteCommandRunner>> {
    services
        .get::<Arc<dyn RemoteCommandRunner>>()
        .map(|outer| Arc::clone(&*outer))
}

/// Synchronous local machine sampler backed by `sysinfo` (`system` + `network` features only;
/// never enumerates OS processes).
pub struct LocalCollector {
    system: Option<System>,
    networks: Option<Networks>,
    cpu_model: String,
    cpu_cores: usize,
    last_sample: Instant,
    initialized_delta: bool,
}

impl Default for LocalCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalCollector {
    /// Initializes a lightweight `sysinfo` collector (CPU + RAM + network counters only).
    pub fn new() -> Self {
        let refresh = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing().with_usage())
            .with_memory(MemoryRefreshKind::nothing().with_ram());
        let system = match System::new_with_specifics(refresh) {
            Ok(system) => Some(system),
            Err(err) => {
                tracing::warn!(%err, "failed to initialize sysinfo System collector");
                None
            }
        };
        let networks = match Networks::new_with_refreshed_list() {
            Ok(networks) => Some(networks),
            Err(err) => {
                tracing::warn!(%err, "failed to initialize sysinfo Networks collector");
                None
            }
        };
        let cpu_cores = system.as_ref().map_or(0, |s| s.cpus().len());
        let cpu_model = system
            .as_ref()
            .and_then(|s| s.cpus().first())
            .map(|c| c.brand().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_default();

        Self {
            system,
            networks,
            cpu_model,
            cpu_cores,
            last_sample: Instant::now(),
            initialized_delta: false,
        }
    }

    /// Collects a fresh local machine [`TelemetrySnapshot`].
    ///
    /// Must only be called on a background thread / blocking task — NEVER on the GPUI UI thread.
    pub fn sample(&mut self) -> TelemetrySnapshot {
        if self.system.is_none() && self.networks.is_none() {
            return TelemetrySnapshot::unsupported(TelemetrySource::Local);
        }

        if let Some(system) = self.system.as_mut() {
            system.refresh_cpu_usage();
            system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        }
        if let Some(networks) = self.networks.as_mut() {
            networks.refresh(true);
        }

        let now = Instant::now();
        let elapsed_secs = now
            .saturating_duration_since(self.last_sample)
            .as_secs_f64();
        self.last_sample = now;

        let (net_rx_bytes_per_sec, net_tx_bytes_per_sec) = if self.initialized_delta
            && elapsed_secs >= 0.05
        {
            let mut rx_total: u64 = 0;
            let mut tx_total: u64 = 0;
            if let Some(networks) = self.networks.as_ref() {
                for (name, data) in networks {
                    if is_loopback_interface(&name.to_string_lossy()) {
                        continue;
                    }
                    rx_total = rx_total.saturating_add(data.received());
                    tx_total = tx_total.saturating_add(data.transmitted());
                }
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "rx_total/tx_total are non-negative and elapsed_secs >= 0.05 so byte rates are finite and non-negative"
            )]
            let rates = (
                (rx_total as f64 / elapsed_secs) as u64,
                (tx_total as f64 / elapsed_secs) as u64,
            );
            rates
        } else {
            self.initialized_delta = true;
            (0, 0)
        };

        if let Some(system) = self.system.as_ref() {
            if self.cpu_cores == 0 {
                self.cpu_cores = system.cpus().len();
            }
            if self.cpu_model.is_empty()
                && let Some(first) = system.cpus().first()
            {
                let brand = first.brand().trim();
                if !brand.is_empty() {
                    self.cpu_model = brand.to_string();
                }
            }
        }

        let cpu_usage_pct = self.system.as_ref().map_or(0.0, System::global_cpu_usage);
        let cpu_usage_pct = if cpu_usage_pct.is_finite() {
            cpu_usage_pct.clamp(0.0, 100.0)
        } else {
            0.0
        };

        let load_avg = System::load_average().ok().and_then(|load| {
            if load.one > 0.0 || load.five > 0.0 || load.fifteen > 0.0 {
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "system load averages are small display metrics where f32 precision is sufficient"
                )]
                let avg = (load.one as f32, load.five as f32, load.fifteen as f32);
                Some(avg)
            } else {
                None
            }
        });

        let uptime_secs = System::uptime().ok().filter(|&uptime| uptime > 0);

        TelemetrySnapshot {
            source: TelemetrySource::Local,
            cpu_usage_pct,
            cpu_model: self.cpu_model.clone(),
            cpu_cores: self.cpu_cores,
            mem_used_bytes: self.system.as_ref().map_or(0, System::used_memory),
            mem_total_bytes: self.system.as_ref().map_or(0, System::total_memory),
            net_rx_bytes_per_sec,
            net_tx_bytes_per_sec,
            load_avg,
            uptime_secs,
            status: TelemetryStatus::Ready,
        }
    }
}

#[inline]
fn is_loopback_interface(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "lo" || lower == "lo0" || lower.starts_with("loopback")
}

/// Per-SSH-session probe tracker retaining delta baselines, cached CPU metadata,
/// unsupported flags, and exponential failure backoff.
#[derive(Clone, Debug)]
pub struct RemoteSessionTracker {
    pub baseline: Option<DeltaBaseline>,
    pub cached_cpu_model: String,
    pub cached_cpu_cores: usize,
    pub is_linux: Option<bool>,
    pub unsupported: bool,
    pub consecutive_failures: u32,
    pub next_allowed_probe: Instant,
}

impl Default for RemoteSessionTracker {
    fn default() -> Self {
        Self {
            baseline: None,
            cached_cpu_model: String::new(),
            cached_cpu_cores: 0,
            is_linux: None,
            unsupported: false,
            consecutive_failures: 0,
            next_allowed_probe: Instant::now(),
        }
    }
}

impl RemoteSessionTracker {
    /// Clears transient failure backoff (e.g. when a session reconnects).
    pub fn reset_backoff(&mut self) {
        self.consecutive_failures = 0;
        self.next_allowed_probe = Instant::now();
    }
}

/// Executes a single remote SSH telemetry probe for `session_id` via `runner`, updating
/// `tracker` (baselines, cached CPU metadata, unsupported flag, and failure backoff).
pub async fn collect_remote_once(
    session_id: SessionId,
    host: String,
    runner: &dyn RemoteCommandRunner,
    tracker: &mut RemoteSessionTracker,
    base_interval: Duration,
    now_ms: u64,
    now_unix_secs: u64,
) -> TelemetrySnapshot {
    let source = TelemetrySource::Remote { host };

    if tracker.unsupported {
        return TelemetrySnapshot::unsupported(source);
    }

    if !runner.supports_session(session_id) {
        return TelemetrySnapshot::unavailable(source, "remote exec unavailable");
    }

    let command = if tracker.is_linux == Some(true) && !tracker.cached_cpu_model.is_empty() {
        REMOTE_LINUX_FAST_PROBE
    } else {
        REMOTE_PROBE_COMMAND
    };

    match runner.exec(session_id, command, REMOTE_PROBE_TIMEOUT).await {
        Ok(output) => {
            let parsed = parse_remote_probe(&output, now_unix_secs);
            if !parsed.supported {
                tracker.unsupported = true;
                return TelemetrySnapshot::unsupported(source);
            }

            tracker.is_linux = Some(parsed.is_linux);
            if let Some(model) = parsed.cpu_model
                && !model.is_empty()
            {
                tracker.cached_cpu_model = model;
            }
            if parsed.cpu_cores > 0 {
                tracker.cached_cpu_cores = parsed.cpu_cores;
            }

            let delta = compute_rate_delta(
                tracker.baseline.as_ref(),
                parsed.cpu_jiffies,
                parsed.net_totals,
                now_ms,
                parsed.direct_cpu_usage_pct,
            );

            tracker.baseline = Some(DeltaBaseline {
                cpu: parsed.cpu_jiffies,
                net: parsed.net_totals,
                timestamp_ms: now_ms,
            });
            tracker.consecutive_failures = 0;
            tracker.next_allowed_probe = Instant::now() + base_interval;

            TelemetrySnapshot {
                source,
                cpu_usage_pct: delta.cpu_usage_pct,
                cpu_model: tracker.cached_cpu_model.clone(),
                cpu_cores: tracker.cached_cpu_cores,
                mem_used_bytes: parsed.mem_used_bytes,
                mem_total_bytes: parsed.mem_total_bytes,
                net_rx_bytes_per_sec: delta.net_rx_bytes_per_sec,
                net_tx_bytes_per_sec: delta.net_tx_bytes_per_sec,
                load_avg: parsed.load_avg,
                uptime_secs: parsed.uptime_secs,
                status: TelemetryStatus::Ready,
            }
        }
        Err(err) => {
            tracker.consecutive_failures = tracker.consecutive_failures.saturating_add(1);
            let exp = tracker.consecutive_failures.min(5);
            let backoff_secs = base_interval
                .as_secs()
                .max(1)
                .saturating_mul(1u64 << exp)
                .min(MAX_BACKOFF_SECS);
            tracker.next_allowed_probe = Instant::now() + Duration::from_secs(backoff_secs);
            TelemetrySnapshot::unavailable(source, err.to_string())
        }
    }
}

struct SharedLocalSampler {
    collector: LocalCollector,
    last_snapshot: Option<TelemetrySnapshot>,
    last_sampled_at: Option<Instant>,
}

/// Process-wide lazy `LocalCollector` shared across windows so secondary windows
/// never duplicate OS `sysinfo` polling and disabled telemetry never constructs
/// `sysinfo::System` / `Networks`.
static SHARED_LOCAL_SAMPLER: OnceLock<Arc<Mutex<SharedLocalSampler>>> = OnceLock::new();

fn sample_shared_local(min_freshness: Duration) -> TelemetrySnapshot {
    let sampler = SHARED_LOCAL_SAMPLER.get_or_init(|| {
        Arc::new(Mutex::new(SharedLocalSampler {
            collector: LocalCollector::new(),
            last_snapshot: None,
            last_sampled_at: None,
        }))
    });
    let mut guard = sampler.lock();
    if let (Some(snap), Some(at)) = (&guard.last_snapshot, guard.last_sampled_at)
        && at.elapsed() < min_freshness
    {
        return snap.clone();
    }
    let snap = guard.collector.sample();
    guard.last_snapshot = Some(snap.clone());
    guard.last_sampled_at = Some(Instant::now());
    snap
}

enum WorkerHandle {
    TokioTask(tokio::task::JoinHandle<()>),
    OsThread(JoinHandle<()>),
}

/// Thread-safe shared state bridging `TelemetryPlugin` (background collector) and
/// `TelemetryUiPlugin` (GPUI render thread).
pub struct TelemetrySharedState {
    config: RwLock<TelemetryConfig>,
    active_target: RwLock<Option<ActiveSessionTarget>>,
    local_snapshot: RwLock<TelemetrySnapshot>,
    remote_snapshots: RwLock<HashMap<SessionId, TelemetrySnapshot>>,
    remote_trackers: Mutex<HashMap<SessionId, RemoteSessionTracker>>,
    remote_runner: RwLock<Option<Arc<dyn RemoteCommandRunner>>>,
    runtime_handle: RwLock<Option<tokio::runtime::Handle>>,
    sample_revision: AtomicU64,
    local_samples_published: AtomicU64,
    window_focused: AtomicBool,
    window_visible: AtomicBool,
    running: Arc<AtomicBool>,
    wake_notify: Arc<Notify>,
    ui_notify: Arc<Notify>,
    worker: Mutex<Option<WorkerHandle>>,
}

impl Default for TelemetrySharedState {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetrySharedState {
    pub fn new() -> Self {
        Self {
            config: RwLock::new(TelemetryConfig::default()),
            active_target: RwLock::new(None),
            local_snapshot: RwLock::new(TelemetrySnapshot::collecting(TelemetrySource::Local)),
            remote_snapshots: RwLock::new(HashMap::new()),
            remote_trackers: Mutex::new(HashMap::new()),
            remote_runner: RwLock::new(None),
            runtime_handle: RwLock::new(None),
            sample_revision: AtomicU64::new(0),
            local_samples_published: AtomicU64::new(0),
            window_focused: AtomicBool::new(true),
            window_visible: AtomicBool::new(true),
            running: Arc::new(AtomicBool::new(false)),
            wake_notify: Arc::new(Notify::new()),
            ui_notify: Arc::new(Notify::new()),
            worker: Mutex::new(None),
        }
    }

    /// Returns a clone of the active [`TelemetryConfig`].
    pub fn config(&self) -> TelemetryConfig {
        self.config.read().clone()
    }

    /// Replaces the active configuration and wakes the background collector immediately.
    pub fn set_config(&self, config: &TelemetryConfig) {
        *self.config.write() = config.clamped();
        self.bump_revision();
        self.wake_notify.notify_waiters();
    }

    /// Updates the configuration in place via `f` and returns the clamped resulting config.
    pub fn update_config(&self, f: impl FnOnce(&mut TelemetryConfig)) -> TelemetryConfig {
        let next = {
            let mut guard = self.config.write();
            f(&mut guard);
            *guard = guard.clamped();
            guard.clone()
        };
        self.bump_revision();
        self.wake_notify.notify_waiters();
        next
    }

    /// Monotonic revision bumped whenever a new snapshot or config update arrives.
    #[inline]
    pub fn sample_revision(&self) -> u64 {
        self.sample_revision.load(Ordering::Acquire)
    }

    /// Notification handle signaled whenever [`Self::sample_revision`] advances or the
    /// collector stops, allowing event-driven UI refreshes without periodic polling timers.
    #[inline]
    pub fn ui_notify(&self) -> Arc<Notify> {
        Arc::clone(&self.ui_notify)
    }

    /// Number of local snapshots published by this collector instance since creation.
    #[inline]
    pub fn local_samples_published(&self) -> u64 {
        self.local_samples_published.load(Ordering::Acquire)
    }

    /// Updates whether the host window currently has OS focus (lock-free).
    ///
    /// When unfocused, the background collector backs off to at least [`UNFOCUSED_POLL_INTERVAL`]
    /// (`10s`); refocusing wakes the collector immediately so fresh telemetry appears right away.
    #[inline]
    pub fn set_window_focused(&self, focused: bool) {
        let prev = self.window_focused.swap(focused, Ordering::AcqRel);
        if prev != focused && focused {
            self.wake_notify.notify_waiters();
        }
    }

    /// Returns `true` when the host window is currently focused.
    #[inline]
    pub fn is_window_focused(&self) -> bool {
        self.window_focused.load(Ordering::Acquire)
    }

    /// Updates whether the host window is currently visible (not minimized/hidden).
    ///
    /// When `false`, background polling pauses completely (`0 Hz`) until visible again.
    #[inline]
    pub fn set_window_visible(&self, visible: bool) {
        let prev = self.window_visible.swap(visible, Ordering::AcqRel);
        if prev != visible {
            self.wake_notify.notify_waiters();
        }
    }

    /// Resolves the effective polling interval for `cfg`, returning `None` when disabled or
    /// hidden (`0 Hz` parked) and backing off to [`UNFOCUSED_POLL_INTERVAL`] when unfocused.
    #[inline]
    #[must_use]
    pub fn effective_poll_interval(&self, cfg: &TelemetryConfig) -> Option<Duration> {
        if !cfg.enabled || !self.window_visible.load(Ordering::Acquire) {
            return None;
        }
        let base = cfg.refresh_duration();
        if self.window_focused.load(Ordering::Acquire) {
            Some(base)
        } else {
            Some(base.max(UNFOCUSED_POLL_INTERVAL))
        }
    }

    #[inline]
    fn bump_revision(&self) {
        self.sample_revision.fetch_add(1, Ordering::Release);
        self.ui_notify.notify_waiters();
    }

    /// Attaches services discovered from [`ServiceRegistry`] (`AsyncRuntimeService` &
    /// `RemoteCommandRunner`). Safe to call repeatedly as peer plugins activate/deactivate.
    pub fn sync_services(&self, services: &ServiceRegistry) {
        if let Some(rt) = services.get::<AsyncRuntimeService>() {
            let mut guard = self.runtime_handle.write();
            if guard.is_none() {
                *guard = Some(rt.handle().clone());
            }
        }
        let runner = resolve_remote_runner(services);
        let changed = {
            let guard = self.remote_runner.read();
            match (&*guard, &runner) {
                (None, None) => false,
                (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                _ => true,
            }
        };
        if changed {
            *self.remote_runner.write() = runner;
            self.wake_notify.notify_waiters();
        }
    }

    /// Updates the currently focused terminal session observed by the UI.
    ///
    /// Performs a fast read-lock comparison first so steady-state frames incur zero write locking.
    pub fn set_active_target(&self, next: Option<ActiveSessionTarget>) {
        {
            let current = self.active_target.read();
            if *current == next {
                return;
            }
        }
        *self.active_target.write() = next;
        self.wake_notify.notify_waiters();
    }

    /// Removes per-session remote snapshot and tracker state when a session closes.
    pub fn remove_session(&self, session_id: SessionId) {
        self.remote_snapshots.write().remove(&session_id);
        self.remote_trackers.lock().remove(&session_id);
        let mut active = self.active_target.write();
        if active.as_ref().is_some_and(|a| a.session_id == session_id) {
            *active = None;
        }
    }

    /// Clears backoff for `session_id` (e.g. after reconnect) and triggers an immediate re-probe.
    pub fn notify_session_connected(&self, session_id: SessionId) {
        if let Some(tracker) = self.remote_trackers.lock().get_mut(&session_id) {
            tracker.reset_backoff();
        }
        self.wake_notify.notify_waiters();
    }

    /// Returns the best available [`TelemetrySnapshot`] for the currently focused session.
    pub fn current_snapshot(&self) -> TelemetrySnapshot {
        let cfg = self.config.read().clone();
        let active = self.active_target.read().clone();

        if let Some(target) = active
            && !target.is_local
            && cfg.remote_enabled
        {
            if let Some(snap) = self.remote_snapshots.read().get(&target.session_id) {
                return snap.clone();
            }
            return if target.connected {
                TelemetrySnapshot::collecting(TelemetrySource::Remote {
                    host: target.host_label,
                })
            } else {
                TelemetrySnapshot::unavailable(
                    TelemetrySource::Remote {
                        host: target.host_label,
                    },
                    "disconnected",
                )
            };
        }

        self.local_snapshot.read().clone()
    }

    /// Starts the background telemetry collector if not already running.
    pub fn start(self: &Arc<Self>) {
        if self
            .running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let shared = Arc::clone(self);
        let rt_opt = self.runtime_handle.read().clone();
        let handle = if let Some(rt) = rt_opt {
            let task = rt.spawn(async move {
                run_collector_loop(shared).await;
            });
            WorkerHandle::TokioTask(task)
        } else {
            match std::thread::Builder::new()
                .name("pawsh-telemetry".to_string())
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_time()
                        .build();
                    if let Ok(rt) = rt {
                        rt.block_on(run_collector_loop(shared));
                    }
                }) {
                Ok(jh) => WorkerHandle::OsThread(jh),
                Err(err) => {
                    tracing::warn!(%err, "failed to spawn pawsh-telemetry collector thread");
                    self.running.store(false, Ordering::Release);
                    return;
                }
            }
        };

        *self.worker.lock() = Some(handle);
    }

    /// Stops the background telemetry collector cleanly so disabled plugins use zero CPU.
    pub fn stop(&self) {
        self.running.store(false, Ordering::Release);
        self.wake_notify.notify_waiters();
        self.ui_notify.notify_waiters();

        let handle = self.worker.lock().take();
        if let Some(handle) = handle {
            match handle {
                WorkerHandle::TokioTask(task) => task.abort(),
                WorkerHandle::OsThread(jh) => {
                    let _ = jh.join();
                }
            }
        }
    }

    /// Returns `true` while the background collector loop is active.
    #[inline]
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    fn publish_local(&self, snapshot: TelemetrySnapshot) -> bool {
        let cfg = self.config.read().clone();
        let changed = {
            let mut guard = self.local_snapshot.write();
            if guard.display_changed(&snapshot, &cfg) {
                *guard = snapshot;
                true
            } else {
                false
            }
        };
        if changed {
            self.local_samples_published.fetch_add(1, Ordering::Release);
            self.bump_revision();
        }
        changed
    }

    fn publish_remote(&self, session_id: SessionId, snapshot: TelemetrySnapshot) -> bool {
        let cfg = self.config.read().clone();
        let changed = {
            let mut guard = self.remote_snapshots.write();
            match guard.get_mut(&session_id) {
                Some(existing) if !existing.display_changed(&snapshot, &cfg) => false,
                Some(existing) => {
                    *existing = snapshot;
                    true
                }
                None => {
                    guard.insert(session_id, snapshot);
                    true
                }
            }
        };
        if changed {
            self.bump_revision();
        }
        changed
    }

    /// Benchmark and white-box test hook exercising quantized display-bucket gating directly.
    #[doc(hidden)]
    pub fn publish_local_for_bench(&self, snapshot: TelemetrySnapshot) -> bool {
        self.publish_local(snapshot)
    }
}

impl Drop for TelemetrySharedState {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        self.wake_notify.notify_waiters();
        self.ui_notify.notify_waiters();
    }
}

async fn run_collector_loop(shared: Arc<TelemetrySharedState>) {
    let mut last_local_sample: Option<Instant> = None;

    while shared.running.load(Ordering::Acquire) {
        // Register the wake future BEFORE reading config/state so a concurrent `set_config`
        // or `stop()` cannot be lost between the check and parking.
        let mut wake = pin!(shared.wake_notify.notified());
        wake.as_mut().enable();

        let cfg = shared.config();
        let Some(interval) = shared.effective_poll_interval(&cfg) else {
            if !shared.running.load(Ordering::Acquire) {
                break;
            }
            // Park with zero CPU and zero sysinfo initialization until re-enabled, visible, or stopped.
            wake.await;
            continue;
        };

        let active = shared.active_target.read().clone();
        let wants_remote = active
            .as_ref()
            .is_some_and(|t| !t.is_local && t.connected && cfg.remote_enabled);

        if wants_remote && let Some(target) = active {
            let runner = shared.remote_runner.read().clone();
            if let Some(runner) = runner {
                let should_probe = {
                    let mut trackers = shared.remote_trackers.lock();
                    let entry = trackers.entry(target.session_id).or_default();
                    !entry.unsupported && Instant::now() >= entry.next_allowed_probe
                };

                if should_probe {
                    // Clone tracker to avoid holding Mutex across `.await`
                    let mut tracker = {
                        let mut trackers = shared.remote_trackers.lock();
                        trackers.entry(target.session_id).or_default().clone()
                    };

                    let (now_ms, now_unix) = current_timestamps();
                    let snap = collect_remote_once(
                        target.session_id,
                        target.host_label.clone(),
                        runner.as_ref(),
                        &mut tracker,
                        interval,
                        now_ms,
                        now_unix,
                    )
                    .await;

                    shared
                        .remote_trackers
                        .lock()
                        .insert(target.session_id, tracker);
                    shared.publish_remote(target.session_id, snap);
                }
            } else {
                shared.publish_remote(
                    target.session_id,
                    TelemetrySnapshot::unavailable(
                        TelemetrySource::Remote {
                            host: target.host_label,
                        },
                        "SSH runner inactive",
                    ),
                );
            }
        } else if last_local_sample.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)) {
            let min_freshness =
                (interval / 2).clamp(Duration::from_millis(250), Duration::from_millis(2_500));
            if let Ok(snap) =
                tokio::task::spawn_blocking(move || sample_shared_local(min_freshness)).await
            {
                let _ = shared.publish_local(snap);
                last_local_sample = Some(Instant::now());
            }
        }

        if !shared.running.load(Ordering::Acquire) {
            break;
        }

        tokio::select! {
            () = tokio::time::sleep(interval) => {}
            () = wake => {}
        }
    }
}

#[inline]
fn current_timestamps() -> (u64, u64) {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (
        u64::try_from(dur.as_millis()).unwrap_or(u64::MAX),
        dur.as_secs(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::TransportError;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicUsize;

    struct MockRunner {
        supported_session: SessionId,
        responses: Mutex<Vec<Result<String, TransportError>>>,
        calls: AtomicUsize,
    }

    impl MockRunner {
        fn new(session_id: SessionId, responses: Vec<Result<String, TransportError>>) -> Self {
            Self {
                supported_session: session_id,
                responses: Mutex::new(responses),
                calls: AtomicUsize::new(0),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl RemoteCommandRunner for MockRunner {
        fn supports_session(&self, session_id: SessionId) -> bool {
            session_id == self.supported_session
        }

        fn exec<'a>(
            &'a self,
            _session_id: SessionId,
            _command: &'a str,
            _timeout: Duration,
        ) -> Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let next = {
                let mut guard = self.responses.lock();
                if guard.is_empty() {
                    Err(TransportError::Closed)
                } else {
                    guard.remove(0)
                }
            };
            Box::pin(async move { next })
        }
    }

    #[test]
    fn local_sysinfo_collector_smoke_test_reads_host_metrics() {
        let mut collector = LocalCollector::new();
        let snap1 = collector.sample();
        assert_eq!(snap1.source, TelemetrySource::Local);
        assert_eq!(snap1.status, TelemetryStatus::Ready);
        assert!(snap1.cpu_cores >= 1);
        assert!(snap1.mem_total_bytes > 0);
        assert!((0.0..=100.0).contains(&snap1.cpu_usage_pct));

        std::thread::sleep(Duration::from_millis(60));
        let snap2 = collector.sample();
        assert_eq!(snap2.status, TelemetryStatus::Ready);
        assert!(snap2.mem_used_bytes <= snap2.mem_total_bytes);
    }

    #[tokio::test]
    async fn mock_remote_runner_computes_two_sample_ssh_deltas_and_caches_model() {
        let sid = SessionId::new();
        let probe1 = "\
===LINUX===
cpu  1000 0 500 8500 0 0 0 0
===MEM===
MemTotal:       16384000 kB
MemAvailable:    8192000 kB
===NET===
  eth0: 1000000 100 0 0 0 0 0 0 500000 50 0 0 0 0 0 0
===LOAD===
0.50 0.40 0.30 1/200 99
===UP===
3600.00 7200.00
===CPU===
Intel(R) Xeon(R) Gold 6338 CPU @ 2.00GHz
===CORES===
32
";
        // 2s later: +1000 total jiffies, +600 idle -> 40% CPU, +2MB rx -> 1MB/s, +1MB tx -> 500KB/s
        let probe2 = "\
===LINUX===
cpu  1300 0 600 9100 0 0 0 0
===MEM===
MemTotal:       16384000 kB
MemAvailable:    6144000 kB
===NET===
  eth0: 3000000 200 0 0 0 0 0 0 1500000 100 0 0 0 0 0 0
===LOAD===
0.80 0.60 0.40 2/200 101
===UP===
3602.00 7204.00
";

        let runner = MockRunner::new(sid, vec![Ok(probe1.to_string()), Ok(probe2.to_string())]);
        let mut tracker = RemoteSessionTracker::default();

        let snap1 = collect_remote_once(
            sid,
            "prod-web-01".to_string(),
            &runner,
            &mut tracker,
            Duration::from_secs(2),
            10_000,
            1_700_000_010,
        )
        .await;
        assert_eq!(snap1.status, TelemetryStatus::Ready);
        assert_eq!(
            snap1.source,
            TelemetrySource::Remote {
                host: "prod-web-01".to_string()
            }
        );
        assert_eq!(snap1.cpu_cores, 32);
        assert_eq!(snap1.cpu_model, "Intel(R) Xeon(R) Gold 6338 CPU @ 2.00GHz");
        assert_eq!(snap1.net_rx_bytes_per_sec, 0);

        // Second probe uses fast path without re-sending CPU/CORES and retains cached model/cores!
        let snap2 = collect_remote_once(
            sid,
            "prod-web-01".to_string(),
            &runner,
            &mut tracker,
            Duration::from_secs(2),
            12_000,
            1_700_000_012,
        )
        .await;
        assert_eq!(snap2.status, TelemetryStatus::Ready);
        assert!((snap2.cpu_usage_pct - 40.0).abs() < 0.05);
        assert_eq!(snap2.net_rx_bytes_per_sec, 1_000_000);
        assert_eq!(snap2.net_tx_bytes_per_sec, 500_000);
        assert_eq!(snap2.cpu_cores, 32);
        assert_eq!(snap2.cpu_model, "Intel(R) Xeon(R) Gold 6338 CPU @ 2.00GHz");
    }

    #[tokio::test]
    async fn unsupported_remote_device_stops_retrying_without_spam() {
        let sid = SessionId::new();
        let runner = MockRunner::new(sid, vec![Ok("===UNSUPPORTED===\n".to_string())]);
        let mut tracker = RemoteSessionTracker::default();

        let first = collect_remote_once(
            sid,
            "cisco-switch-01".to_string(),
            &runner,
            &mut tracker,
            Duration::from_secs(2),
            10_000,
            1_700_000_010,
        )
        .await;
        assert_eq!(first.status, TelemetryStatus::Unsupported);
        assert_eq!(runner.call_count(), 1);

        // Subsequent poll short-circuits immediately without invoking exec again
        let second = collect_remote_once(
            sid,
            "cisco-switch-01".to_string(),
            &runner,
            &mut tracker,
            Duration::from_secs(2),
            12_000,
            1_700_000_012,
        )
        .await;
        assert_eq!(second.status, TelemetryStatus::Unsupported);
        assert_eq!(runner.call_count(), 1);
    }

    #[tokio::test]
    async fn transient_remote_error_applies_backoff_and_resets_on_reconnect() {
        let sid = SessionId::new();
        let runner = MockRunner::new(
            sid,
            vec![
                Err(TransportError::Other("exec timeout".into())),
                Err(TransportError::Other("exec timeout".into())),
            ],
        );
        let mut tracker = RemoteSessionTracker::default();

        let s1 = collect_remote_once(
            sid,
            "edge-01".to_string(),
            &runner,
            &mut tracker,
            Duration::from_secs(2),
            10_000,
            1_700_000_010,
        )
        .await;
        assert!(matches!(s1.status, TelemetryStatus::Unavailable(_)));
        assert_eq!(tracker.consecutive_failures, 1);
        assert!(tracker.next_allowed_probe > Instant::now());

        let s2 = collect_remote_once(
            sid,
            "edge-01".to_string(),
            &runner,
            &mut tracker,
            Duration::from_secs(2),
            12_000,
            1_700_000_012,
        )
        .await;
        assert!(matches!(s2.status, TelemetryStatus::Unavailable(_)));
        assert_eq!(tracker.consecutive_failures, 2);

        tracker.reset_backoff();
        assert_eq!(tracker.consecutive_failures, 0);
        assert!(tracker.next_allowed_probe <= Instant::now());
    }

    #[test]
    fn service_registry_resolves_remote_runner_trait_object() {
        let reg = ServiceRegistry::new();
        let sid = SessionId::new();
        let runner: Arc<dyn RemoteCommandRunner> = Arc::new(MockRunner::new(sid, vec![]));
        reg.register(pawsh_core::PluginId::from("pawsh.ssh"), Arc::new(runner));

        let found = resolve_remote_runner(&reg).expect("runner should resolve");
        assert!(found.supports_session(sid));
        assert!(!found.supports_session(SessionId::new()));
    }

    #[tokio::test]
    async fn disabled_collector_parks_lazily_until_enabled_and_notifies_ui() {
        let shared = Arc::new(TelemetrySharedState::new());
        shared.set_config(&TelemetryConfig {
            enabled: false,
            ..TelemetryConfig::default()
        });
        *shared.runtime_handle.write() = Some(tokio::runtime::Handle::current());
        shared.start();

        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(shared.local_samples_published(), 0);
        assert_eq!(
            shared.current_snapshot().status,
            TelemetryStatus::Collecting
        );

        let ui_notify = shared.ui_notify();
        let mut notified = pin!(ui_notify.notified());
        notified.as_mut().enable();

        shared.update_config(|cfg| cfg.enabled = true);
        tokio::time::timeout(Duration::from_secs(3), notified)
            .await
            .expect("ui_notify should fire when collector is enabled");

        // Wait briefly for the first lazy local sample to publish.
        let deadline = Instant::now() + Duration::from_secs(3);
        while shared.local_samples_published() == 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(shared.local_samples_published() >= 1);
        assert_eq!(shared.current_snapshot().status, TelemetryStatus::Ready);

        shared.stop();
    }

    #[test]
    fn quantized_publish_suppresses_30_idle_jitter_ticks_with_zero_revision_bumps() {
        let shared = TelemetrySharedState::new();
        let base = TelemetrySnapshot {
            source: TelemetrySource::Local,
            cpu_usage_pct: 4.1,
            cpu_model: "Intel(R) Core(TM) i5-8250U CPU @ 1.60GHz".to_string(),
            cpu_cores: 8,
            mem_used_bytes: 7_412_000_000,
            mem_total_bytes: 16_000_000_000,
            net_rx_bytes_per_sec: 12_500,
            net_tx_bytes_per_sec: 4_120,
            load_avg: Some((1.12, 0.94, 0.88)),
            uptime_secs: Some(184_320),
            status: TelemetryStatus::Ready,
        };

        // First Ready sample transitions Collecting -> Ready and bumps revision once.
        assert!(shared.publish_local_for_bench(base.clone()));
        let baseline_rev = shared.sample_revision();
        assert_eq!(shared.local_samples_published(), 1);

        // 30 consecutive idle ticks with ±0.3% CPU, ±4 MB RAM, and sub-KiB/s net jitter
        // must produce ZERO revision bumps.
        let mut wakeups = 0usize;
        for i in 1..30usize {
            let tick = TelemetrySnapshot {
                cpu_usage_pct: 4.1 + ((i % 4) as f32) * 0.1,
                mem_used_bytes: 7_412_000_000 + ((i % 3) as u64) * 2_000_000,
                net_rx_bytes_per_sec: 12_500 + ((i % 5) as u64) * 15,
                net_tx_bytes_per_sec: 4_120 + ((i % 3) as u64) * 10,
                uptime_secs: Some(184_320 + (i as u64) * 2),
                ..base.clone()
            };
            if shared.publish_local_for_bench(tick) {
                wakeups += 1;
            }
        }
        assert_eq!(wakeups, 0);
        assert_eq!(shared.sample_revision(), baseline_rev);
        assert_eq!(shared.local_samples_published(), 1);

        // A genuine metric change immediately publishes and bumps sample_revision.
        let spike = TelemetrySnapshot {
            cpu_usage_pct: 22.0,
            ..base
        };
        assert!(shared.publish_local_for_bench(spike));
        assert_eq!(shared.sample_revision(), baseline_rev + 1);
    }

    #[test]
    fn effective_poll_interval_backs_off_when_unfocused_and_pauses_when_hidden() {
        let shared = TelemetrySharedState::new();
        let cfg = TelemetryConfig {
            enabled: true,
            refresh_interval_secs: 2,
            ..TelemetryConfig::default()
        };
        assert_eq!(
            shared.effective_poll_interval(&cfg),
            Some(Duration::from_secs(2))
        );

        shared.set_window_focused(false);
        assert_eq!(
            shared.effective_poll_interval(&cfg),
            Some(UNFOCUSED_POLL_INTERVAL)
        );

        shared.set_window_visible(false);
        assert_eq!(shared.effective_poll_interval(&cfg), None);

        shared.set_window_visible(true);
        shared.set_window_focused(true);
        assert_eq!(
            shared.effective_poll_interval(&cfg),
            Some(Duration::from_secs(2))
        );
    }
}
