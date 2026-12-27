//! Silence Alerts & Background Activity Alerts state machine for `pawsh.notifications`.
//!
//! ## Design Invariants
//! - **Silence Alert** ("no output for N seconds", `10..=3600s`, default `30s`):
//!   - Armed per-session via Command Palette, Settings, or pane/tab action.
//!   - Resets its countdown cleanly whenever new terminal output arrives.
//!   - Fires **at most once per silence period** (never enters a spam loop while remaining idle),
//!     re-arming automatically as soon as output resumes.
//!   - Computes exact next deadline via [`AlertTracker::next_silence_deadline`] so the async
//!     monitor task parks on a [`tokio::sync::Notify`] with **zero idle wakeups** whenever no
//!     session has an unfired silence watch armed.
//!   - Stops and clears all watches immediately on unwatch, session close, or plugin hot-disable.
//! - **Activity Alert** ("output appeared in a background tab"):
//!   - Supports both per-session opt-in watches and global `activity_watch_all_tabs` opt-in.
//!   - Ignores output arriving in the currently focused tab.
//!   - Debounces / rate-limits noisy background builds with configurable cooldown (`5..=300s`,
//!     default `10s`).
//!   - Clears its tab indicator and resets cooldown automatically when the user focuses that tab.

use crate::i18n::NotificationsKey;
use pawsh_core::{PaneId, SessionId, TabId, global_i18n};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Minimum configurable silence threshold in seconds.
pub const MIN_SILENCE_THRESHOLD_SECS: u32 = 10;
/// Maximum configurable silence threshold in seconds (1 hour).
pub const MAX_SILENCE_THRESHOLD_SECS: u32 = 3_600;
/// Default silence threshold in seconds.
pub const DEFAULT_SILENCE_THRESHOLD_SECS: u32 = 30;
/// Quick-select silence threshold presets (seconds) shown in Settings.
pub const SILENCE_THRESHOLD_PRESETS_SECS: [u32; 6] = [10, 30, 60, 120, 300, 600];

/// Minimum configurable background activity cooldown in seconds.
pub const MIN_ACTIVITY_COOLDOWN_SECS: u32 = 5;
/// Maximum configurable background activity cooldown in seconds.
pub const MAX_ACTIVITY_COOLDOWN_SECS: u32 = 300;
/// Default background activity debounce/cooldown in seconds.
pub const DEFAULT_ACTIVITY_COOLDOWN_SECS: u32 = 10;
/// Quick-select background activity cooldown presets (seconds) shown in Settings.
pub const ACTIVITY_COOLDOWN_PRESETS_SECS: [u32; 5] = [5, 10, 15, 30, 60];

/// Default lifetime (milliseconds) of transient in-app alert toast banners.
pub const IN_APP_TOAST_TTL_MS: u64 = 6_000;

const fn default_true() -> bool {
    true
}

const fn default_silence_threshold_secs() -> u32 {
    DEFAULT_SILENCE_THRESHOLD_SECS
}

const fn default_activity_cooldown_secs() -> u32 {
    DEFAULT_ACTIVITY_COOLDOWN_SECS
}

/// Persisted configuration for Silence & Activity Alerts (non-secret).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertsConfig {
    /// Default silence alert duration in seconds (`10..=3600`, default `30`).
    #[serde(default = "default_silence_threshold_secs")]
    pub silence_threshold_secs: u32,
    /// When `true`, every background tab is watched for new output activity.
    #[serde(default)]
    pub activity_watch_all_tabs: bool,
    /// Per-session debounce/cooldown in seconds between consecutive background activity alerts (`5..=300`, default `10`).
    #[serde(default = "default_activity_cooldown_secs")]
    pub activity_cooldown_secs: u32,
    /// Show transient in-app toast banners when silence/activity alerts fire.
    #[serde(default = "default_true")]
    pub show_in_app_toast: bool,
}

impl Default for AlertsConfig {
    fn default() -> Self {
        Self {
            silence_threshold_secs: DEFAULT_SILENCE_THRESHOLD_SECS,
            activity_watch_all_tabs: false,
            activity_cooldown_secs: DEFAULT_ACTIVITY_COOLDOWN_SECS,
            show_in_app_toast: true,
        }
    }
}

