//! Per-pane connection & auto-reconnect UI state machine and unobtrusive floating banner overlay.
//!
//! Keeps users unmistakably informed whenever a terminal/remote session loses connectivity,
//! auto-reconnects (with live attempt counter, exponential-backoff countdown, and last error
//! reason), recovers, or stops — while keeping terminal scrollback readable/selectable and
//! never interfering with IME focus or keyword-detect perimeter borders.

use crate::i18n::WorkbenchKey;
use gpui_kit::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use pawsh_core::{
    CONTROL_CANCEL_RECONNECT, ConnectionState, I18nSnapshot, PaneId, SessionId,
    SessionReconnectUpdate, TransportControl,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Button, ButtonVariant, ControlSize, Icon, IconButton, IconSource, StatusDot, Tone,
};
use pawsh_ui::{I18nUiExt as _, IconName, MotionPolicy, ResolvedTheme, WhenExt as _, ui_rem};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Auto-dismiss duration for the calm positive `"Reconnected"` recovery pill.
pub(crate) const RECONNECTED_BANNER_TTL: Duration = Duration::from_millis(3_000);

/// Maximum UTF-8 characters shown for an inline disconnect/failure reason subtitle.
const MAX_REASON_CHARS: usize = 110;

/// Minimum wakeup step when ticking an active backoff countdown timer.
const MIN_COUNTDOWN_TICK: Duration = Duration::from_millis(50);

/// Current visual phase of a terminal pane's connection/reconnect overlay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneConnectionBannerPhase {
    /// Session is healthy and steady-state (zero overlay elements, zero timers).
    Hidden,
    /// Initial connection or explicit manual reconnect handshake is in progress.
    Connecting {
        authenticating: bool,
        is_reconnect: bool,
    },
    /// Session disconnected and transport is actively auto-reconnecting.
    Reconnecting {
        attempt: u32,
        max_attempts: Option<u32>,
        /// Deadline of the current backoff sleep (`None` = actively dialing right now).
        retry_at: Option<Instant>,
        reason: Option<String>,
        can_cancel: bool,
    },
    /// Session disconnected cleanly, exited, or auto-reconnect was cancelled.
    Disconnected {
        reason: Option<String>,
        cancelled_reconnect: bool,
        dismissed: bool,
    },
    /// Initial connection failed or auto-reconnect exhausted / stopped on error.
    Failed {
        error: String,
        attempts: Option<u32>,
        max_attempts: Option<u32>,
        dismissed: bool,
    },
    /// Brief positive confirmation shown after recovering from a disconnect/reconnect.
    Reconnected {
        downtime_ms: Option<u64>,
        attempts: u32,
        expires_at: Instant,
    },
}

/// Deterministic state machine governing per-pane connection/reconnect feedback.
#[derive(Clone, Debug)]
pub struct PaneConnectionBannerState {
    phase: PaneConnectionBannerPhase,
    /// True once this pane has reached `ConnectionState::Connected` at least once.
    has_ever_connected: bool,
    /// True after entering an inactive/reconnecting state or initiating a manual reconnect
    /// so transitioning back to `Connected` surfaces the brief `"Reconnected"` confirmation.
    pending_recovery_feedback: bool,
}

impl Default for PaneConnectionBannerState {
    fn default() -> Self {
        Self {
            phase: PaneConnectionBannerPhase::Hidden,
            has_ever_connected: false,
            pending_recovery_feedback: false,
        }
    }
}

impl PaneConnectionBannerState {
    /// Creates a new state machine seeded from the pane's initial [`ConnectionState`].
    #[must_use]
    pub fn from_initial_state(state: &ConnectionState) -> Self {
        let mut this = Self::default();
        match state {
            ConnectionState::Connected => {
                this.has_ever_connected = true;
            }
            ConnectionState::Connecting => {
                this.phase = PaneConnectionBannerPhase::Connecting {
                    authenticating: false,
                    is_reconnect: false,
                };
            }
            ConnectionState::Authenticating => {
                this.phase = PaneConnectionBannerPhase::Connecting {
                    authenticating: true,
                    is_reconnect: false,
                };
            }
            ConnectionState::Reconnecting { attempt } => {
                this.has_ever_connected = true;
                this.pending_recovery_feedback = true;
                this.phase = PaneConnectionBannerPhase::Reconnecting {
                    attempt: (*attempt).max(1),
                    max_attempts: None,
                    retry_at: None,
                    reason: None,
                    can_cancel: false,
                };
            }
            ConnectionState::Disconnected { reason } => {
                this.has_ever_connected = true;
                this.pending_recovery_feedback = true;
                this.phase = PaneConnectionBannerPhase::Disconnected {
                    reason: sanitize_reason(reason.as_deref()),
                    cancelled_reconnect: false,
                    dismissed: false,
                };
            }
            ConnectionState::Failed { error } => {
                this.pending_recovery_feedback = true;
                this.phase = PaneConnectionBannerPhase::Failed {
                    error: sanitize_error_text(error),
                    attempts: None,
                    max_attempts: None,
                    dismissed: false,
                };
            }
        }
        this
    }

