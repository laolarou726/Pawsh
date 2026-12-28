//! Live SSH RTT latency probing (`session.ping()`) and High-Contrast-aware latency badges
//! rendered across tabs, the bottom status bar, and the SSH sidebar.
//!
//! Power/idle invariants:
//! - Background ping loop subscribes to [`pawsh_ssh::SshSessionRegistry`] events and parks
//!   completely on `Notify` + broadcast channel with **zero timers and zero wakeups** whenever
//!   no connected SSH sessions exist or latency monitoring is disabled.
//! - Each `ping()` call is bounded by `SshLatencySettings::timeout_ms` (`500..=15_000 ms`).
//! - Disconnected sessions are paused automatically and cleared when unregistered/closed.

use crate::i18n::SshKey;
use crate::plugin::SshSharedState;
use crate::state::SshUiMessage;
use crate::ui_plugin::ACTIONS;
use gpui_kit::{
    AnyElement, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div,
};
use parking_lot::RwLock;
use pawsh_core::SessionId;
use pawsh_ssh::{ProfileId, SshRegistryEvent};
use pawsh_ui::components::{Tone, TooltipView};
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, ResolvedTheme, WorkspaceRenderView};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Threshold upper bound (exclusive) for `Good` (green/success) SSH latency (`< 80 ms`).
pub const LATENCY_GOOD_THRESHOLD_MS: u32 = 80;

/// Threshold upper bound (inclusive) for `Elevated` (amber/warning) SSH latency (`80..=200 ms`).
pub const LATENCY_ELEVATED_MAX_MS: u32 = 200;

/// Default periodic SSH ping interval in seconds.
pub const DEFAULT_LATENCY_INTERVAL_SECS: u64 = 10;

/// Minimum allowed periodic SSH ping interval in seconds.
pub const MIN_LATENCY_INTERVAL_SECS: u64 = 2;

/// Maximum allowed periodic SSH ping interval in seconds.
pub const MAX_LATENCY_INTERVAL_SECS: u64 = 120;

/// Default bounded timeout per `session.ping()` probe in milliseconds.
pub const DEFAULT_LATENCY_TIMEOUT_MS: u64 = 4_000;

/// Minimum allowed `ping()` timeout in milliseconds.
pub const MIN_LATENCY_TIMEOUT_MS: u64 = 500;

/// Maximum allowed `ping()` timeout in milliseconds.
pub const MAX_LATENCY_TIMEOUT_MS: u64 = 15_000;

/// Segmented preset intervals surfaced in SSH Preferences (`5s`, `10s`, `30s`, `60s`).
pub const LATENCY_INTERVAL_PRESETS: [u64; 4] = [5, 10, 30, 60];

/// Default visibility of the live latency readout inside SSH tab titles.
#[inline]
const fn default_show_in_tab_title() -> bool {
    true
}

/// Persisted SSH live latency monitor settings under `[plugins.settings."pawsh.ssh".latency]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshLatencySettings {
    /// Enable periodic `session.ping()` RTT badge across tabs, status bar, and SSH sidebar.
    pub enabled: bool,
    /// Show live latency readout inside SSH tab titles (`true` by default).
    #[serde(default = "default_show_in_tab_title")]
    pub show_in_tab_title: bool,
    /// Probe interval in seconds (`2..=120`, default `10`).
    pub interval_secs: u64,
    /// Bounded timeout for each `ping()` probe in milliseconds (`500..=15000`, default `4000`).
    pub timeout_ms: u64,
}

impl Default for SshLatencySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            show_in_tab_title: default_show_in_tab_title(),
            interval_secs: DEFAULT_LATENCY_INTERVAL_SECS,
            timeout_ms: DEFAULT_LATENCY_TIMEOUT_MS,
        }
    }
}

impl SshLatencySettings {
    /// Clamps interval and timeout to safe operational bounds.
    pub fn normalize(&mut self) {
        self.interval_secs = self
            .interval_secs
            .clamp(MIN_LATENCY_INTERVAL_SECS, MAX_LATENCY_INTERVAL_SECS);
        self.timeout_ms = self
            .timeout_ms
            .clamp(MIN_LATENCY_TIMEOUT_MS, MAX_LATENCY_TIMEOUT_MS);
    }

    #[inline]
    pub fn interval(&self) -> Duration {
        Duration::from_secs(
            self.interval_secs
                .clamp(MIN_LATENCY_INTERVAL_SECS, MAX_LATENCY_INTERVAL_SECS),
        )
    }