impl AlertsConfig {
    /// Clamps numeric thresholds into their documented safe ranges.
    pub fn clamped(mut self) -> Self {
        self.silence_threshold_secs = self
            .silence_threshold_secs
            .clamp(MIN_SILENCE_THRESHOLD_SECS, MAX_SILENCE_THRESHOLD_SECS);
        self.activity_cooldown_secs = self
            .activity_cooldown_secs
            .clamp(MIN_ACTIVITY_COOLDOWN_SECS, MAX_ACTIVITY_COOLDOWN_SECS);
        self
    }
}

/// Classification of an alert fired by [`AlertTracker`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlertKind {
    Silence { threshold_secs: u32 },
    Activity,
}

/// Per-session metadata cached for silence/activity alert formatting and tab navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlertSessionMeta {
    pub window_id: Option<u64>,
    pub tab_id: Option<TabId>,
    pub pane_id: Option<PaneId>,
    pub title: String,
}

/// Armed per-session silence watch state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SilenceWatchEntry {
    pub session_id: SessionId,
    pub threshold_secs: u32,
    pub last_output_at: Instant,
    pub fired_for_current_silence: bool,
    pub alert_active: bool,
}

impl SilenceWatchEntry {
    /// Returns the exact instant when this watch should fire, or `None` if it already fired for
    /// the current silence period (preventing spam loops).
    #[inline]
    pub fn next_deadline(&self) -> Option<Instant> {
        if self.fired_for_current_silence {
            None
        } else {
            self.last_output_at
                .checked_add(Duration::from_secs(u64::from(self.threshold_secs)))
        }
    }
}

/// Concrete alert emitted by [`AlertTracker`] ready to be fanned out to OS notifications,
/// in-app toasts, history, and remote push channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FiredAlert {
    pub kind: AlertKind,
    pub tag: String,
    pub title: String,
    pub body: String,
    pub session_id: SessionId,
    pub window_id: Option<u64>,
    pub tab_id: Option<TabId>,
    pub pane_id: Option<PaneId>,
    pub session_label: String,
}

/// Visual indicator state rendered as a compact tab badge for a tab's sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabAlertIndicator {
    /// A silence alert has fired on this tab and awaits user attention or resumed output.
    SilenceFired,
    /// A background activity alert has fired on this tab and awaits user focus.
    ActivityFired,
    /// One or more alerts are actively armed on this tab without an unacknowledged firing.
    Watching { silence: bool, activity: bool },
}

/// Compact status bar summary for the currently active session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveSessionWatchStatus {
    pub silence_threshold_secs: Option<u32>,
    pub activity_watched: bool,
}

/// Directive instructing the async silence-timer task whether to stop, park indefinitely
/// (zero idle wakeups), fire immediately, or sleep until the nearest deadline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SilenceMonitorDirective {
    Stop,
    Park,
    FireNow,
    Sleep(Duration),
}

/// Transient in-app toast displayed inside the active pane overlay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveAlertToast {
    pub id: u64,
    pub title: String,
    pub body: String,
    pub kind: AlertToastTone,
    pub tab_id: Option<TabId>,
    pub pane_id: Option<PaneId>,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
}

/// Visual tone for [`ActiveAlertToast`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertToastTone {
    Accent,
    Success,
    Warning,
    Danger,
}

/// Outcome returned when recording terminal output for a session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputObservationOutcome {
    /// Optional background activity alert that passed debounce and should be dispatched now.
    pub activity_alert: Option<FiredAlert>,
    /// `true` when a previously fired silence watch was re-armed by resumed output and the
    /// silence monitor task must be woken to schedule its new deadline.
    pub silence_rearmed: bool,
    /// `true` when any visible tab/status indicator changed and UI should refresh.
    pub ui_dirty: bool,
}

/// Pure, deterministic state machine managing Silence Alerts and Activity Alerts across sessions.
#[derive(Clone, Debug, Default)]
pub struct AlertTracker {
    pub silence_watches: HashMap<SessionId, SilenceWatchEntry>,
    pub activity_watches: HashSet<SessionId>,
    pub activity_last_fired: HashMap<SessionId, Instant>,
    pub activity_alerted: HashSet<SessionId>,
    pub session_meta: HashMap<SessionId, AlertSessionMeta>,
    pub active_tab: Option<TabId>,
    pub active_pane: Option<PaneId>,
    pub window_focused: bool,
    next_alert_seq: u64,
}

impl AlertTracker {
    pub fn new() -> Self {
        Self {
            window_focused: true,
            ..Self::default()
        }
    }

