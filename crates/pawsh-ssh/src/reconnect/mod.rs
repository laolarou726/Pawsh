//! Seamless ("senseless") SSH reconnect policy, backoff calculation, status notices,
//! and cross-platform OS wake/network-change monitoring.

pub mod monitor;

pub use monitor::{SystemLifecycleMonitor, SystemResumeEvent};

use pawsh_core::SessionId;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Policy governing automatic silent SSH reconnection on unexpected transport loss,
/// sleep/hibernation wake, or network interface changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReconnectPolicy {
    /// Whether automatic silent reconnection is enabled for this session.
    pub enabled: bool,
    /// Maximum consecutive reconnect attempts before giving up (`0` = unlimited until cancelled).
    pub max_attempts: u32,
    /// Initial retry delay in milliseconds before attempt #1.
    pub initial_backoff_ms: u64,
    /// Upper bound on exponential retry backoff in milliseconds.
    pub max_backoff_ms: u64,
    /// Timeout in milliseconds for active `send_ping()` liveness probes triggered on wake/net change.
    pub probe_timeout_ms: u64,
    /// Probe and silently reconnect when the OS wakes from sleep or hibernation.
    pub reconnect_on_wake: bool,
    /// Probe and silently reconnect when OS network interfaces / routes change.
    pub reconnect_on_network_change: bool,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            max_attempts: 10,
            initial_backoff_ms: 500,
            max_backoff_ms: 15_000,
            probe_timeout_ms: 3_000,
            reconnect_on_wake: true,
            reconnect_on_network_change: true,
        }
    }
}

impl ReconnectPolicy {
    /// Disabled reconnect policy (transport terminates cleanly on first disconnect).
    pub const fn disabled() -> Self {
        Self {
            enabled: false,
            max_attempts: 0,
            initial_backoff_ms: 500,
            max_backoff_ms: 15_000,
            probe_timeout_ms: 3_000,
            reconnect_on_wake: false,
            reconnect_on_network_change: false,
        }
    }

    /// Returns whether attempt `attempt` (1-indexed) is permitted by `max_attempts`.
    #[inline]
    pub fn allows_attempt(&self, attempt: u32) -> bool {
        if !self.enabled {
            return false;
        }
        self.max_attempts == 0 || attempt <= self.max_attempts
    }

    /// Computes capped exponential backoff for 1-indexed `attempt` with small deterministic spread.
    pub fn backoff_for_attempt(&self, attempt: u32) -> Duration {
        let base = self.initial_backoff_ms.max(50);
        let cap = self.max_backoff_ms.max(base);
        let shift = attempt.saturating_sub(1).min(16);
        let exp = base.saturating_mul(1u64 << shift).min(cap);
        // Deterministic mild jitter (+0..12.5%) avoids thundering-herd without needing RNG.
        let jitter = (exp / 8).min(500) * u64::from((attempt.wrapping_mul(37)) % 5) / 4;
        Duration::from_millis(exp.saturating_add(jitter).min(cap))
    }

    /// Duration used for post-wake / post-network-change SSH liveness probes.
    #[inline]
    pub fn probe_timeout(&self) -> Duration {
        Duration::from_millis(self.probe_timeout_ms.clamp(250, 30_000))
    }
}

/// Subtle, non-intrusive status transition emitted during seamless SSH reconnection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ReconnectNoticeState {
    Reconnecting {
        attempt: u32,
        next_retry_ms: u64,
        reason: String,
    },
    Reconnected {
        downtime_ms: u64,
        attempts: u32,
    },
    Cancelled,
    GaveUp {
        error: String,
    },
}

/// Event payload carried by [`crate::SshPluginEvent::ReconnectNotice`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconnectNotice {
    pub session_id: SessionId,
    pub host: String,
    pub state: ReconnectNoticeState,
}

impl ReconnectNotice {
    /// Formats a concise human-readable hint suitable for subtle status pills/toasts.
    pub fn summary_message(&self) -> String {
        match &self.state {
            ReconnectNoticeState::Reconnecting {
                attempt, reason, ..
            } => format!(
                "Reconnecting to {} (attempt {attempt}): {reason}",
                self.host
            ),
            ReconnectNoticeState::Reconnected {
                downtime_ms,
                attempts,
            } => {
                if *attempts <= 1 && *downtime_ms < 2_000 {
                    format!("Reconnected silently to {}", self.host)
                } else {
                    format!(
                        "Reconnected to {} after {:.1}s",
                        self.host,
                        (*downtime_ms as f64) / 1000.0
                    )
                }
            }
            ReconnectNoticeState::Cancelled => format!("Reconnect cancelled for {}", self.host),
            ReconnectNoticeState::GaveUp { error } => {
                format!("Could not reconnect to {}: {error}", self.host)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_is_monotonic_and_capped() {
        let policy = ReconnectPolicy {
            enabled: true,
            max_attempts: 5,
            initial_backoff_ms: 200,
            max_backoff_ms: 2_000,
            ..Default::default()
        };
        assert!(policy.allows_attempt(1));
        assert!(policy.allows_attempt(5));
        assert!(!policy.allows_attempt(6));

        let d1 = policy.backoff_for_attempt(1);
        let d2 = policy.backoff_for_attempt(2);
        let d10 = policy.backoff_for_attempt(10);
        assert!(d1 >= Duration::from_millis(200));
        assert!(d2 >= d1);
        assert!(d10 <= Duration::from_millis(2_000));
    }

    #[test]
    fn zero_max_attempts_allows_unlimited_when_enabled() {
        let p = ReconnectPolicy {
            max_attempts: 0,
            ..Default::default()
        };
        assert!(p.allows_attempt(999));
        assert!(!ReconnectPolicy::disabled().allows_attempt(1));
    }
}