    /// Returns the active visual phase.
    #[inline]
    #[must_use]
    pub const fn phase(&self) -> &PaneConnectionBannerPhase {
        &self.phase
    }

    /// Returns `true` when any overlay pill or banner should currently be rendered.
    #[inline]
    #[must_use]
    pub const fn is_banner_visible(&self) -> bool {
        match self.phase {
            PaneConnectionBannerPhase::Hidden => false,
            PaneConnectionBannerPhase::Disconnected { dismissed, .. }
            | PaneConnectionBannerPhase::Failed { dismissed, .. } => !dismissed,
            PaneConnectionBannerPhase::Connecting { .. }
            | PaneConnectionBannerPhase::Reconnecting { .. }
            | PaneConnectionBannerPhase::Reconnected { .. } => true,
        }
    }

    /// Returns `true` when the terminal canvas should receive a subtle non-blocking dimming veil
    /// so the user immediately sees the session is not live (removed on Dismiss or recovery).
    #[inline]
    #[must_use]
    pub const fn should_dim_pane(&self) -> bool {
        match self.phase {
            PaneConnectionBannerPhase::Reconnecting { .. } => true,
            PaneConnectionBannerPhase::Disconnected { dismissed, .. }
            | PaneConnectionBannerPhase::Failed { dismissed, .. } => !dismissed,
            PaneConnectionBannerPhase::Hidden
            | PaneConnectionBannerPhase::Connecting { .. }
            | PaneConnectionBannerPhase::Reconnected { .. } => false,
        }
    }

    /// Updates state from a transport [`ConnectionState`] transition.
    ///
    /// Returns `true` if visual state changed and the pane should repaint.
    pub fn on_connection_state(&mut self, state: &ConnectionState, now: Instant) -> bool {
        let next = match state {
            ConnectionState::Connecting => PaneConnectionBannerPhase::Connecting {
                authenticating: false,
                is_reconnect: self.pending_recovery_feedback || self.has_ever_connected,
            },
            ConnectionState::Authenticating => PaneConnectionBannerPhase::Connecting {
                authenticating: true,
                is_reconnect: self.pending_recovery_feedback || self.has_ever_connected,
            },
            ConnectionState::Connected => {
                let already_reconnected =
                    matches!(self.phase, PaneConnectionBannerPhase::Reconnected { .. });
                let show_recovered = self.pending_recovery_feedback;
                self.has_ever_connected = true;
                self.pending_recovery_feedback = false;
                if already_reconnected {
                    return false;
                }
                if show_recovered {
                    PaneConnectionBannerPhase::Reconnected {
                        downtime_ms: None,
                        attempts: 1,
                        expires_at: now + RECONNECTED_BANNER_TTL,
                    }
                } else {
                    PaneConnectionBannerPhase::Hidden
                }
            }
            ConnectionState::Reconnecting { attempt } => {
                self.has_ever_connected = true;
                self.pending_recovery_feedback = true;
                let norm_attempt = (*attempt).max(1);
                // Preserve richer metadata (max_attempts, countdown, reason, can_cancel) if a
                // `SessionReconnectUpdate::Reconnecting` for the same attempt arrived first.
                match &self.phase {
                    PaneConnectionBannerPhase::Reconnecting {
                        attempt: cur_attempt,
                        max_attempts,
                        retry_at,
                        reason,
                        can_cancel,
                    } if *cur_attempt == norm_attempt => PaneConnectionBannerPhase::Reconnecting {
                        attempt: norm_attempt,
                        max_attempts: *max_attempts,
                        retry_at: *retry_at,
                        reason: reason.clone(),
                        can_cancel: *can_cancel,
                    },
                    PaneConnectionBannerPhase::Reconnecting {
                        max_attempts,
                        reason,
                        can_cancel,
                        ..
                    } => PaneConnectionBannerPhase::Reconnecting {
                        attempt: norm_attempt,
                        max_attempts: *max_attempts,
                        retry_at: None,
                        reason: reason.clone(),
                        can_cancel: *can_cancel,
                    },
                    _ => PaneConnectionBannerPhase::Reconnecting {
                        attempt: norm_attempt,
                        max_attempts: None,
                        retry_at: None,
                        reason: None,
                        can_cancel: false,
                    },
                }
            }
            ConnectionState::Disconnected { reason } => {
                self.pending_recovery_feedback = true;
                let clean_reason = sanitize_reason(reason.as_deref());
                // Preserve explicit Cancelled state when `SessionReconnectUpdate::Cancelled`
                // preceded `StateChanged(Disconnected)`.
                let was_cancelled = matches!(
                    self.phase,
                    PaneConnectionBannerPhase::Disconnected {
                        cancelled_reconnect: true,
                        ..
                    }
                ) || clean_reason
                    .as_deref()
                    .is_some_and(|r| r.to_ascii_lowercase().contains("reconnect cancelled"));
                PaneConnectionBannerPhase::Disconnected {
                    reason: if was_cancelled { None } else { clean_reason },
                    cancelled_reconnect: was_cancelled,
                    dismissed: false,
                }
            }
            ConnectionState::Failed { error } => {
                self.pending_recovery_feedback = true;
                let clean_err = sanitize_error_text(error);
                // Preserve structured attempt/max_attempts metadata if `SessionReconnectUpdate::Failed`
                // already populated them.
                match &self.phase {
                    PaneConnectionBannerPhase::Failed {
                        attempts,
                        max_attempts,
                        ..
                    } => PaneConnectionBannerPhase::Failed {
                        error: clean_err,
                        attempts: *attempts,
                        max_attempts: *max_attempts,
                        dismissed: false,
                    },
                    _ => PaneConnectionBannerPhase::Failed {
                        error: clean_err,
                        attempts: None,
                        max_attempts: None,
                        dismissed: false,
                    },
                }
            }
        };

        if self.phase == next {
            false
        } else {
            self.phase = next;
            true
        }
    }