    /// Returns `true` if any silence or activity watch requires raw PTY output observation.
    #[inline]
    pub fn needs_output_observer(&self, config: &AlertsConfig) -> bool {
        !self.silence_watches.is_empty()
            || !self.activity_watches.is_empty()
            || config.activity_watch_all_tabs
    }

    /// Total number of distinct sessions currently armed with silence or per-session activity watches.
    pub fn watched_session_count(&self) -> usize {
        let mut set: HashSet<SessionId> = self.silence_watches.keys().copied().collect();
        set.extend(self.activity_watches.iter().copied());
        set.len()
    }

    /// Records or updates session -> window/tab/pane/title metadata.
    pub fn update_session_meta(
        &mut self,
        session_id: SessionId,
        window_id: Option<u64>,
        tab_id: Option<TabId>,
        pane_id: Option<PaneId>,
        title: Option<&str>,
    ) {
        let entry = self
            .session_meta
            .entry(session_id)
            .or_insert_with(|| AlertSessionMeta {
                window_id,
                tab_id,
                pane_id,
                title: String::new(),
            });
        if window_id.is_some() {
            entry.window_id = window_id;
        }
        if tab_id.is_some() {
            entry.tab_id = tab_id;
        }
        if pane_id.is_some() {
            entry.pane_id = pane_id;
        }
        if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
            entry.title = t.to_string();
        }
    }

    /// Updates the focused tab and clears any active alert indicators / activity debounce for
    /// sessions belonging to `tab_id`. Returns `true` if visible alert indicators changed.
    pub fn on_tab_focused(&mut self, tab_id: TabId) -> bool {
        self.active_tab = Some(tab_id);
        let sessions_in_tab: Vec<SessionId> = self
            .session_meta
            .iter()
            .filter_map(|(&sid, meta)| (meta.tab_id == Some(tab_id)).then_some(sid))
            .collect();
        let mut changed = false;
        for sid in sessions_in_tab {
            if self.activity_alerted.remove(&sid) {
                changed = true;
            }
            self.activity_last_fired.remove(&sid);
            if let Some(watch) = self.silence_watches.get_mut(&sid)
                && watch.alert_active
            {
                watch.alert_active = false;
                changed = true;
            }
        }
        changed
    }

    /// Updates the focused pane and clears any active alert indicators for sessions in `pane_id`.
    pub fn on_pane_focused(&mut self, pane_id: PaneId) -> bool {
        self.active_pane = Some(pane_id);
        let sessions_in_pane: Vec<SessionId> = self
            .session_meta
            .iter()
            .filter_map(|(&sid, meta)| (meta.pane_id == Some(pane_id)).then_some(sid))
            .collect();
        let mut changed = false;
        for sid in sessions_in_pane {
            if self.activity_alerted.remove(&sid) {
                changed = true;
            }
            self.activity_last_fired.remove(&sid);
            if let Some(watch) = self.silence_watches.get_mut(&sid)
                && watch.alert_active
            {
                watch.alert_active = false;
                changed = true;
            }
        }
        changed
    }

    /// Arms a silence alert watch for `session_id` starting at `now`.
    pub fn arm_silence(&mut self, session_id: SessionId, threshold_secs: u32, now: Instant) {
        let clamped = threshold_secs.clamp(MIN_SILENCE_THRESHOLD_SECS, MAX_SILENCE_THRESHOLD_SECS);
        self.silence_watches.insert(
            session_id,
            SilenceWatchEntry {
                session_id,
                threshold_secs: clamped,
                last_output_at: now,
                fired_for_current_silence: false,
                alert_active: false,
            },
        );
    }

    /// Disarms the silence alert watch for `session_id`. Returns `true` if a watch was removed.
    pub fn disarm_silence(&mut self, session_id: SessionId) -> bool {
        self.silence_watches.remove(&session_id).is_some()
    }

    /// Toggles the silence watch for `session_id`, returning `true` when newly armed.
    pub fn toggle_silence(
        &mut self,
        session_id: SessionId,
        default_threshold_secs: u32,
        now: Instant,
    ) -> bool {
        if self.silence_watches.remove(&session_id).is_some() {
            false
        } else {
            self.arm_silence(session_id, default_threshold_secs, now);
            true
        }
    }

    /// Updates the threshold on all currently armed silence watches when the user changes the
    /// configured default silence threshold in Settings.
    pub fn update_silence_thresholds(&mut self, threshold_secs: u32) {
        let clamped = threshold_secs.clamp(MIN_SILENCE_THRESHOLD_SECS, MAX_SILENCE_THRESHOLD_SECS);
        for watch in self.silence_watches.values_mut() {
            watch.threshold_secs = clamped;
        }
    }

    /// Returns `true` if `session_id` has a silence alert armed.
    #[inline]
    pub fn is_silence_watched(&self, session_id: SessionId) -> bool {
        self.silence_watches.contains_key(&session_id)
    }

    /// Arms a per-session background activity watch for `session_id`.
    pub fn arm_activity(&mut self, session_id: SessionId) {
        self.activity_watches.insert(session_id);
    }

    /// Disarms a per-session background activity watch for `session_id`.
    pub fn disarm_activity(&mut self, session_id: SessionId) -> bool {
        self.activity_last_fired.remove(&session_id);
        self.activity_alerted.remove(&session_id);
        self.activity_watches.remove(&session_id)
    }

    /// Toggles the per-session activity watch for `session_id`, returning `true` when newly armed.
    pub fn toggle_activity(&mut self, session_id: SessionId) -> bool {
        if self.activity_watches.contains(&session_id) {
            self.disarm_activity(session_id);
            false
        } else {
            self.arm_activity(session_id);
            true
        }
    }

    /// Returns `true` if `session_id` is watched for background activity (per-session or global).
    #[inline]
    pub fn is_activity_watched(&self, session_id: SessionId, config: &AlertsConfig) -> bool {
        config.activity_watch_all_tabs || self.activity_watches.contains(&session_id)
    }

    /// Removes all watch/cooldown/indicator state for a closed session.
    pub fn forget_session(&mut self, session_id: SessionId) -> bool {
        let mut changed = self.silence_watches.remove(&session_id).is_some();
        changed |= self.activity_watches.remove(&session_id);
        changed |= self.activity_alerted.remove(&session_id);
        self.activity_last_fired.remove(&session_id);
        self.session_meta.remove(&session_id);
        changed
    }

    /// Removes all watch/cooldown/indicator state for sessions belonging to a closed tab.
    pub fn forget_tab(&mut self, tab_id: TabId) -> bool {
        let sids: Vec<SessionId> = self
            .session_meta
            .iter()
            .filter_map(|(&sid, meta)| (meta.tab_id == Some(tab_id)).then_some(sid))
            .collect();
        let mut changed = false;
        for sid in sids {
            changed |= self.forget_session(sid);
        }
        if self.active_tab == Some(tab_id) {
            self.active_tab = None;
        }
        changed
    }

    /// Clears all watches, badges, and metadata (invoked on plugin hot-disable / deactivation).
    pub fn clear_all(&mut self) {
        self.silence_watches.clear();
        self.activity_watches.clear();
        self.activity_last_fired.clear();
        self.activity_alerted.clear();
        self.session_meta.clear();
        self.active_tab = None;
        self.active_pane = None;
    }

    /// Returns `true` if `session_id` belongs to a **non-focused / background tab**.
    pub fn is_background_tab(&self, session_id: SessionId) -> bool {
        let Some(meta) = self.session_meta.get(&session_id) else {
            return false;
        };
        match (meta.tab_id, self.active_tab) {
            (Some(session_tab), Some(active_tab)) => session_tab != active_tab,
            _ => match (meta.pane_id, self.active_pane) {
                (Some(session_pane), Some(active_pane)) => session_pane != active_pane,
                _ => false,
            },
        }
    }

    /// Records newly observed terminal output for `session_id` at `now`.
    ///
    /// - Resets any armed silence countdown (and re-arms it cleanly if it had already fired).
    /// - Evaluates background activity alerts if `session_id` is in a non-focused tab (or if
    ///   `known_background == true`, e.g. from `HostEvent::SessionBackgroundActivity`), obeying
    ///   `config.activity_cooldown_secs`.
    pub fn record_output(
        &mut self,
        session_id: SessionId,
        now: Instant,
        config: &AlertsConfig,
        known_background: bool,
    ) -> OutputObservationOutcome {
        let mut outcome = OutputObservationOutcome::default();

        // 1. Reset silence countdown on any output.
        if let Some(watch) = self.silence_watches.get_mut(&session_id) {
            watch.last_output_at = now;
            if watch.fired_for_current_silence {
                watch.fired_for_current_silence = false;
                outcome.silence_rearmed = true;
            }
            if watch.alert_active {
                watch.alert_active = false;
                outcome.ui_dirty = true;
            }
        }

        // 2. Evaluate background activity alert.
        if !self.is_activity_watched(session_id, config) {
            return outcome;
        }
        let is_bg = if let Some(meta) = self.session_meta.get(&session_id) {
            if let (Some(st), Some(at)) = (meta.tab_id, self.active_tab) {
                st != at
            } else {
                known_background || self.is_background_tab(session_id)
            }
        } else {
            known_background
        };
        if !is_bg {
            return outcome;
        }

        let cooldown = Duration::from_secs(u64::from(
            config
                .activity_cooldown_secs
                .clamp(MIN_ACTIVITY_COOLDOWN_SECS, MAX_ACTIVITY_COOLDOWN_SECS),
        ));
        if let Some(&prev) = self.activity_last_fired.get(&session_id)
            && now.saturating_duration_since(prev) < cooldown
        {
            return outcome;
        }

        self.activity_last_fired.insert(session_id, now);
        self.activity_alerted.insert(session_id);
        outcome.ui_dirty = true;
        outcome.activity_alert = Some(self.build_fired_alert(session_id, AlertKind::Activity));
        outcome
    }

    /// Computes the earliest upcoming deadline among all armed, unfired silence watches.
    /// Returns `None` when no silence watch needs a timer (zero idle wakeups!).
    pub fn next_silence_deadline(&self) -> Option<Instant> {
        self.silence_watches
            .values()
            .filter_map(SilenceWatchEntry::next_deadline)
            .min()
    }

    /// Computes the next [`SilenceMonitorDirective`] for the async silence monitor loop.
    pub fn compute_directive(&self, active: bool, now: Instant) -> SilenceMonitorDirective {
        if !active {
            return SilenceMonitorDirective::Stop;
        }
        let Some(deadline) = self.next_silence_deadline() else {
            return SilenceMonitorDirective::Park;
        };
        if deadline <= now {
            SilenceMonitorDirective::FireNow
        } else {
            SilenceMonitorDirective::Sleep(deadline.saturating_duration_since(now))
        }
    }

    /// Collects and marks as fired every silence watch whose deadline is `<= now`.
    ///
    /// Each silence watch fires **once per silence period** (`fired_for_current_silence = true`),
    /// preventing spam loops until fresh output resumes in that session.
    pub fn collect_due_silence_alerts(&mut self, now: Instant) -> Vec<FiredAlert> {
        let mut due_sessions: Vec<(SessionId, u32)> = Vec::new();
        for watch in self.silence_watches.values_mut() {
            if let Some(deadline) = watch.next_deadline()
                && deadline <= now
            {
                watch.fired_for_current_silence = true;
                watch.alert_active = true;
                due_sessions.push((watch.session_id, watch.threshold_secs));
            }
        }
        due_sessions.sort_by_key(|(sid, _)| sid.as_u64());
        due_sessions
            .into_iter()
            .map(|(sid, threshold_secs)| {
                self.build_fired_alert(sid, AlertKind::Silence { threshold_secs })
            })
            .collect()
    }

    /// Resolves the highest-priority visual badge state for `tab_id` (or its focused session).
    pub fn indicator_for_tab(
        &self,
        tab_id: TabId,
        focused_session: Option<SessionId>,
        config: &AlertsConfig,
    ) -> Option<TabAlertIndicator> {
        let mut matching_sessions: Vec<SessionId> = self
            .session_meta
            .iter()
            .filter_map(|(&sid, meta)| (meta.tab_id == Some(tab_id)).then_some(sid))
            .collect();
        if let Some(fsid) = focused_session
            && !matching_sessions.contains(&fsid)
        {
            matching_sessions.push(fsid);
        }

        let mut has_silence_watch = false;
        let mut has_activity_watch = false;
        let mut activity_fired = false;

        for sid in matching_sessions {
            if let Some(watch) = self.silence_watches.get(&sid) {
                if watch.alert_active {
                    return Some(TabAlertIndicator::SilenceFired);
                }
                has_silence_watch = true;
            }
            if self.activity_alerted.contains(&sid) {
                activity_fired = true;
            }
            if self.activity_watches.contains(&sid) {
                has_activity_watch = true;
            }
        }

        if activity_fired {
            return Some(TabAlertIndicator::ActivityFired);
        }
        if has_silence_watch || has_activity_watch {
            return Some(TabAlertIndicator::Watching {
                silence: has_silence_watch,
                activity: has_activity_watch || config.activity_watch_all_tabs,
            });
        }
        None
    }

    /// Returns the compact status bar summary for the currently active session, if watched.
    pub fn status_for_session(
        &self,
        session_id: SessionId,
        config: &AlertsConfig,
    ) -> Option<ActiveSessionWatchStatus> {
        let silence_threshold_secs = self
            .silence_watches
            .get(&session_id)
            .map(|w| w.threshold_secs);
        let activity_watched = self.is_activity_watched(session_id, config);
        if silence_threshold_secs.is_none() && !activity_watched {
            return None;
        }
        Some(ActiveSessionWatchStatus {
            silence_threshold_secs,
            activity_watched,
        })
    }

    fn allocate_seq(&mut self) -> u64 {
        self.next_alert_seq = self.next_alert_seq.saturating_add(1);
        self.next_alert_seq
    }

    fn build_fired_alert(&mut self, session_id: SessionId, kind: AlertKind) -> FiredAlert {
        let seq = self.allocate_seq();
        let meta = self.session_meta.get(&session_id).cloned();
        let window_id = meta.as_ref().and_then(|m| m.window_id);
        let tab_id = meta.as_ref().and_then(|m| m.tab_id);
        let pane_id = meta.as_ref().and_then(|m| m.pane_id);
        let session_label = meta
            .as_ref()
            .map(|m| m.title.trim())
            .filter(|t| !t.is_empty())
            .unwrap_or("Pawsh")
            .to_string();

        let i18n = global_i18n();
        let (tag, title, body) = match kind {
            AlertKind::Silence { threshold_secs } => {
                let tag = silence_notification_tag(session_id, window_id, tab_id, pane_id, seq);
                let title = i18n.fmt(NotificationsKey::toast_silence_title(&session_label));
                let body = i18n.fmt(NotificationsKey::toast_silence_body(
                    threshold_secs,
                    &session_label,
                ));
                (tag, title, body)
            }
            AlertKind::Activity => {
                let tag = activity_notification_tag(session_id, window_id, tab_id, pane_id, seq);
                let title = i18n.fmt(NotificationsKey::toast_activity_title(&session_label));
                let body = i18n.fmt(NotificationsKey::toast_activity_body(&session_label));
                (tag, title, body)
            }
        };

        FiredAlert {
            kind,
            tag,
            title,
            body,
            session_id,
            window_id,
            tab_id,
            pane_id,
            session_label,
        }
    }
}