    #[inline]
    pub fn timeout(&self) -> Duration {
        Duration::from_millis(
            self.timeout_ms
                .clamp(MIN_LATENCY_TIMEOUT_MS, MAX_LATENCY_TIMEOUT_MS),
        )
    }
}

/// Semantic RTT threshold band used for color coding across Dark, Light, and High-Contrast themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LatencyTier {
    /// `< 80 ms` — healthy low-latency link (green / `Tone::Success`).
    Good,
    /// `80..=200 ms` — moderate/elevated RTT (amber / `Tone::Warning`).
    Elevated,
    /// `> 200 ms` or timed out — high latency / degraded link (red / `Tone::Danger`).
    High,
}

impl LatencyTier {
    /// Classifies a measured RTT in milliseconds using clear `< 80 ms` / `80–200 ms` / `> 200 ms` bands.
    #[inline]
    pub const fn from_rtt_ms(rtt_ms: u32) -> Self {
        if rtt_ms < LATENCY_GOOD_THRESHOLD_MS {
            Self::Good
        } else if rtt_ms <= LATENCY_ELEVATED_MAX_MS {
            Self::Elevated
        } else {
            Self::High
        }
    }

    /// Maps this tier to the corresponding semantic [`Tone`].
    #[inline]
    pub const fn tone(self) -> Tone {
        match self {
            Self::Good => Tone::Success,
            Self::Elevated => Tone::Warning,
            Self::High => Tone::Danger,
        }
    }
}

/// Formats an RTT duration in milliseconds into a concise badge string (`"<1 ms"`, `"24 ms"`, `"420 ms"`).
pub fn format_rtt_ms(rtt_ms: u32) -> String {
    if rtt_ms == 0 {
        "<1 ms".to_string()
    } else {
        format!("{rtt_ms} ms")
    }
}

/// Converts a measured [`Duration`] to saturated whole milliseconds (`u32`).
#[inline]
pub fn duration_to_rtt_ms(rtt: Duration) -> u32 {
    u32::try_from(rtt.as_millis()).unwrap_or(u32::MAX)
}

/// Rolling RTT telemetry maintained for a single live SSH session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionLatencySample {
    pub profile_id: ProfileId,
    pub last_rtt_ms: u32,
    pub min_rtt_ms: u32,
    pub max_rtt_ms: u32,
    pub avg_rtt_ms: u32,
    pub samples: u64,
    pub consecutive_timeouts: u32,
    pub timed_out: bool,
}

impl SessionLatencySample {
    /// Creates an initial sample from a successful RTT measurement.
    pub fn from_rtt(profile_id: ProfileId, rtt: Duration) -> Self {
        let ms = duration_to_rtt_ms(rtt);
        Self {
            profile_id,
            last_rtt_ms: ms,
            min_rtt_ms: ms,
            max_rtt_ms: ms,
            avg_rtt_ms: ms,
            samples: 1,
            consecutive_timeouts: 0,
            timed_out: false,
        }
    }

    /// Creates an initial sample when the very first probe timed out or failed.
    pub fn from_timeout(profile_id: ProfileId) -> Self {
        Self {
            profile_id,
            last_rtt_ms: 0,
            min_rtt_ms: 0,
            max_rtt_ms: 0,
            avg_rtt_ms: 0,
            samples: 0,
            consecutive_timeouts: 1,
            timed_out: true,
        }
    }

    /// Incorporates a new successful RTT measurement (with EWMA smoothing `alpha = 0.25`).
    pub fn record_rtt(&mut self, rtt: Duration) {
        let ms = duration_to_rtt_ms(rtt);
        self.last_rtt_ms = ms;
        if self.samples == 0 {
            self.min_rtt_ms = ms;
            self.max_rtt_ms = ms;
            self.avg_rtt_ms = ms;
        } else {
            self.min_rtt_ms = self.min_rtt_ms.min(ms);
            self.max_rtt_ms = self.max_rtt_ms.max(ms);
            let weighted = (u64::from(self.avg_rtt_ms) * 3 + u64::from(ms) + 2) / 4;
            self.avg_rtt_ms = u32::try_from(weighted).unwrap_or(ms);
        }
        self.samples = self.samples.saturating_add(1);
        self.consecutive_timeouts = 0;
        self.timed_out = false;
    }

    /// Marks a bounded ping timeout / transport error.
    pub fn record_timeout(&mut self) {
        self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
        self.timed_out = true;
    }