    /// Updates state from a structured transport-agnostic [`SessionReconnectUpdate`].
    ///
    /// Returns `true` if visual state changed and the pane should repaint.
    pub fn on_reconnect_update(&mut self, update: &SessionReconnectUpdate, now: Instant) -> bool {
        let next = match update {
            SessionReconnectUpdate::Reconnecting {
                attempt,
                max_attempts,
                next_retry_ms,
                reason,
                can_cancel,
            } => {
                self.has_ever_connected = true;
                self.pending_recovery_feedback = true;
                let retry_at =
                    (*next_retry_ms > 0).then(|| now + Duration::from_millis(*next_retry_ms));
                PaneConnectionBannerPhase::Reconnecting {
                    attempt: (*attempt).max(1),
                    max_attempts: max_attempts.filter(|&m| m > 0),
                    retry_at,
                    reason: sanitize_reason(reason.as_deref()),
                    can_cancel: *can_cancel,
                }
            }
            SessionReconnectUpdate::Reconnected {
                downtime_ms,
                attempts,
            } => {
                self.has_ever_connected = true;
                self.pending_recovery_feedback = false;
                PaneConnectionBannerPhase::Reconnected {
                    downtime_ms: Some(*downtime_ms),
                    attempts: (*attempts).max(1),
                    expires_at: now + RECONNECTED_BANNER_TTL,
                }
            }
            SessionReconnectUpdate::Cancelled => {
                self.pending_recovery_feedback = true;
                PaneConnectionBannerPhase::Disconnected {
                    reason: None,
                    cancelled_reconnect: true,
                    dismissed: false,
                }
            }
            SessionReconnectUpdate::Failed {
                attempts,
                max_attempts,
                error,
            } => {
                self.pending_recovery_feedback = true;
                PaneConnectionBannerPhase::Failed {
                    error: sanitize_error_text(error),
                    attempts: (*attempts > 0).then_some(*attempts),
                    max_attempts: max_attempts.filter(|&m| m > 0),
                    dismissed: false,
                }
            }
        };

        if self.phase == next {
            false
        } else {
            self.phase = next;
            true
        }
    }

    /// Transitions cleanly when the user triggers a manual reconnect/restart on an inactive pane.
    pub fn on_manual_reconnect_started(
        &mut self,
        next_state: &ConnectionState,
        now: Instant,
    ) -> bool {
        self.pending_recovery_feedback = true;
        self.on_connection_state(next_state, now)
    }

    /// Optimistically clears an active backoff countdown when the user clicks **"Reconnect Now"**
    /// so the banner switches immediately from `"in Ns"` to actively dialing.
    pub fn mark_attempting_now(&mut self) -> bool {
        if let PaneConnectionBannerPhase::Reconnecting { retry_at, .. } = &mut self.phase
            && retry_at.take().is_some()
        {
            return true;
        }
        false
    }

    /// Dismisses a dismissible banner (`Disconnected`, `Failed`, or `Reconnected`).
    pub fn dismiss(&mut self) -> bool {
        match &mut self.phase {
            PaneConnectionBannerPhase::Disconnected { dismissed, .. }
            | PaneConnectionBannerPhase::Failed { dismissed, .. } => {
                if *dismissed {
                    false
                } else {
                    *dismissed = true;
                    true
                }
            }
            PaneConnectionBannerPhase::Reconnected { .. } => {
                self.phase = PaneConnectionBannerPhase::Hidden;
                true
            }
            PaneConnectionBannerPhase::Hidden
            | PaneConnectionBannerPhase::Connecting { .. }
            | PaneConnectionBannerPhase::Reconnecting { .. } => false,
        }
    }

    /// Expires any already-elapsed deadline (`Reconnected` TTL or backoff sleep) without
    /// triggering spurious repaints while a countdown still has time remaining.
    ///
    /// Returns `true` only when the phase or deadline actually expired.
    pub fn expire_elapsed(&mut self, now: Instant) -> bool {
        match &mut self.phase {
            PaneConnectionBannerPhase::Reconnected { expires_at, .. } if now >= *expires_at => {
                self.phase = PaneConnectionBannerPhase::Hidden;
                true
            }
            PaneConnectionBannerPhase::Reconnecting { retry_at, .. }
                if retry_at.is_some_and(|deadline| now >= deadline) =>
            {
                *retry_at = None;
                true
            }
            _ => false,
        }
    }

