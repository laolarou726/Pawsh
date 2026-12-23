//! Mandatory loop-prevention and rate-limit guardrails for `pawsh.triggers`.
//!
//! Protects Expect-style `SendText` auto-responses and noisy output triggers against infinite
//! prompt/echo loops with four layered controls:
//! 1. One-shot (`fire_once`) per-session flag
//! 2. Per-rule / per-session cooldown (`cooldown_ms`)
//! 3. Sliding 60-second per-rule / per-session firing rate cap (`max_per_minute`)
//! 4. Per-session consecutive auto-send cap (`max_consecutive_auto_sends`) without intervening
//!    user input (automatically reset on [`pawsh_plugin_api::HostEvent::TerminalInputActivity`])

use pawsh_core::SessionId;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

pub const DEFAULT_SEND_COOLDOWN_MS: u64 = 1_500;
pub const DEFAULT_ACTION_COOLDOWN_MS: u64 = 1_000;
pub const DEFAULT_SEND_MAX_PER_MINUTE: u32 = 10;
pub const DEFAULT_ACTION_MAX_PER_MINUTE: u32 = 30;
pub const DEFAULT_MAX_CONSECUTIVE_AUTO_SENDS: u32 = 3;
pub const MAX_COOLDOWN_MS: u64 = 300_000;
pub const MAX_PER_MINUTE_CAP: u32 = 600;
pub const MAX_CONSECUTIVE_CAP: u32 = 50;

const RATE_WINDOW_MS: u64 = 60_000;

/// Per-rule loop & rate-limit guardrail settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TriggerGuardrails {
    /// Minimum milliseconds required between consecutive firings of this rule on the same session.
    pub cooldown_ms: u64,
    /// Maximum times this rule may fire on a single session within any rolling 60-second window.
    pub max_per_minute: u32,
    /// Maximum consecutive `SendText` auto-sends allowed on a session without user input.
    /// Clamped to at least `1` for `SendText` actions so unbounded loops are impossible.
    pub max_consecutive_auto_sends: u32,
    /// When `true`, this rule fires at most once per session until reset or session close.
    pub fire_once: bool,
}

impl Default for TriggerGuardrails {
    fn default() -> Self {
        Self::for_send_text()
    }
}

impl TriggerGuardrails {
    pub const fn for_send_text() -> Self {
        Self {
            cooldown_ms: DEFAULT_SEND_COOLDOWN_MS,
            max_per_minute: DEFAULT_SEND_MAX_PER_MINUTE,
            max_consecutive_auto_sends: DEFAULT_MAX_CONSECUTIVE_AUTO_SENDS,
            fire_once: false,
        }
    }

    pub const fn for_passive_action() -> Self {
        Self {
            cooldown_ms: DEFAULT_ACTION_COOLDOWN_MS,
            max_per_minute: DEFAULT_ACTION_MAX_PER_MINUTE,
            max_consecutive_auto_sends: DEFAULT_MAX_CONSECUTIVE_AUTO_SENDS,
            fire_once: false,
        }
    }

    /// Returns a safely clamped copy enforcing non-zero safety ceilings.
    pub fn clamped(&self, is_send_text: bool) -> Self {
        let min_per_min = 1;
        let max_per_minute = self.max_per_minute.clamp(min_per_min, MAX_PER_MINUTE_CAP);
        let max_consecutive_auto_sends = if is_send_text {
            self.max_consecutive_auto_sends
                .clamp(1, MAX_CONSECUTIVE_CAP)
        } else {
            self.max_consecutive_auto_sends.min(MAX_CONSECUTIVE_CAP)
        };
        Self {
            cooldown_ms: self.cooldown_ms.min(MAX_COOLDOWN_MS),
            max_per_minute,
            max_consecutive_auto_sends,
            fire_once: self.fire_once,
        }
    }
}

/// Specific guardrail that suppressed a matched trigger firing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuppressionReason {
    FireOnceAlreadyFired,
    CooldownActive { remaining_ms: u64 },
    RateLimitExceeded { limit_per_minute: u32 },
    MaxConsecutiveAutoSends { limit: u32 },
}

/// Evaluation verdict from [`GuardrailTracker`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardrailDecision {
    Allow,
    Suppressed(SuppressionReason),
}

impl GuardrailDecision {
    #[inline]
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::Allow)
    }
}

/// Summary snapshot of guardrail runtime counters surfaced in the Triggers Manager UI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuardrailStatusSnapshot {
    pub total_fired: u64,
    pub total_suppressed: u64,
    pub active_fire_once_locks: usize,
    pub sessions_with_auto_sends: usize,
    pub max_session_consecutive_auto_sends: u32,
}