    /// Returns the semantic color tier for this sample.
    #[inline]
    pub const fn tier(&self) -> LatencyTier {
        if self.timed_out {
            LatencyTier::High
        } else {
            LatencyTier::from_rtt_ms(self.last_rtt_ms)
        }
    }

    /// Concise badge text displayed on tabs, status bar, and sidebar rows.
    pub fn badge_text(&self) -> String {
        if self.timed_out && (self.samples == 0 || self.consecutive_timeouts >= 2) {
            "timeout".to_string()
        } else {
            format_rtt_ms(self.last_rtt_ms)
        }
    }
}

/// Thread-safe in-memory store of live SSH RTT samples keyed by [`SessionId`].
#[derive(Clone, Debug, Default)]
pub struct SshLatencyTracker {
    samples: HashMap<SessionId, SessionLatencySample>,
}

impl SshLatencyTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a successful RTT measurement. Returns `true` if UI-visible fields changed.
    pub fn record_success(
        &mut self,
        session_id: SessionId,
        profile_id: ProfileId,
        rtt: Duration,
    ) -> bool {
        let prev = self.samples.get(&session_id).cloned();
        let entry = self
            .samples
            .entry(session_id)
            .or_insert_with(|| SessionLatencySample::from_rtt(profile_id.clone(), rtt));
        if prev.is_some() {
            entry.profile_id = profile_id;
            entry.record_rtt(rtt);
        }
        prev.as_ref() != Some(entry)
    }

    /// Records a ping timeout/failure for `session_id`. Returns `true` if UI-visible fields changed.
    pub fn record_timeout(&mut self, session_id: SessionId, profile_id: ProfileId) -> bool {
        let prev = self.samples.get(&session_id).cloned();
        let entry = self
            .samples
            .entry(session_id)
            .or_insert_with(|| SessionLatencySample::from_timeout(profile_id.clone()));
        if prev.is_some() {
            entry.profile_id = profile_id;
            entry.record_timeout();
        }
        prev.as_ref() != Some(entry)
    }

    /// Removes latency telemetry for a closed/unregistered session.
    pub fn remove(&mut self, session_id: SessionId) -> bool {
        self.samples.remove(&session_id).is_some()
    }

    /// Retains only sessions present in `active_ids` (pruning stale entries).
    pub fn retain_sessions(&mut self, active_ids: &[SessionId]) -> bool {
        let before = self.samples.len();
        self.samples.retain(|sid, _| active_ids.contains(sid));
        self.samples.len() != before
    }

    /// Clears all stored samples (used when disabling latency monitoring or deactivating plugin).
    pub fn clear(&mut self) -> bool {
        let had = !self.samples.is_empty();
        self.samples.clear();
        had
    }

    #[inline]
    pub fn get(&self, session_id: SessionId) -> Option<&SessionLatencySample> {
        self.samples.get(&session_id)
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Captures a lock-free UI snapshot indexing samples by both [`SessionId`] and [`ProfileId`].
    pub fn snapshot(&self) -> LatencyUiSnapshot {
        let mut by_profile: HashMap<ProfileId, SessionLatencySample> = HashMap::new();
        for sample in self.samples.values() {
            by_profile
                .entry(sample.profile_id.clone())
                .and_modify(|existing| {
                    // Prefer non-timed-out samples, then lowest recent RTT for multi-tab hosts.
                    if existing.timed_out && !sample.timed_out
                        || (existing.timed_out == sample.timed_out
                            && sample.last_rtt_ms < existing.last_rtt_ms)
                    {
                        *existing = sample.clone();
                    }
                })
                .or_insert_with(|| sample.clone());
        }
        LatencyUiSnapshot {
            by_session: self.samples.clone(),
            by_profile,
        }
    }
}

/// Lock-free snapshot of live SSH latency samples passed into sidebar rendering.
#[derive(Clone, Debug, Default)]
pub struct LatencyUiSnapshot {
    pub by_session: HashMap<SessionId, SessionLatencySample>,
    pub by_profile: HashMap<ProfileId, SessionLatencySample>,
}

impl LatencyUiSnapshot {
    #[inline]
    pub fn for_session(&self, session_id: SessionId) -> Option<&SessionLatencySample> {
        self.by_session.get(&session_id)
    }

    #[inline]
    pub fn for_profile(&self, profile_id: &ProfileId) -> Option<&SessionLatencySample> {
        self.by_profile.get(profile_id)
    }
}

/// Resolved semantic colors for rendering a latency badge across Dark, Light, and High-Contrast themes.
#[derive(Clone, Copy, Debug)]
pub struct LatencyBadgeColors {
    pub bg: Hsla,
    pub fg: Hsla,
    pub border: Hsla,
    pub dot: Hsla,
    pub show_border: bool,
}