    /// Advances time-sensitive state (`Reconnected` auto-dismiss or backoff countdown rollover).
    ///
    /// Returns `true` when the banner requires a repaint.
    pub fn on_timer_tick(&mut self, now: Instant) -> bool {
        if self.expire_elapsed(now) {
            return true;
        }
        matches!(
            self.phase,
            PaneConnectionBannerPhase::Reconnecting {
                retry_at: Some(_),
                ..
            }
        )
    }

    /// Returns the remaining whole seconds (rounded up) until the next reconnect dial,
    /// or `0` when dialing immediately / not in backoff sleep.
    #[must_use]
    pub fn remaining_retry_secs(&self, now: Instant) -> u64 {
        let PaneConnectionBannerPhase::Reconnecting {
            retry_at: Some(deadline),
            ..
        } = self.phase
        else {
            return 0;
        };
        let Some(rem) = deadline.checked_duration_since(now) else {
            return 0;
        };
        if rem.is_zero() {
            0
        } else {
            u64::try_from(rem.as_millis().div_ceil(1_000)).unwrap_or(u64::MAX)
        }
    }

    /// Computes the exact delay until the next UI state change (countdown second boundary or
    /// `Reconnected` expiry), returning `None` whenever no timer is needed (0 idle wakeups).
    #[must_use]
    pub fn next_timer_delay(&self, now: Instant) -> Option<Duration> {
        match self.phase {
            PaneConnectionBannerPhase::Reconnected { expires_at, .. } => {
                Some(expires_at.saturating_duration_since(now))
            }
            PaneConnectionBannerPhase::Reconnecting {
                retry_at: Some(deadline),
                ..
            } => {
                let rem = deadline.saturating_duration_since(now);
                if rem.is_zero() {
                    return Some(Duration::ZERO);
                }
                let rem_ms = u64::try_from(rem.as_millis()).unwrap_or(u64::MAX);
                // Wake precisely at the next integer-second boundary (e.g. 2.4s -> wake in 400ms
                // when display transitions from 3s to 2s).
                let subsec_ms = rem_ms % 1_000;
                let step_ms = if subsec_ms == 0 { 1_000 } else { subsec_ms };
                Some(
                    Duration::from_millis(step_ms)
                        .max(MIN_COUNTDOWN_TICK)
                        .min(rem),
                )
            }
            _ => None,
        }
    }

    /// Formats the localized primary status message and optional concise detail subtitle.
    #[must_use]
    pub fn format_messages(
        &self,
        is_local: bool,
        now: Instant,
        i18n: &I18nSnapshot,
    ) -> Option<(SharedString, Option<SharedString>)> {
        match &self.phase {
            PaneConnectionBannerPhase::Hidden => None,
            PaneConnectionBannerPhase::Connecting {
                authenticating,
                is_reconnect,
            } => {
                let primary = if *authenticating {
                    i18n.msg_shared(WorkbenchKey::PaneConnAuthenticating)
                } else if *is_reconnect {
                    i18n.msg_shared(WorkbenchKey::PaneConnReconnecting)
                } else {
                    i18n.msg_shared(WorkbenchKey::PaneConnConnecting)
                };
                Some((primary, None))
            }
            PaneConnectionBannerPhase::Reconnecting {
                attempt,
                max_attempts,
                reason,
                ..
            } => {
                let secs = self.remaining_retry_secs(now);
                let primary = match (max_attempts, secs > 0) {
                    (Some(max), true) => i18n.fmt_shared(
                        WorkbenchKey::pane_conn_reconnecting_attempt_max_in(*attempt, *max, secs),
                    ),
                    (None, true) => i18n.fmt_shared(
                        WorkbenchKey::pane_conn_reconnecting_attempt_in(*attempt, secs),
                    ),
                    (Some(max), false) => i18n.fmt_shared(
                        WorkbenchKey::pane_conn_reconnecting_attempt_max(*attempt, *max),
                    ),
                    (None, false) => {
                        i18n.fmt_shared(WorkbenchKey::pane_conn_reconnecting_attempt(*attempt))
                    }
                };
                let detail = reason.as_ref().map(|r| SharedString::from(r.clone()));
                Some((primary, detail))
            }
            PaneConnectionBannerPhase::Disconnected {
                reason,
                cancelled_reconnect,
                dismissed,
            } => {
                if *dismissed {
                    return None;
                }
                let primary = if *cancelled_reconnect {
                    i18n.msg_shared(WorkbenchKey::PaneConnCancelled)
                } else if is_local {
                    i18n.msg_shared(WorkbenchKey::PaneConnExited)
                } else {
                    i18n.msg_shared(WorkbenchKey::PaneConnDisconnected)
                };
                let detail = reason.as_ref().map(|r| SharedString::from(r.clone()));
                Some((primary, detail))
            }
            PaneConnectionBannerPhase::Failed {
                error,
                attempts,
                max_attempts,
                dismissed,
            } => {
                if *dismissed {
                    return None;
                }
                let primary = match (attempts, max_attempts) {
                    (Some(att), Some(max)) => i18n.fmt_shared(
                        WorkbenchKey::pane_conn_reconnect_failed_attempts_max(*att, *max),
                    ),
                    (Some(att), None) => {
                        i18n.fmt_shared(WorkbenchKey::pane_conn_reconnect_failed_attempts(*att))
                    }
                    (None, _) => i18n.msg_shared(WorkbenchKey::PaneConnFailed),
                };
                let detail = (!error.is_empty()).then(|| SharedString::from(error.clone()));
                Some((primary, detail))
            }
            PaneConnectionBannerPhase::Reconnected { downtime_ms, .. } => {
                let primary = match downtime_ms {
                    Some(ms) if *ms >= 1_000 => {
                        let secs = ms.div_ceil(1_000);
                        i18n.fmt_shared(WorkbenchKey::pane_conn_reconnected_after(secs))
                    }
                    _ => i18n.msg_shared(WorkbenchKey::PaneConnReconnected),
                };
                Some((primary, None))
            }
        }
    }
}