#[derive(Clone, Debug, Default)]
struct RuleSessionHistory {
    last_fired_ms: Option<u64>,
    recent_timestamps_ms: VecDeque<u64>,
}

/// Runtime per-session & per-rule loop/rate-limit enforcement tracker.
#[derive(Clone, Debug, Default)]
pub struct GuardrailTracker {
    history: HashMap<(String, SessionId), RuleSessionHistory>,
    fired_once: HashSet<(String, SessionId)>,
    consecutive_auto_sends: HashMap<SessionId, u32>,
    total_fired: u64,
    total_suppressed: u64,
}

impl GuardrailTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Evaluates all mandatory guardrails for `(rule_id, session_id)` at `now_ms`.
    /// If allowed, atomically records the firing timestamp and updates consecutive auto-send count.
    pub fn check_and_record(
        &mut self,
        rule_id: &str,
        session_id: SessionId,
        is_send_text: bool,
        guardrails: &TriggerGuardrails,
        now_ms: u64,
    ) -> GuardrailDecision {
        let g = guardrails.clamped(is_send_text);
        let key = (rule_id.to_string(), session_id);

        // 1. One-shot (`fire_once`)
        if g.fire_once && self.fired_once.contains(&key) {
            self.total_suppressed = self.total_suppressed.saturating_add(1);
            return GuardrailDecision::Suppressed(SuppressionReason::FireOnceAlreadyFired);
        }

        // 2. Per-session consecutive auto-send cap (without intervening user input)
        if is_send_text {
            let consec = self
                .consecutive_auto_sends
                .get(&session_id)
                .copied()
                .unwrap_or(0);
            if consec >= g.max_consecutive_auto_sends {
                self.total_suppressed = self.total_suppressed.saturating_add(1);
                return GuardrailDecision::Suppressed(SuppressionReason::MaxConsecutiveAutoSends {
                    limit: g.max_consecutive_auto_sends,
                });
            }
        }

        let entry = self.history.entry(key.clone()).or_default();

        // 3. Per-rule cooldown
        if g.cooldown_ms > 0
            && let Some(last_ms) = entry.last_fired_ms
        {
            let elapsed = now_ms.saturating_sub(last_ms);
            if elapsed < g.cooldown_ms {
                self.total_suppressed = self.total_suppressed.saturating_add(1);
                return GuardrailDecision::Suppressed(SuppressionReason::CooldownActive {
                    remaining_ms: g.cooldown_ms - elapsed,
                });
            }
        }

        // 4. Rolling 60-second rate limit
        let window_start = now_ms.saturating_sub(RATE_WINDOW_MS);
        while let Some(&front) = entry.recent_timestamps_ms.front() {
            if front < window_start {
                entry.recent_timestamps_ms.pop_front();
            } else {
                break;
            }
        }
        if entry.recent_timestamps_ms.len() >= g.max_per_minute as usize {
            self.total_suppressed = self.total_suppressed.saturating_add(1);
            return GuardrailDecision::Suppressed(SuppressionReason::RateLimitExceeded {
                limit_per_minute: g.max_per_minute,
            });
        }

        // Allowed — commit state updates
        entry.last_fired_ms = Some(now_ms);
        entry.recent_timestamps_ms.push_back(now_ms);
        if g.fire_once {
            self.fired_once.insert(key);
        }
        if is_send_text {
            let counter = self.consecutive_auto_sends.entry(session_id).or_insert(0);
            *counter = counter.saturating_add(1);
        }
        self.total_fired = self.total_fired.saturating_add(1);
        GuardrailDecision::Allow
    }

    /// Resets the consecutive auto-send counter for `session_id` whenever the human operator
    /// interacts with that terminal session.
    pub fn on_user_input(&mut self, session_id: SessionId) {
        self.consecutive_auto_sends.remove(&session_id);
    }

    /// Clears the one-shot (`fire_once`) lock for a single `(session_id, rule_id)` pair
    /// (e.g. when a nested remote SSH session exits so a subsequent SSH in the same tab can
    /// detect banners again).
    pub fn clear_fire_once(&mut self, session_id: SessionId, rule_id: &str) {
        self.fired_once.remove(&(rule_id.to_string(), session_id));
    }

    /// Purges all tracking state for a closed session.
    pub fn forget_session(&mut self, session_id: SessionId) {
        self.history.retain(|(_, sid), _| *sid != session_id);
        self.fired_once.retain(|(_, sid)| *sid != session_id);
        self.consecutive_auto_sends.remove(&session_id);
    }

    /// Clears all cooldowns, rolling windows, fire-once locks, and consecutive counters.
    pub fn reset_all(&mut self) {
        self.history.clear();
        self.fired_once.clear();
        self.consecutive_auto_sends.clear();
    }

    pub fn consecutive_auto_sends_for(&self, session_id: SessionId) -> u32 {
        self.consecutive_auto_sends
            .get(&session_id)
            .copied()
            .unwrap_or(0)
    }

    #[inline]
    pub fn has_consecutive_auto_sends(&self) -> bool {
        !self.consecutive_auto_sends.is_empty()
    }

    pub fn status_snapshot(&self) -> GuardrailStatusSnapshot {
        let max_consec = self
            .consecutive_auto_sends
            .values()
            .copied()
            .max()
            .unwrap_or(0);
        GuardrailStatusSnapshot {
            total_fired: self.total_fired,
            total_suppressed: self.total_suppressed,
            active_fire_once_locks: self.fired_once.len(),
            sessions_with_auto_sends: self.consecutive_auto_sends.len(),
            max_session_consecutive_auto_sends: max_consec,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_cooldown_rate_limit_consecutive_auto_send_and_fire_once() {
        let mut tracker = GuardrailTracker::new();
        let sid = SessionId::new();

        // 1. Cooldown enforcement
        let g_cool = TriggerGuardrails {
            cooldown_ms: 1_000,
            max_per_minute: 10,
            max_consecutive_auto_sends: 10,
            fire_once: false,
        };
        assert_eq!(
            tracker.check_and_record("r_cool", sid, false, &g_cool, 5_000),
            GuardrailDecision::Allow
        );
        assert_eq!(
            tracker.check_and_record("r_cool", sid, false, &g_cool, 5_400),
            GuardrailDecision::Suppressed(SuppressionReason::CooldownActive { remaining_ms: 600 })
        );
        assert_eq!(
            tracker.check_and_record("r_cool", sid, false, &g_cool, 6_000),
            GuardrailDecision::Allow
        );

        // 2. Max triggers per minute enforcement
        let g_rate = TriggerGuardrails {
            cooldown_ms: 0,
            max_per_minute: 2,
            max_consecutive_auto_sends: 10,
            fire_once: false,
        };
        assert!(
            tracker
                .check_and_record("r_rate", sid, false, &g_rate, 10_000)
                .is_allowed()
        );
        assert!(
            tracker
                .check_and_record("r_rate", sid, false, &g_rate, 20_000)
                .is_allowed()
        );
        assert_eq!(
            tracker.check_and_record("r_rate", sid, false, &g_rate, 30_000),
            GuardrailDecision::Suppressed(SuppressionReason::RateLimitExceeded {
                limit_per_minute: 2
            })
        );
        // After rolling 60s window expires, firing resumes
        assert!(
            tracker
                .check_and_record("r_rate", sid, false, &g_rate, 71_000)
                .is_allowed()
        );

        // 3. Max consecutive auto-sends without user input + reset on user input
        let g_send = TriggerGuardrails {
            cooldown_ms: 0,
            max_per_minute: 20,
            max_consecutive_auto_sends: 2,
            fire_once: false,
        };
        assert!(
            tracker
                .check_and_record("r_send", sid, true, &g_send, 100_000)
                .is_allowed()
        );
        assert!(
            tracker
                .check_and_record("r_send", sid, true, &g_send, 100_100)
                .is_allowed()
        );
        assert_eq!(
            tracker.check_and_record("r_send", sid, true, &g_send, 100_200),
            GuardrailDecision::Suppressed(SuppressionReason::MaxConsecutiveAutoSends { limit: 2 })
        );
        tracker.on_user_input(sid);
        assert_eq!(tracker.consecutive_auto_sends_for(sid), 0);
        assert!(
            tracker
                .check_and_record("r_send", sid, true, &g_send, 100_300)
                .is_allowed()
        );

        // 4. Fire-once per session
        let g_once = TriggerGuardrails {
            cooldown_ms: 0,
            max_per_minute: 10,
            max_consecutive_auto_sends: 5,
            fire_once: true,
        };
        assert!(
            tracker
                .check_and_record("r_once", sid, false, &g_once, 200_000)
                .is_allowed()
        );
        assert_eq!(
            tracker.check_and_record("r_once", sid, false, &g_once, 210_000),
            GuardrailDecision::Suppressed(SuppressionReason::FireOnceAlreadyFired)
        );
        // Different session can still fire the one-shot rule
        let sid2 = SessionId::new();
        assert!(
            tracker
                .check_and_record("r_once", sid2, false, &g_once, 210_000)
                .is_allowed()
        );
    }
}