/// Builds a canonical `pawsh.silence:...` notification tag.
pub fn silence_notification_tag(
    session_id: SessionId,
    window_id: Option<u64>,
    tab_id: Option<TabId>,
    pane_id: Option<PaneId>,
    seq: u64,
) -> String {
    format!(
        "pawsh.silence:{}:{}:{}:{}:{seq}",
        session_id.as_u64(),
        window_id.unwrap_or(0),
        tab_id.map_or(0, TabId::as_u64),
        pane_id.map_or(0, PaneId::as_u64),
    )
}

/// Builds a canonical `pawsh.activity:...` notification tag.
pub fn activity_notification_tag(
    session_id: SessionId,
    window_id: Option<u64>,
    tab_id: Option<TabId>,
    pane_id: Option<PaneId>,
    seq: u64,
) -> String {
    format!(
        "pawsh.activity:{}:{}:{}:{}:{seq}",
        session_id.as_u64(),
        window_id.unwrap_or(0),
        tab_id.map_or(0, TabId::as_u64),
        pane_id.map_or(0, PaneId::as_u64),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PLUGIN_ID;
    use pawsh_core::{Locale, PluginId};

    fn init_i18n() {
        let i18n = global_i18n();
        i18n.set_locale(Locale::En);
        i18n.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
    }

    #[test]
    fn silence_alert_resets_on_output_fires_once_per_period_and_cancels_cleanly() {
        init_i18n();
        let cfg = AlertsConfig::default();
        let mut tracker = AlertTracker::new();
        let sid = SessionId::new();
        let tab = TabId::new();
        let pane = PaneId::new();
        let t0 = Instant::now();

        tracker.update_session_meta(sid, Some(1), Some(tab), Some(pane), Some("build-job"));

        // Zero armed watches => Park (zero idle wakeups!) and observer not needed.
        assert!(!tracker.needs_output_observer(&cfg));
        assert_eq!(
            tracker.compute_directive(true, t0),
            SilenceMonitorDirective::Park
        );
        assert_eq!(
            tracker.compute_directive(false, t0),
            SilenceMonitorDirective::Stop
        );

        // Arm silence watch (30s).
        tracker.arm_silence(sid, 30, t0);
        assert!(tracker.needs_output_observer(&cfg));
        assert_eq!(
            tracker.indicator_for_tab(tab, Some(sid), &cfg),
            Some(TabAlertIndicator::Watching {
                silence: true,
                activity: false
            })
        );
        assert_eq!(
            tracker.compute_directive(true, t0 + Duration::from_secs(10)),
            SilenceMonitorDirective::Sleep(Duration::from_secs(20))
        );

        // Output arrives at t0 + 25s -> resets deadline to t0 + 55s.
        let obs = tracker.record_output(sid, t0 + Duration::from_secs(25), &cfg, false);
        assert!(!obs.silence_rearmed);
        assert!(
            tracker
                .collect_due_silence_alerts(t0 + Duration::from_secs(35))
                .is_empty(),
            "output at 25s must reset silence timer to 55s"
        );
        assert_eq!(
            tracker.compute_directive(true, t0 + Duration::from_secs(35)),
            SilenceMonitorDirective::Sleep(Duration::from_secs(20))
        );

        // At t0 + 55s -> fires EXACTLY ONCE!
        assert_eq!(
            tracker.compute_directive(true, t0 + Duration::from_secs(55)),
            SilenceMonitorDirective::FireNow
        );
        let fired = tracker.collect_due_silence_alerts(t0 + Duration::from_secs(55));
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].kind, AlertKind::Silence { threshold_secs: 30 });
        assert!(fired[0].tag.starts_with("pawsh.silence:"));
        assert!(fired[0].title.contains("build-job"));
        assert!(fired[0].body.contains("30"));
        assert_eq!(
            tracker.indicator_for_tab(tab, Some(sid), &cfg),
            Some(TabAlertIndicator::SilenceFired)
        );

        // No spam loop: subsequent polls at t0 + 90s and t0 + 500s return empty AND Park!
        assert_eq!(
            tracker.collect_due_silence_alerts(t0 + Duration::from_secs(90)),
            Vec::<FiredAlert>::new()
        );
        assert_eq!(
            tracker.compute_directive(true, t0 + Duration::from_secs(500)),
            SilenceMonitorDirective::Park
        );

        // Output resumes at t0 + 600s -> clears indicator and re-arms silence period cleanly.
        let resumed = tracker.record_output(sid, t0 + Duration::from_secs(600), &cfg, false);
        assert!(resumed.silence_rearmed);
        assert!(resumed.ui_dirty);
        assert_eq!(
            tracker.indicator_for_tab(tab, Some(sid), &cfg),
            Some(TabAlertIndicator::Watching {
                silence: true,
                activity: false
            })
        );
        let fired_again = tracker.collect_due_silence_alerts(t0 + Duration::from_secs(630));
        assert_eq!(fired_again.len(), 1);

        // Unwatching cancels immediately and parks.
        assert!(tracker.disarm_silence(sid));
        assert!(!tracker.needs_output_observer(&cfg));
        assert_eq!(
            tracker.compute_directive(true, t0 + Duration::from_secs(700)),
            SilenceMonitorDirective::Park
        );

        // Session close & clear_all (hot-disable) cancel cleanly.
        tracker.arm_silence(sid, 15, t0 + Duration::from_secs(700));
        assert!(tracker.forget_session(sid));
        assert!(tracker.silence_watches.is_empty());

        tracker.arm_silence(sid, 15, t0 + Duration::from_secs(700));
        tracker.clear_all();
        assert!(tracker.silence_watches.is_empty());
        assert_eq!(
            tracker.compute_directive(true, t0 + Duration::from_secs(800)),
            SilenceMonitorDirective::Park
        );
    }

    #[test]
    fn activity_alert_ignores_focused_tab_fires_for_background_debounces_and_resets_on_focus() {
        init_i18n();
        let cfg = AlertsConfig {
            activity_cooldown_secs: 10,
            ..AlertsConfig::default()
        };
        let mut tracker = AlertTracker::new();
        let sid_fg = SessionId::new();
        let tab_fg = TabId::new();
        let pane_fg = PaneId::new();
        let sid_bg = SessionId::new();
        let tab_bg = TabId::new();
        let pane_bg = PaneId::new();
        let t0 = Instant::now();

        tracker.update_session_meta(sid_fg, Some(1), Some(tab_fg), Some(pane_fg), Some("editor"));
        tracker.update_session_meta(sid_bg, Some(1), Some(tab_bg), Some(pane_bg), Some("deploy"));
        tracker.on_tab_focused(tab_fg);

        tracker.arm_activity(sid_fg);
        tracker.arm_activity(sid_bg);

        // 1. Focused tab output MUST be ignored.
        let fg_out = tracker.record_output(sid_fg, t0, &cfg, false);
        assert!(fg_out.activity_alert.is_none());
        assert_eq!(
            tracker.indicator_for_tab(tab_fg, Some(sid_fg), &cfg),
            Some(TabAlertIndicator::Watching {
                silence: false,
                activity: true
            })
        );

        // 2. Background tab output fires alert + sets ActivityFired tab indicator.
        let bg_out_1 = tracker.record_output(sid_bg, t0, &cfg, false);
        let alert = bg_out_1
            .activity_alert
            .expect("background tab output must fire activity alert");
        assert_eq!(alert.kind, AlertKind::Activity);
        assert!(alert.tag.starts_with("pawsh.activity:"));
        assert!(alert.title.contains("deploy"));
        assert_eq!(
            tracker.indicator_for_tab(tab_bg, Some(sid_bg), &cfg),
            Some(TabAlertIndicator::ActivityFired)
        );

        // 3. Burst output within 10s cooldown is debounced (no flood).
        for offset_secs in [1, 3, 9] {
            let burst =
                tracker.record_output(sid_bg, t0 + Duration::from_secs(offset_secs), &cfg, false);
            assert!(
                burst.activity_alert.is_none(),
                "output at +{offset_secs}s must be debounced by 10s cooldown"
            );
        }

        // 4. After cooldown elapses (t0 + 10s), next output fires again.
        let bg_out_2 = tracker.record_output(sid_bg, t0 + Duration::from_secs(10), &cfg, false);
        assert!(bg_out_2.activity_alert.is_some());

        // 5. Focusing the background tab clears ActivityFired badge AND resets cooldown cleanly.
        assert!(tracker.on_tab_focused(tab_bg));
        assert_eq!(
            tracker.indicator_for_tab(tab_bg, Some(sid_bg), &cfg),
            Some(TabAlertIndicator::Watching {
                silence: false,
                activity: true
            })
        );
        // Switching away and receiving output immediately fires again (cooldown cleared on focus).
        tracker.on_tab_focused(tab_fg);
        let bg_out_3 = tracker.record_output(sid_bg, t0 + Duration::from_secs(11), &cfg, false);
        assert!(bg_out_3.activity_alert.is_some());
    }

    #[test]
    fn global_activity_watch_opt_in_watches_all_background_tabs() {
        init_i18n();
        let cfg = AlertsConfig {
            activity_watch_all_tabs: true,
            activity_cooldown_secs: 5,
            ..AlertsConfig::default()
        };
        let mut tracker = AlertTracker::new();
        let sid_fg = SessionId::new();
        let tab_fg = TabId::new();
        let sid_bg = SessionId::new();
        let tab_bg = TabId::new();
        let t0 = Instant::now();

        tracker.update_session_meta(sid_fg, Some(1), Some(tab_fg), None, Some("local"));
        tracker.update_session_meta(sid_bg, Some(1), Some(tab_bg), None, Some("prod-ssh"));
        tracker.on_tab_focused(tab_fg);

        assert!(tracker.needs_output_observer(&cfg));
        assert!(
            tracker
                .record_output(sid_fg, t0, &cfg, false)
                .activity_alert
                .is_none()
        );
        assert!(
            tracker
                .record_output(sid_bg, t0, &cfg, false)
                .activity_alert
                .is_some()
        );
    }

    #[test]
    fn alerts_config_clamps_out_of_range_thresholds() {
        let low = AlertsConfig {
            silence_threshold_secs: 1,
            activity_cooldown_secs: 0,
            ..AlertsConfig::default()
        }
        .clamped();
        assert_eq!(low.silence_threshold_secs, MIN_SILENCE_THRESHOLD_SECS);
        assert_eq!(low.activity_cooldown_secs, MIN_ACTIVITY_COOLDOWN_SECS);

        let high = AlertsConfig {
            silence_threshold_secs: 99_999,
            activity_cooldown_secs: 99_999,
            ..AlertsConfig::default()
        }
        .clamped();
        assert_eq!(high.silence_threshold_secs, MAX_SILENCE_THRESHOLD_SECS);
        assert_eq!(high.activity_cooldown_secs, MAX_ACTIVITY_COOLDOWN_SECS);
    }
}