/// Interactive callbacks wired from [`super::TerminalPaneView`] into the connection banner.
pub(super) struct PaneConnectionBannerCallbacks {
    pub reconnect_now: Rc<dyn Fn(&mut Window, &mut gpui_kit::App)>,
    pub cancel_reconnect: Rc<dyn Fn(&mut Window, &mut gpui_kit::App)>,
    pub dismiss: Rc<dyn Fn(&mut Window, &mut gpui_kit::App)>,
}

/// Renders the optional subtle non-blocking dimming veil for inactive/reconnecting terminal panes.
///
/// Intentionally has no `.occlude()` or mouse handlers so users can still scroll, read, select,
/// and copy terminal output freely while disconnected or waiting for auto-reconnect.
pub(super) fn render_pane_dim_veil(
    pane_id: PaneId,
    state: &PaneConnectionBannerState,
    theme: &ResolvedTheme,
) -> Option<AnyElement> {
    if !state.should_dim_pane() {
        return None;
    }
    let alpha = if theme.palette.is_light { 0.24 } else { 0.30 };
    Some(
        div()
            .id(ElementId::from(("pane-conn-dim", pane_id.as_u64())))
            .absolute()
            .inset_0()
            .bg(theme.term_bg.alpha(alpha))
            .into_any_element(),
    )
}