/// Resolves theme-aware badge colors for `tier`, guaranteeing explicit border and WCAG-AAA
/// contrast across all 4 High-Contrast themes (`High Contrast Dark`, `High Contrast Light`,
/// `High Contrast Amber`, `High Contrast Desert`) as well as standard Dark and Light themes.
pub fn resolve_latency_badge_colors(
    tier: LatencyTier,
    theme: &ResolvedTheme,
) -> LatencyBadgeColors {
    let ct = &theme.components;
    let (bg, fg, border) = ct.tone_colors(tier.tone());
    LatencyBadgeColors {
        bg,
        fg,
        border,
        dot: fg,
        show_border: ct.high_contrast,
    }
}

/// Presentation slot selecting typography and padding density for [`render_latency_badge`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LatencyBadgeVariant {
    Tab,
    StatusBar,
    Sidebar,
}

#[inline]
const fn platform_mono_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "monospace"
    }
}

/// Renders a compact sidebar RTT latency indicator as plain colored monospace text
/// (callable inside `'static` virtualized list closures).
pub(crate) fn render_sidebar_latency_badge(
    id: impl Into<gpui_kit::ElementId>,
    sample: &SessionLatencySample,
    theme: &ResolvedTheme,
    i18n: &pawsh_core::I18nSnapshot,
) -> AnyElement {
    let ct = &theme.components;
    let colors = resolve_latency_badge_colors(sample.tier(), theme);
    let label = if sample.timed_out && (sample.samples == 0 || sample.consecutive_timeouts >= 2) {
        pawsh_ui::I18nUiExt::msg(i18n, SshKey::LatencyBadgeTimeout)
    } else {
        SharedString::from(sample.badge_text())
    };
    div()
        .id(id)
        .flex_shrink_0()
        .font_family(platform_mono_font())
        .text_size(ui_rem(10.0))
        .font_weight(if ct.high_contrast {
            FontWeight::BOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(colors.fg)
        .whitespace_nowrap()
        .child(label)
        .into_any_element()
}

/// Renders a live RTT latency readout (`24 ms`, `148 ms`, `420 ms`) as clean colored monospace
/// text respecting semantic thresholds and all 4 High-Contrast themes.
pub fn render_latency_badge(
    id: impl Into<gpui_kit::ElementId>,
    sample: &SessionLatencySample,
    variant: LatencyBadgeVariant,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    on_click_probe: Option<HostActionSink>,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let colors = resolve_latency_badge_colors(sample.tier(), theme);
    let label = if sample.timed_out && (sample.samples == 0 || sample.consecutive_timeouts >= 2) {
        view.msg(SshKey::LatencyBadgeTimeout)
    } else {
        SharedString::from(sample.badge_text())
    };

    let font_px = match variant {
        LatencyBadgeVariant::StatusBar => 10.5,
        LatencyBadgeVariant::Tab | LatencyBadgeVariant::Sidebar => 10.0,
    };

    let mut readout = div()
        .id(id)
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .font_family(platform_mono_font())
        .text_size(ui_rem(font_px))
        .font_weight(if ct.high_contrast {
            FontWeight::BOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(colors.fg)
        .whitespace_nowrap()
        .child(label);

    if variant == LatencyBadgeVariant::StatusBar {
        let seg_h = view.chrome_metrics().status_segment_h;
        let tip_text = if sample.samples > 0 {
            view.fmt(SshKey::latency_tooltip_stats(
                sample.last_rtt_ms,
                sample.avg_rtt_ms,
                sample.min_rtt_ms,
                sample.max_rtt_ms,
            ))
        } else {
            view.msg(SshKey::LatencyTooltipTimeout)
        };
        readout = readout
            .h(ui_rem(seg_h))
            .tooltip(TooltipView::for_text(tip_text, ct, motion));
        if let Some(sink) = on_click_probe {
            let probe_sink = Rc::clone(&sink);
            let hover_bg = ct.control_hover;
            readout = readout
                .px(ui_rem(3.0))
                .rounded(ui_rem(ct.radius_xs))
                .hover(move |s| s.bg(hover_bg))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    probe_sink(ACTIONS.message(SshUiMessage::ProbeLatencyNow), window, cx);
                });
        }
    }

    readout.into_any_element()
}

/// Starts or wakes the zero-idle-wakeup background Tokio SSH latency probe monitor.
///
/// Behavior:
/// - Exits immediately when `shared.active == false`.
/// - Parks indefinitely with **zero timer wakeups** when latency monitoring is disabled or
///   when `SshSessionRegistry` has zero connected SSH sessions.
/// - Probes connected sessions concurrently using bounded `LiveSshSession::ping(timeout)` and
///   pauses automatically on disconnected/reconnecting sessions.
pub fn ensure_ssh_latency_monitor_task(shared: &Arc<RwLock<SshSharedState>>) {
    let (handle, wake, running, active, enabled, registry) = {
        let st = shared.read();
        (
            st.runtime_handle.clone(),
            Arc::clone(&st.latency_wake),
            Arc::clone(&st.latency_running),
            st.active,
            st.latency_settings.enabled,
            Arc::clone(&st.session_registry),
        )
    };

    wake.notify_waiters();

    if !active {
        return;
    }
    if !enabled {
        let mut st = shared.write();
        if st.latency_tracker.clear() {
            st.bump_ui_revision();
        }
        return;
    }
    let Some(handle) = handle else {
        return;
    };
    if running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    let shared_bg = Arc::clone(shared);
    handle.spawn(async move {
        struct RunningGuard(Arc<AtomicBool>);
        impl Drop for RunningGuard {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _guard = RunningGuard(running);

        let mut reg_rx = registry.subscribe();

        loop {
            let (active, settings) = {
                let st = shared_bg.read();
                (st.active, st.latency_settings)
            };

            if !active {
                let mut st = shared_bg.write();
                if st.latency_tracker.clear() {
                    st.bump_ui_revision();
                }
                break;
            }

            if !settings.enabled {
                {
                    let mut st = shared_bg.write();
                    if st.latency_tracker.clear() {
                        st.bump_ui_revision();
                    }
                }
                let notified = wake.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                let still_disabled = {
                    let st = shared_bg.read();
                    st.active && !st.latency_settings.enabled
                };
                if still_disabled {
                    notified.await;
                }
                continue;
            }

            // Collect currently registered & connected SSH sessions; prune closed ones.
            let all_sessions = registry.list();
            let all_ids: Vec<SessionId> = all_sessions
                .iter()
                .map(pawsh_ssh::LiveSshSession::session_id)
                .collect();
            let connected: Vec<_> = all_sessions
                .into_iter()
                .filter(pawsh_ssh::LiveSshSession::is_connected)
                .collect();

            {
                let mut st = shared_bg.write();
                if st.latency_tracker.retain_sessions(&all_ids) {
                    st.bump_ui_revision();
                }
            }

            if connected.is_empty() {
                // ZERO wakeups when no connected SSH sessions exist: park on registry + wake notify!
                let notified = wake.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();

                // Re-check after enabling notify to prevent missed wakeups.
                let still_empty = {
                    let st = shared_bg.read();
                    st.active
                        && st.latency_settings.enabled
                        && registry.list().iter().all(|s| !s.is_connected())
                };
                if still_empty {
                    tokio::select! {
                        () = notified => {}
                        ev = reg_rx.recv() => {
                            if let Ok(SshRegistryEvent::Unregistered { session_id }) = ev {
                                let mut st = shared_bg.write();
                                if st.latency_tracker.remove(session_id) {
                                    st.bump_ui_revision();
                                }
                            }
                        }
                    }
                }
                continue;
            }

            // Probe all connected SSH sessions concurrently with bounded timeout.
            let timeout = settings.timeout();
            let mut join_set = tokio::task::JoinSet::new();
            for session in connected {
                join_set.spawn(async move {
                    let sid = session.session_id();
                    let pid = session.profile_arc().id.clone();
                    let res = session.ping(timeout).await;
                    let still_connected = session.is_connected();
                    (sid, pid, res, still_connected)
                });
            }

            let mut any_changed = false;
            loop {
                let notified = wake.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                {
                    let st = shared_bg.read();
                    if !st.active || !st.latency_settings.enabled {
                        join_set.abort_all();
                        break;
                    }
                }
                tokio::select! {
                    maybe_joined = join_set.join_next() => {
                        let Some(joined) = maybe_joined else {
                            break;
                        };
                        let Ok((sid, pid, res, still_connected)) = joined else {
                            continue;
                        };
                        let mut st = shared_bg.write();
                        if !st.active || !st.latency_settings.enabled {
                            join_set.abort_all();
                            break;
                        }
                        match res {
                            Ok(rtt) => {
                                if st.latency_tracker.record_success(sid, pid, rtt) {
                                    any_changed = true;
                                }
                            }
                            Err(_) if still_connected => {
                                if st.latency_tracker.record_timeout(sid, pid) {
                                    any_changed = true;
                                }
                            }
                            Err(_) => {
                                // Disconnected mid-probe: pause without flashing a stale timeout badge.
                                if st.latency_tracker.remove(sid) {
                                    any_changed = true;
                                }
                            }
                        }
                    }
                    () = notified => {
                        let st = shared_bg.read();
                        if !st.active || !st.latency_settings.enabled {
                            join_set.abort_all();
                            break;
                        }
                    }
                }
            }
            if any_changed {
                shared_bg.read().bump_ui_revision();
            }

            // Register waiter BEFORE reading `active` / `enabled` so a concurrent
            // `on_deactivate` or `SetLatencyEnabled(false)` cannot lose its wakeup.
            let notified = wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let interval = {
                let st = shared_bg.read();
                if !st.active {
                    drop(st);
                    let mut st_w = shared_bg.write();
                    if st_w.latency_tracker.clear() {
                        st_w.bump_ui_revision();
                    }
                    break;
                }
                if !st.latency_settings.enabled {
                    continue;
                }
                st.latency_settings.interval()
            };

            tokio::select! {
                () = tokio::time::sleep(interval) => {}
                () = notified => {}
                ev = reg_rx.recv() => {
                    if let Ok(SshRegistryEvent::Unregistered { session_id }) = ev {
                        let mut st = shared_bg.write();
                        if st.latency_tracker.remove(session_id) {
                            st.bump_ui_revision();
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{SurfaceStyle, ThemePalette};

    #[test]
    fn latency_tier_thresholds_classify_good_elevated_and_high_accurately() {
        assert_eq!(LatencyTier::from_rtt_ms(0), LatencyTier::Good);
        assert_eq!(LatencyTier::from_rtt_ms(24), LatencyTier::Good);
        assert_eq!(LatencyTier::from_rtt_ms(79), LatencyTier::Good);
        assert_eq!(LatencyTier::from_rtt_ms(80), LatencyTier::Elevated);
        assert_eq!(LatencyTier::from_rtt_ms(148), LatencyTier::Elevated);
        assert_eq!(LatencyTier::from_rtt_ms(200), LatencyTier::Elevated);
        assert_eq!(LatencyTier::from_rtt_ms(201), LatencyTier::High);
        assert_eq!(LatencyTier::from_rtt_ms(420), LatencyTier::High);

        assert_eq!(LatencyTier::Good.tone(), Tone::Success);
        assert_eq!(LatencyTier::Elevated.tone(), Tone::Warning);
        assert_eq!(LatencyTier::High.tone(), Tone::Danger);

        assert_eq!(format_rtt_ms(0), "<1 ms");
        assert_eq!(format_rtt_ms(24), "24 ms");
        assert_eq!(format_rtt_ms(148), "148 ms");
        assert_eq!(format_rtt_ms(420), "420 ms");
    }

    #[test]
    fn session_latency_sample_tracks_rolling_stats_and_timeouts() {
        let pid = ProfileId::new();
        let mut sample = SessionLatencySample::from_rtt(pid, Duration::from_millis(20));
        assert_eq!(sample.last_rtt_ms, 20);
        assert_eq!(sample.min_rtt_ms, 20);
        assert_eq!(sample.max_rtt_ms, 20);
        assert_eq!(sample.avg_rtt_ms, 20);
        assert_eq!(sample.tier(), LatencyTier::Good);
        assert_eq!(sample.badge_text(), "20 ms");

        sample.record_rtt(Duration::from_millis(120));
        assert_eq!(sample.last_rtt_ms, 120);
        assert_eq!(sample.min_rtt_ms, 20);
        assert_eq!(sample.max_rtt_ms, 120);
        assert_eq!(sample.avg_rtt_ms, 45);
        assert_eq!(sample.samples, 2);
        assert_eq!(sample.tier(), LatencyTier::Elevated);

        // Single timeout marks tier High while keeping last measured RTT visible until consecutive timeouts
        sample.record_timeout();
        assert!(sample.timed_out);
        assert_eq!(sample.consecutive_timeouts, 1);
        assert_eq!(sample.tier(), LatencyTier::High);
        assert_eq!(sample.badge_text(), "120 ms");

        // Second consecutive timeout shows "timeout"
        sample.record_timeout();
        assert_eq!(sample.consecutive_timeouts, 2);
        assert_eq!(sample.badge_text(), "timeout");

        // Recovery clears timeout state cleanly
        sample.record_rtt(Duration::from_millis(35));
        assert!(!sample.timed_out);
        assert_eq!(sample.consecutive_timeouts, 0);
        assert_eq!(sample.tier(), LatencyTier::Good);
        assert_eq!(sample.badge_text(), "35 ms");
    }

    #[test]
    fn tracker_snapshots_by_session_and_profile_and_prunes_stale_entries() {
        let mut tracker = SshLatencyTracker::new();
        let sid_a = SessionId::new();
        let sid_b = SessionId::new();
        let pid = ProfileId::new();

        assert!(tracker.record_success(sid_a, pid.clone(), Duration::from_millis(150)));
        assert!(tracker.record_success(sid_b, pid.clone(), Duration::from_millis(32)));
        assert_eq!(tracker.len(), 2);

        let snap = tracker.snapshot();
        assert_eq!(snap.for_session(sid_a).map(|s| s.last_rtt_ms), Some(150));
        assert_eq!(snap.for_session(sid_b).map(|s| s.last_rtt_ms), Some(32));
        // Best sample for shared profile prefers lowest non-timed-out RTT
        assert_eq!(snap.for_profile(&pid).map(|s| s.last_rtt_ms), Some(32));

        assert!(tracker.retain_sessions(&[sid_a]));
        assert_eq!(tracker.len(), 1);
        assert!(tracker.get(sid_b).is_none());
        assert!(tracker.remove(sid_a));
        assert!(tracker.is_empty());
    }

    #[test]
    fn settings_clamp_bounds_and_roundtrip_toml() {
        let mut settings = SshLatencySettings {
            enabled: true,
            show_in_tab_title: false,
            interval_secs: 0,
            timeout_ms: 99_999,
        };
        settings.normalize();
        assert_eq!(settings.interval_secs, MIN_LATENCY_INTERVAL_SECS);
        assert_eq!(settings.timeout_ms, MAX_LATENCY_TIMEOUT_MS);
        assert!(!settings.show_in_tab_title);

        let val = toml::Value::try_from(settings).unwrap();
        let parsed: SshLatencySettings = val.try_into().unwrap();
        assert_eq!(parsed, settings);
    }

    #[test]
    fn settings_default_and_legacy_toml_backward_compatibility() {
        let def = SshLatencySettings::default();
        assert!(def.enabled);
        assert!(def.show_in_tab_title);
        assert_eq!(def.interval_secs, DEFAULT_LATENCY_INTERVAL_SECS);
        assert_eq!(def.timeout_ms, DEFAULT_LATENCY_TIMEOUT_MS);

        // Legacy TOML without `show_in_tab_title` must default it to `true`.
        let legacy: SshLatencySettings = toml::from_str(
            r"
            enabled = true
            interval_secs = 30
            timeout_ms = 2500
            ",
        )
        .expect("parse legacy SshLatencySettings TOML");
        assert!(legacy.enabled);
        assert!(legacy.show_in_tab_title);
        assert_eq!(legacy.interval_secs, 30);
        assert_eq!(legacy.timeout_ms, 2500);

        // Full plugin config without `show_in_tab_title` also preserves backward compatibility.
        let legacy_plugin_val: toml::Value = toml::from_str(
            r"
            [latency]
            enabled = true
            interval_secs = 15
            ",
        )
        .expect("parse legacy SshPluginConfig TOML");
        let parsed_plugin =
            crate::plugin::SshPluginConfig::from_toml_value(Some(&legacy_plugin_val));
        assert!(parsed_plugin.latency.enabled);
        assert!(parsed_plugin.latency.show_in_tab_title);
        assert_eq!(parsed_plugin.latency.interval_secs, 15);

        // Explicit `show_in_tab_title = false` parses and roundtrips accurately.
        let disabled_tab_val: toml::Value = toml::from_str(
            r"
            [latency]
            enabled = true
            show_in_tab_title = false
            ",
        )
        .expect("parse show_in_tab_title = false TOML");
        let parsed_disabled =
            crate::plugin::SshPluginConfig::from_toml_value(Some(&disabled_tab_val));
        assert!(parsed_disabled.latency.enabled);
        assert!(!parsed_disabled.latency.show_in_tab_title);
    }

    #[test]
    fn latency_badge_colors_respect_dark_light_and_high_contrast_themes() {
        let themes = vec![
            (
                "dark",
                Box::new(ResolvedTheme::resolve(
                    &ThemePalette::core_default(),
                    &SurfaceStyle::acrylic_default(),
                )),
                false,
            ),
            (
                "light",
                Box::new(ResolvedTheme::resolve(
                    &ThemePalette::core_light_default(),
                    &SurfaceStyle::core_opaque(),
                )),
                false,
            ),
            (
                "hc-dark",
                Box::new(ResolvedTheme::resolve(
                    &ThemePalette::core_high_contrast_dark(),
                    &SurfaceStyle::acrylic_default(),
                )),
                true,
            ),
            (
                "hc-light",
                Box::new(ResolvedTheme::resolve(
                    &ThemePalette::core_high_contrast_light(),
                    &SurfaceStyle::core_opaque(),
                )),
                true,
            ),
        ];

        for (name, theme, expect_hc_border) in themes {
            let good = resolve_latency_badge_colors(LatencyTier::Good, &theme);
            let elevated = resolve_latency_badge_colors(LatencyTier::Elevated, &theme);
            let high = resolve_latency_badge_colors(LatencyTier::High, &theme);

            assert_eq!(good.show_border, expect_hc_border, "{name}");
            assert_eq!(elevated.show_border, expect_hc_border, "{name}");
            assert_eq!(high.show_border, expect_hc_border, "{name}");
            assert_ne!(good.fg, elevated.fg, "{name} good vs elevated fg");
            assert_ne!(elevated.fg, high.fg, "{name} elevated vs high fg");
            if expect_hc_border {
                assert!(good.border.a >= 0.9, "{name} HC border opacity");
                assert!(elevated.border.a >= 0.9, "{name} HC border opacity");
                assert!(high.border.a >= 0.9, "{name} HC border opacity");
            }
        }
    }

    #[tokio::test]
    async fn latency_monitor_parks_idle_with_zero_sessions_and_exits_on_deactivate() {
        let shared = Arc::new(RwLock::new(SshSharedState::default()));
        {
            let mut st = shared.write();
            st.active = true;
            st.set_runtime_handle(tokio::runtime::Handle::current());
            st.session_registry = Arc::new(pawsh_ssh::SshSessionRegistry::new());
            st.latency_settings = SshLatencySettings {
                enabled: true,
                show_in_tab_title: true,
                interval_secs: 2,
                timeout_ms: 500,
            };
        }

        ensure_ssh_latency_monitor_task(&shared);
        tokio::task::yield_now().await;
        assert!(shared.read().latency_running.load(Ordering::Acquire));
        assert!(shared.read().latency_tracker.is_empty());

        // Deactivating wakes the parked monitor immediately and clears `latency_running`.
        {
            let mut st = shared.write();
            st.active = false;
            st.clear_ephemeral();
        }
        tokio::time::timeout(Duration::from_secs(2), async {
            while shared.read().latency_running.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("latency monitor should exit cleanly on deactivate");
        assert!(shared.read().latency_tracker.is_empty());
    }

    #[tokio::test]
    async fn latency_monitor_exits_promptly_when_disabled_and_deactivated_with_long_interval() {
        let shared = Arc::new(RwLock::new(SshSharedState::default()));
        {
            let mut st = shared.write();
            st.active = true;
            st.set_runtime_handle(tokio::runtime::Handle::current());
            st.session_registry = Arc::new(pawsh_ssh::SshSessionRegistry::new());
            st.latency_settings = SshLatencySettings {
                enabled: true,
                show_in_tab_title: true,
                interval_secs: MAX_LATENCY_INTERVAL_SECS,
                timeout_ms: 500,
            };
        }

        ensure_ssh_latency_monitor_task(&shared);
        tokio::task::yield_now().await;
        assert!(shared.read().latency_running.load(Ordering::Acquire));

        // Toggle disabled -> clears tracker and parks without waiting 120s.
        {
            let mut st = shared.write();
            st.latency_tracker.record_success(
                SessionId::new(),
                ProfileId::new(),
                Duration::from_millis(42),
            );
            st.latency_settings.enabled = false;
            st.latency_wake.notify_waiters();
        }
        tokio::time::timeout(Duration::from_secs(1), async {
            while !shared.read().latency_tracker.is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("disabling latency should wake monitor and clear tracker promptly");

        // Deactivating while parked in disabled state exits immediately.
        {
            let mut st = shared.write();
            st.active = false;
            st.latency_wake.notify_waiters();
        }
        tokio::time::timeout(Duration::from_secs(1), async {
            while shared.read().latency_running.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("deactivating disabled monitor must exit immediately");
    }
}