/// Renders the floating top-center connection/auto-reconnect status pill inside a terminal pane.
///
/// Inset cleanly from the right edge (`minimap_right_inset_px + 12.0`) so it never collides
/// with the minimap rail (in either reserve-space or translucent overlay mode), custom scrollbar,
/// or top-right keyword-detect alert badges.
#[allow(
    clippy::too_many_arguments,
    reason = "pane connection banner renderer threads pane/session metadata, state, timestamp, layout inset, theme, motion, i18n, and callbacks"
)]
pub(super) fn render_pane_connection_banner(
    pane_id: PaneId,
    session_id: SessionId,
    is_local: bool,
    state: &PaneConnectionBannerState,
    now: Instant,
    minimap_right_inset_px: f32,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    i18n: &I18nSnapshot,
    callbacks: PaneConnectionBannerCallbacks,
) -> Option<AnyElement> {
    let (primary, detail) = state.format_messages(is_local, now, i18n)?;
    let ct = &theme.components;
    let pane_key = pane_id.as_u64();

    let (tone, icon, is_pulsing, is_compact) = match state.phase() {
        PaneConnectionBannerPhase::Hidden => return None,
        PaneConnectionBannerPhase::Connecting { is_reconnect, .. } => (
            if *is_reconnect {
                Tone::Warning
            } else {
                Tone::Accent
            },
            IconName::RefreshCw,
            true,
            true,
        ),
        PaneConnectionBannerPhase::Reconnecting { .. } => {
            (Tone::Warning, IconName::RefreshCw, true, false)
        }
        PaneConnectionBannerPhase::Disconnected {
            reason,
            cancelled_reconnect,
            ..
        } => {
            let tone = if *cancelled_reconnect || reason.is_none() {
                Tone::Warning
            } else {
                Tone::Danger
            };
            (tone, IconName::Unplug, false, false)
        }
        PaneConnectionBannerPhase::Failed { .. } => {
            (Tone::Danger, IconName::AlertCircle, false, false)
        }
        PaneConnectionBannerPhase::Reconnected { .. } => {
            (Tone::Success, IconName::Check, false, true)
        }
    };

    let (tone_tint, tone_fg, tone_border) = ct.tone_colors(tone);
    let a11y_summary = match &detail {
        Some(sub) => SharedString::from(format!("{primary} — {sub}")),
        None => primary.clone(),
    };

    let mut text_col = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(1.5))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .text_size(ui_rem(if is_compact { 11.5 } else { 12.0 }))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .whitespace_nowrap()
                .truncate()
                .child(primary),
        );

    if let Some(sub) = detail {
        text_col = text_col.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(sub),
        );
    }

    let mut actions = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0));
    let mut has_actions = false;

    match state.phase() {
        PaneConnectionBannerPhase::Reconnecting { can_cancel, .. } => {
            has_actions = true;
            let reconnect_cb = callbacks.reconnect_now;
            actions = actions.child(
                Button::new(
                    ("pane-conn-reconnect-now", pane_key),
                    i18n.msg_shared(WorkbenchKey::PaneConnReconnectNow),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Xs)
                .icon(IconName::RefreshCw)
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    reconnect_cb(window, cx);
                }),
            );
            if *can_cancel {
                let cancel_cb = callbacks.cancel_reconnect;
                actions = actions.child(
                    Button::new(
                        ("pane-conn-cancel", pane_key),
                        i18n.msg_shared(WorkbenchKey::PaneConnCancel),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        cancel_cb(window, cx);
                    }),
                );
            }
        }
        PaneConnectionBannerPhase::Disconnected { .. } => {
            has_actions = true;
            let reconnect_cb = callbacks.reconnect_now;
            let dismiss_cb = callbacks.dismiss;
            let action_label = if is_local {
                i18n.msg_shared(WorkbenchKey::PaneConnRestart)
            } else {
                i18n.msg_shared(WorkbenchKey::PaneConnReconnect)
            };
            actions = actions
                .child(
                    Button::new(("pane-conn-reconnect", pane_key), action_label, ct)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Xs)
                        .icon(IconName::RefreshCw)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            cx.stop_propagation();
                            reconnect_cb(window, cx);
                        }),
                )
                .child(
                    IconButton::new(("pane-conn-dismiss", pane_key), IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .tooltip(i18n.msg_shared(WorkbenchKey::PaneConnDismiss))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            cx.stop_propagation();
                            dismiss_cb(window, cx);
                        }),
                );
        }
        PaneConnectionBannerPhase::Failed { .. } => {
            has_actions = true;
            let reconnect_cb = callbacks.reconnect_now;
            let dismiss_cb = callbacks.dismiss;
            actions = actions
                .child(
                    Button::new(
                        ("pane-conn-retry", pane_key),
                        i18n.msg_shared(WorkbenchKey::PaneConnReconnectNow),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Xs)
                    .icon(IconName::RefreshCw)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        reconnect_cb(window, cx);
                    }),
                )
                .child(
                    IconButton::new(("pane-conn-dismiss-fail", pane_key), IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .tooltip(i18n.msg_shared(WorkbenchKey::PaneConnDismiss))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            cx.stop_propagation();
                            dismiss_cb(window, cx);
                        }),
                );
        }
        PaneConnectionBannerPhase::Reconnected { .. } => {
            has_actions = true;
            let dismiss_cb = callbacks.dismiss;
            actions = actions.child(
                IconButton::new(("pane-conn-dismiss-ok", pane_key), IconName::Close, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(11.0)
                    .tooltip(i18n.msg_shared(WorkbenchKey::PaneConnDismiss))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        dismiss_cb(window, cx);
                    }),
            );
        }
        PaneConnectionBannerPhase::Connecting { .. } | PaneConnectionBannerPhase::Hidden => {}
    }

    let mut card = div()
        .id(ElementId::from(("pane-conn-banner", pane_key)))
        .role(gpui_kit::Role::Alert)
        .aria_label(a11y_summary)
        .relative()
        .overflow_hidden()
        .max_w(ui_rem(if is_compact { 380.0 } else { 560.0 }))
        .min_w(px(0.0))
        .px(ui_rem(if is_compact { 10.0 } else { 12.0 }))
        .py(ui_rem(if is_compact { 5.5 } else { 7.5 }))
        .rounded(ui_rem(ct.radius_md))
        .bg(ct.popover_bg)
        .border_1()
        .border_color(tone_border)
        .shadow(ct.popover_shadow(&motion))
        .occlude()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        // Subtle semantic surface wash matching Pawsh's native Toast/Banner visual language
        .child(div().absolute().inset_0().bg(tone_tint.alpha(tone_tint.a * 0.65)))
        .child(
            div()
                .relative()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if is_pulsing {
                            StatusDot::from_tone(tone, ct)
                                .size(7.0)
                                .pulsing(("pane-conn-dot", session_id.as_u64()), true)
                                .motion(motion)
                                .into_any_element()
                        } else {
                            Icon::new(IconSource::from(icon), 14.0, tone_fg).into_any_element()
                        }),
                )
                .child(text_col)
                .when(has_actions, |d| d.child(actions)),
        );

    // Keep explicit left semantic accent stripe on full banners for unmistakable scannability.
    if !is_compact {
        card = card.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(px(3.0))
                .bg(tone_fg),
        );
    }

    let right_inset = minimap_right_inset_px.max(0.0) + 12.0;
    Some(
        div()
            .absolute()
            .top(ui_rem(10.0))
            .left(px(12.0))
            .right(px(right_inset))
            .flex()
            .justify_center()
            .child(card)
            .into_any_element(),
    )
}

/// Helper building the [`HostAction`] dispatched when cancelling auto-reconnect for `session_id`.
#[inline]
#[must_use]
pub(super) fn cancel_reconnect_host_action(session_id: SessionId) -> HostAction {
    HostAction::SendTransportControl {
        session_id,
        control: TransportControl::new(CONTROL_CANCEL_RECONNECT, ()),
    }
}

fn sanitize_reason(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(truncate_single_line(trimmed, MAX_REASON_CHARS))
}

fn sanitize_error_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    truncate_single_line(trimmed, MAX_REASON_CHARS)
}

fn truncate_single_line(text: &str, max_chars: usize) -> String {
    let single_line = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if single_line.chars().count() <= max_chars {
        single_line
    } else {
        let mut out: String = single_line.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, Locale};

    fn test_i18n(locale: Locale) -> I18nSnapshot {
        let reg = I18nRegistry::with_core_bundles(locale);
        reg.batch(|tx| {
            tx.register_bundles(
                &pawsh_core::PluginId::new(crate::i18n::APP_I18N_OWNER),
                crate::i18n::APP_BUNDLES,
            );
        });
        (*reg.snapshot()).clone()
    }

    #[test]
    fn initial_connect_to_connected_stays_quiet_without_reconnected_pill() {
        let now = Instant::now();
        let mut st = PaneConnectionBannerState::from_initial_state(&ConnectionState::Connecting);
        assert!(st.is_banner_visible());
        assert!(!st.should_dim_pane());

        assert!(st.on_connection_state(&ConnectionState::Authenticating, now));
        assert!(matches!(
            st.phase(),
            PaneConnectionBannerPhase::Connecting {
                authenticating: true,
                is_reconnect: false
            }
        ));

        assert!(st.on_connection_state(&ConnectionState::Connected, now));
        assert_eq!(st.phase(), &PaneConnectionBannerPhase::Hidden);
        assert!(!st.is_banner_visible());
        assert!(!st.should_dim_pane());
        assert_eq!(st.next_timer_delay(now), None);
    }

    #[test]
    fn disconnect_reconnecting_countdown_reconnect_now_and_recovery_lifecycle() {
        let t0 = Instant::now();
        let mut st = PaneConnectionBannerState::from_initial_state(&ConnectionState::Connected);
        assert_eq!(st.phase(), &PaneConnectionBannerPhase::Hidden);

        // Enter reconnecting with 3.4s backoff -> displays 4s, next wake in 400ms
        assert!(st.on_reconnect_update(
            &SessionReconnectUpdate::Reconnecting {
                attempt: 2,
                max_attempts: Some(5),
                next_retry_ms: 3_400,
                reason: Some("connection reset by peer".into()),
                can_cancel: true,
            },
            t0,
        ));
        assert!(st.is_banner_visible());
        assert!(st.should_dim_pane());
        assert_eq!(st.remaining_retry_secs(t0), 4);
        assert_eq!(st.next_timer_delay(t0), Some(Duration::from_millis(400)));

        let en = test_i18n(Locale::En);
        let (title, detail) = st.format_messages(false, t0, &en).expect("banner visible");
        assert!(title.contains("2/5"), "got: {title}");
        assert!(title.contains("4s"), "got: {title}");
        assert_eq!(detail.as_deref(), Some("connection reset by peer"));

        let zh = test_i18n(Locale::ZhCn);
        let (zh_title, _) = st
            .format_messages(false, t0, &zh)
            .expect("zh banner visible");
        assert!(zh_title.contains("2/5"), "got: {zh_title}");
        assert!(zh_title.contains('4'), "got: {zh_title}");

        // Matching StateChanged(Reconnecting { attempt: 2 }) preserves rich metadata & countdown
        assert!(!st.on_connection_state(&ConnectionState::Reconnecting { attempt: 2 }, t0));
        assert_eq!(st.remaining_retry_secs(t0), 4);

        // Advance past 400ms boundary -> now 3s remaining, next wake in 1000ms
        let t1 = t0 + Duration::from_millis(400);
        assert!(st.on_timer_tick(t1));
        assert_eq!(st.remaining_retry_secs(t1), 3);
        assert_eq!(st.next_timer_delay(t1), Some(Duration::from_secs(1)));

        // Clicking Reconnect Now immediately clears countdown
        assert!(st.mark_attempting_now());
        assert_eq!(st.remaining_retry_secs(t1), 0);
        assert_eq!(st.next_timer_delay(t1), None);
        let (dialing_title, _) = st.format_messages(false, t1, &en).unwrap();
        assert!(dialing_title.contains("2/5") && !dialing_title.contains("in "));

        // Recovery emits calm Reconnected pill that auto-expires after 3s
        let t2 = t1 + Duration::from_millis(500);
        assert!(st.on_reconnect_update(
            &SessionReconnectUpdate::Reconnected {
                downtime_ms: 4_200,
                attempts: 2,
            },
            t2,
        ));
        assert!(st.is_banner_visible());
        assert!(!st.should_dim_pane());
        let (ok_title, ok_detail) = st.format_messages(false, t2, &en).unwrap();
        assert!(
            ok_title.contains("Reconnected") && ok_title.contains("5s"),
            "got: {ok_title}"
        );
        assert!(ok_detail.is_none());

        // Subsequent StateChanged(Connected) keeps the recovery pill visible (does not wipe it immediately)
        assert!(!st.on_connection_state(&ConnectionState::Connected, t2));
        assert!(matches!(
            st.phase(),
            PaneConnectionBannerPhase::Reconnected { .. }
        ));
        assert!(st.next_timer_delay(t2).is_some());

        // After TTL expires, timer tick hides banner cleanly (0 idle timers)
        let t3 = t2 + RECONNECTED_BANNER_TTL;
        assert!(st.on_timer_tick(t3));
        assert_eq!(st.phase(), &PaneConnectionBannerPhase::Hidden);
        assert_eq!(st.next_timer_delay(t3), None);

        // Subsequent spurious StateChanged(Connected) stays quiet (does not re-show old recovery pill)
        assert!(!st.on_connection_state(&ConnectionState::Connected, t3));
        assert_eq!(st.phase(), &PaneConnectionBannerPhase::Hidden);
    }

    #[test]
    fn failed_cancelled_and_dismiss_transitions_behave_cleanly() {
        let now = Instant::now();
        let mut st = PaneConnectionBannerState::from_initial_state(&ConnectionState::Connected);
        let en = test_i18n(Locale::En);

        // Exhausted auto-reconnect -> Failed with attempt count
        assert!(st.on_reconnect_update(
            &SessionReconnectUpdate::Failed {
                attempts: 5,
                max_attempts: Some(5),
                error: "host unreachable".into(),
            },
            now,
        ));
        // Followed by StateChanged(Failed) preserves attempts/max_attempts
        st.on_connection_state(
            &ConnectionState::Failed {
                error: "host unreachable".into(),
            },
            now,
        );
        let (title, detail) = st.format_messages(false, now, &en).unwrap();
        assert!(title.contains("5/5"), "got: {title}");
        assert_eq!(detail.as_deref(), Some("host unreachable"));
        assert!(st.should_dim_pane());

        // Dismiss removes both banner and dimming veil
        assert!(st.dismiss());
        assert!(!st.is_banner_visible());
        assert!(!st.should_dim_pane());
        assert!(!st.dismiss(), "second dismiss is a no-op");

        // Manual reconnect clears dismissed state and shows Reconnecting...
        assert!(st.on_manual_reconnect_started(&ConnectionState::Connecting, now));
        assert!(st.is_banner_visible());
        assert!(!st.should_dim_pane());
        let (title, _) = st.format_messages(false, now, &en).unwrap();
        assert_eq!(title.as_ref(), "Reconnecting…");

        // Recovery after manual reconnect shows brief Reconnected pill
        assert!(st.on_connection_state(&ConnectionState::Connected, now));
        assert!(matches!(
            st.phase(),
            PaneConnectionBannerPhase::Reconnected { .. }
        ));

        // Cancel during auto-reconnect
        assert!(st.on_reconnect_update(
            &SessionReconnectUpdate::Reconnecting {
                attempt: 1,
                max_attempts: None,
                next_retry_ms: 1_000,
                reason: None,
                can_cancel: true,
            },
            now,
        ));
        assert!(st.on_reconnect_update(&SessionReconnectUpdate::Cancelled, now));
        assert!(
            st.on_connection_state(
                &ConnectionState::Disconnected {
                    reason: Some("reconnect cancelled by user".into()),
                },
                now,
            ) || matches!(
                st.phase(),
                PaneConnectionBannerPhase::Disconnected {
                    cancelled_reconnect: true,
                    ..
                }
            )
        );
        let (cancel_title, _) = st.format_messages(false, now, &en).unwrap();
        assert_eq!(cancel_title.as_ref(), "Auto-reconnect cancelled");
    }

    #[test]
    fn local_session_exit_uses_exited_copy_and_utf8_reason_truncates_safely() {
        let now = Instant::now();
        let mut st = PaneConnectionBannerState::from_initial_state(&ConnectionState::Connected);
        let long_cn = "网络连接异常中断，请检查本地代理与防火墙配置".repeat(6);
        assert!(st.on_connection_state(
            &ConnectionState::Disconnected {
                reason: Some(long_cn),
            },
            now,
        ));
        let en = test_i18n(Locale::En);
        let (title, detail) = st.format_messages(true, now, &en).unwrap();
        assert_eq!(title.as_ref(), "Session exited");
        let detail = detail.unwrap();
        assert!(detail.ends_with('…'));
        assert_eq!(detail.chars().count(), MAX_REASON_CHARS + 1);
    }
}
