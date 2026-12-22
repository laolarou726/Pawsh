//! Built-in Local Predictive Echo state machine (`PredictiveEchoEngine`) and Mosh roaming
//! telemetry tracker.
//!
//! Models Mosh's speculative local echo epochs (`adaptive`, `always`, `never`, `experimental`):
//! - Tracks speculative printable characters typed by the user with monotonic epochs.
//! - Confirms characters against echoed server output and computes EWMA RTT (`rtt_ms`).
//! - Rolls back pending speculative characters cleanly on Backspace (`0x08` / `0x7F`) or on
//!   server echo divergence (misprediction, e.g. password prompt or shell completion).
//! - Computes visual presentation styling (`Hidden` / `Normal` / `Underlined` / `Dimmed`) based
//!   on prediction mode, RTT thresholds, and UDP roaming state.

use crate::i18n::MoshKey;
use crate::model::MoshPredictMode;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Visual styling applied to speculative unconfirmed characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredictionDisplayStyle {
    /// Speculative echo is inactive (e.g. `never` mode or low-latency `adaptive` mode).
    #[default]
    Hidden,
    /// Speculative echo is active at normal contrast.
    Normal,
    /// Latency exceeds `underline_ms`; speculative characters should render underlined.
    Underlined,
    /// Link is roaming/stalled; speculative characters should render dimmed & underlined.
    Dimmed,
}

/// UDP roaming / link health state exposed to the status bar and UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoamingState {
    #[default]
    Connected,
    Roaming,
    Reconnecting,
    Disconnected,
    Unavailable,
}

impl RoamingState {
    #[inline]
    pub const fn message_key(self) -> MoshKey {
        match self {
            Self::Connected => MoshKey::RoamingConnected,
            Self::Roaming => MoshKey::RoamingRoaming,
            Self::Reconnecting => MoshKey::RoamingReconnecting,
            Self::Disconnected => MoshKey::RoamingDisconnected,
            Self::Unavailable => MoshKey::RoamingUnavailable,
        }
    }

    #[inline]
    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }
}

/// Configurable latency and roaming detection thresholds for [`PredictiveEchoEngine`].
#[allow(
    clippy::struct_field_names,
    reason = "explicit *_ms suffixes keep latency and timeout units unambiguous in config and serialization"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PredictionThresholds {
    /// Minimum RTT (or pending wait) in milliseconds before `adaptive` mode activates prediction.
    pub adaptive_enable_ms: u32,
    /// RTT (or pending wait) threshold in milliseconds above which speculative chars are underlined.
    pub underline_ms: u32,
    /// Silence window in milliseconds while input is unconfirmed before marking `Roaming`.
    pub roaming_timeout_ms: u64,
}

impl Default for PredictionThresholds {
    fn default() -> Self {
        Self {
            adaptive_enable_ms: 30,
            underline_ms: 80,
            roaming_timeout_ms: 3_500,
        }
    }
}

/// A single speculatively echoed character awaiting server confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PredictedChar {
    pub epoch: u64,
    pub ch: char,
    pub sent_at_ms: u64,
    pub style: PredictionDisplayStyle,
}

/// Read-only snapshot of predictive echo and roaming telemetry exposed to UI & status bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PredictionMetrics {
    pub mode: MoshPredictMode,
    pub roaming_state: RoamingState,
    pub rtt_ms: Option<u32>,
    pub confirmed_epochs: u64,
    pub mispredictions: u64,
    pub pending_predictions: usize,
    pub display_style: PredictionDisplayStyle,
    pub last_server_contact_ms: Option<u64>,
    pub total_predicted_chars: u64,
}

/// Deterministic, headless-testable local predictive echo and roaming telemetry engine.
#[derive(Clone, Debug)]
pub struct PredictiveEchoEngine {
    mode: MoshPredictMode,
    thresholds: PredictionThresholds,
    roaming_state: RoamingState,
    next_epoch: u64,
    confirmed_epochs: u64,
    mispredictions: u64,
    total_predicted_chars: u64,
    rtt_ms: Option<u32>,
    last_server_contact_ms: Option<u64>,
    pending: VecDeque<PredictedChar>,
    in_escape_seq: bool,
}

impl PredictiveEchoEngine {
    pub fn new(mode: MoshPredictMode, thresholds: PredictionThresholds) -> Self {
        Self {
            mode,
            thresholds,
            roaming_state: RoamingState::Connected,
            next_epoch: 1,
            confirmed_epochs: 0,
            mispredictions: 0,
            total_predicted_chars: 0,
            rtt_ms: None,
            last_server_contact_ms: None,
            pending: VecDeque::new(),
            in_escape_seq: false,
        }
    }

    pub fn mode(&self) -> MoshPredictMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: MoshPredictMode) {
        self.mode = mode;
        if mode == MoshPredictMode::Never {
            self.pending.clear();
        }
    }

    pub fn set_roaming_state(&mut self, state: RoamingState) {
        self.roaming_state = state;
    }

    /// Returns the currently unconfirmed speculative string buffer.
    pub fn pending_text(&self) -> String {
        self.pending.iter().map(|p| p.ch).collect()
    }

    /// Computes the active display styling for speculative characters at `now_ms`.
    pub fn current_display_style(&self, now_ms: u64) -> PredictionDisplayStyle {
        if self.mode == MoshPredictMode::Never {
            return PredictionDisplayStyle::Hidden;
        }
        if matches!(
            self.roaming_state,
            RoamingState::Roaming | RoamingState::Reconnecting
        ) {
            return PredictionDisplayStyle::Dimmed;
        }

        let oldest_wait_ms = self
            .pending
            .front()
            .map_or(0, |p| now_ms.saturating_sub(p.sent_at_ms));
        let effective_latency_ms = self
            .rtt_ms
            .map_or(oldest_wait_ms, |r| u64::from(r).max(oldest_wait_ms));

        match self.mode {
            MoshPredictMode::Never => PredictionDisplayStyle::Hidden,
            MoshPredictMode::Adaptive => {
                if effective_latency_ms >= u64::from(self.thresholds.underline_ms) {
                    PredictionDisplayStyle::Underlined
                } else if effective_latency_ms >= u64::from(self.thresholds.adaptive_enable_ms) {
                    PredictionDisplayStyle::Normal
                } else {
                    PredictionDisplayStyle::Hidden
                }
            }
            MoshPredictMode::Always | MoshPredictMode::Experimental => {
                if effective_latency_ms >= u64::from(self.thresholds.underline_ms) {
                    PredictionDisplayStyle::Underlined
                } else {
                    PredictionDisplayStyle::Normal
                }
            }
        }
    }

    /// Feeds outgoing user keystrokes into the speculative echo queue, returning newly predicted
    /// characters (if any).
    pub fn on_user_input(&mut self, bytes: &[u8], now_ms: u64) -> Vec<PredictedChar> {
        if self.mode == MoshPredictMode::Never || bytes.is_empty() {
            return Vec::new();
        }

        let mut added = Vec::new();
        let Ok(text) = std::str::from_utf8(bytes) else {
            // Non-UTF8 binary input resets speculative queue safely.
            self.pending.clear();
            return added;
        };

        for ch in text.chars() {
            if self.in_escape_seq {
                // End CSI/ESC sequence on final byte (`@`..=`~`).
                if ('@'..='~').contains(&ch) {
                    self.in_escape_seq = false;
                }
                continue;
            }

            match ch {
                '\x1b' => {
                    // Escape sequence (arrow keys, Alt-combos, etc.) clears speculative tail.
                    self.in_escape_seq = true;
                    self.pending.clear();
                }
                '\x08' | '\x7f' => {
                    // Backspace / DEL rolls back the most recent unconfirmed speculative char.
                    let _ = self.pending.pop_back();
                }
                '\r' | '\n' | '\x03' | '\x04' | '\t' => {
                    // Submit / interrupt / tab completion flushes speculative buffer safely.
                    self.pending.clear();
                }
                c if c.is_control() => {
                    self.pending.clear();
                }
                printable => {
                    let style = self.current_display_style(now_ms);
                    // In adaptive mode below threshold, still queue char for RTT sampling on
                    // confirmation, while marking its visual style `Hidden` until latency rises.
                    let entry = PredictedChar {
                        epoch: self.next_epoch,
                        ch: printable,
                        sent_at_ms: now_ms,
                        style,
                    };
                    self.next_epoch = self.next_epoch.wrapping_add(1);
                    self.total_predicted_chars = self.total_predicted_chars.saturating_add(1);
                    self.pending.push_back(entry);
                    if style != PredictionDisplayStyle::Hidden {
                        added.push(entry);
                    }
                }
            }
        }

        // Refresh styling of existing pending chars if latency/roaming changed.
        let latest_style = self.current_display_style(now_ms);
        for item in &mut self.pending {
            item.style = latest_style;
        }

        added
    }

    /// Feeds incoming server PTY bytes to confirm speculative characters, detect mispredictions,
    /// measure RTT, and parse Mosh roaming status banners.
    pub fn on_server_output(&mut self, bytes: &[u8], now_ms: u64) {
        if bytes.is_empty() {
            return;
        }

        let lossy = String::from_utf8_lossy(bytes);
        let saw_roaming_banner = self.inspect_mosh_telemetry(&lossy);

        if !saw_roaming_banner {
            self.last_server_contact_ms = Some(now_ms);
            if matches!(
                self.roaming_state,
                RoamingState::Roaming | RoamingState::Reconnecting
            ) {
                self.roaming_state = RoamingState::Connected;
            }
        }

        if self.pending.is_empty() || saw_roaming_banner {
            return;
        }

        // Strip simple ANSI CSI sequences before comparing echoed characters so terminal SGR
        // or cursor-positioning frames from mosh-client don't cause false mispredictions.
        let plain = strip_ansi_sequences(&lossy);
        for ch in plain.chars() {
            if self.pending.is_empty() {
                break;
            }
            if ch.is_control() {
                // Ignore CR/LF/BEL control framing between echoes.
                continue;
            }

            if self.pending.front().is_some_and(|front| front.ch == ch)
                && let Some(confirmed) = self.pending.pop_front()
            {
                self.confirmed_epochs = self.confirmed_epochs.saturating_add(1);
                let sample_ms = now_ms.saturating_sub(confirmed.sent_at_ms).min(60_000) as u32;
                self.update_rtt(sample_ms);
            } else {
                // Server output diverged from speculative prediction (e.g. password prompt or
                // shell autocomplete): roll back speculative tail cleanly.
                self.mispredictions = self.mispredictions.saturating_add(1);
                self.pending.clear();
                break;
            }
        }

        let updated_style = self.current_display_style(now_ms);
        for item in &mut self.pending {
            item.style = updated_style;
        }
    }

    /// Handles OS network online/offline transition events.
    pub fn on_network_change(&mut self, online: bool, now_ms: u64) {
        if !online {
            self.roaming_state = RoamingState::Roaming;
        } else if matches!(
            self.roaming_state,
            RoamingState::Roaming | RoamingState::Disconnected
        ) {
            self.roaming_state = RoamingState::Reconnecting;
        }
        let style = self.current_display_style(now_ms);
        for item in &mut self.pending {
            item.style = style;
        }
    }

    /// Handles OS sleep/hibernation wake notifications.
    pub fn on_system_wake(&mut self, now_ms: u64) {
        if self.roaming_state == RoamingState::Connected {
            self.roaming_state = RoamingState::Reconnecting;
        }
        let style = self.current_display_style(now_ms);
        for item in &mut self.pending {
            item.style = style;
        }
    }

    /// Periodic tick detecting silent UDP stalls when speculative characters remain unconfirmed.
    pub fn on_heartbeat_tick(&mut self, now_ms: u64) {
        if let Some(oldest) = self.pending.front() {
            let age = now_ms.saturating_sub(oldest.sent_at_ms);
            if age >= self.thresholds.roaming_timeout_ms
                && self.roaming_state == RoamingState::Connected
            {
                self.roaming_state = RoamingState::Roaming;
            }
        }
        let style = self.current_display_style(now_ms);
        for item in &mut self.pending {
            item.style = style;
        }
    }

    /// Returns a read-only telemetry snapshot at `now_ms`.
    pub fn snapshot(&self, now_ms: u64) -> PredictionMetrics {
        PredictionMetrics {
            mode: self.mode,
            roaming_state: self.roaming_state,
            rtt_ms: self.rtt_ms,
            confirmed_epochs: self.confirmed_epochs,
            mispredictions: self.mispredictions,
            pending_predictions: self.pending.len(),
            display_style: self.current_display_style(now_ms),
            last_server_contact_ms: self.last_server_contact_ms,
            total_predicted_chars: self.total_predicted_chars,
        }
    }

    fn update_rtt(&mut self, sample_ms: u32) {
        self.rtt_ms = Some(match self.rtt_ms {
            None => sample_ms,
            // Smooth EWMA (75% previous + 25% new sample)
            Some(prev) => (prev.saturating_mul(3).saturating_add(sample_ms)) / 4,
        });
    }

    fn inspect_mosh_telemetry(&mut self, text: &str) -> bool {
        let lower = text.to_ascii_lowercase();
        if lower.contains("mosh: nothing received from server")
            || lower.contains("mosh: last contact")
            || lower.contains("network is unreachable")
            || lower.contains("no route to host")
        {
            self.roaming_state = RoamingState::Roaming;
            return true;
        }
        if lower.contains("mosh: connection timed out") || lower.contains("mosh did not shut down")
        {
            self.roaming_state = RoamingState::Disconnected;
            return true;
        }
        false
    }
}

/// Strips standard ANSI CSI (`ESC [ ... final`) and OSC (`ESC ] ... BEL/ST`) sequences.
fn strip_ansi_sequences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    let _ = chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    let _ = chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            let _ = chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    let _ = chars.next();
                }
                None => {}
            }
            continue;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirms_predictions_measures_rtt_and_updates_epochs() {
        let mut engine =
            PredictiveEchoEngine::new(MoshPredictMode::Always, PredictionThresholds::default());

        let emitted = engine.on_user_input(b"ls", 1_000);
        assert_eq!(emitted.len(), 2);
        assert_eq!(engine.pending_text(), "ls");
        assert_eq!(emitted[0].style, PredictionDisplayStyle::Normal);

        // Server echoes back after 40ms
        engine.on_server_output(b"ls", 1_040);
        let snap = engine.snapshot(1_040);
        assert_eq!(snap.confirmed_epochs, 2);
        assert_eq!(snap.pending_predictions, 0);
        assert_eq!(snap.mispredictions, 0);
        assert_eq!(snap.rtt_ms, Some(40));
    }

    #[test]
    fn backspace_rolls_back_last_speculative_character() {
        let mut engine =
            PredictiveEchoEngine::new(MoshPredictMode::Always, PredictionThresholds::default());

        engine.on_user_input(b"abc", 100);
        assert_eq!(engine.pending_text(), "abc");

        engine.on_user_input(b"\x7f", 110);
        assert_eq!(engine.pending_text(), "ab");

        engine.on_user_input(b"d", 120);
        assert_eq!(engine.pending_text(), "abd");

        engine.on_server_output(b"abd", 160);
        let snap = engine.snapshot(160);
        assert_eq!(snap.confirmed_epochs, 3);
        assert_eq!(snap.pending_predictions, 0);
        assert_eq!(snap.mispredictions, 0);
    }

    #[test]
    fn misprediction_triggers_clean_rollback_and_counts_metric() {
        let mut engine =
            PredictiveEchoEngine::new(MoshPredictMode::Always, PredictionThresholds::default());

        engine.on_user_input(b"secret", 1_000);
        assert_eq!(engine.pending_text(), "secret");

        // Server echoes asterisks instead of plaintext (e.g. password prompt)
        engine.on_server_output(b"*", 1_050);
        let snap = engine.snapshot(1_050);
        assert_eq!(snap.mispredictions, 1);
        assert_eq!(snap.pending_predictions, 0);
        assert_eq!(engine.pending_text(), "");
    }

    #[test]
    fn adaptive_mode_activates_and_underlines_above_latency_thresholds() {
        let thresholds = PredictionThresholds {
            adaptive_enable_ms: 30,
            underline_ms: 80,
            roaming_timeout_ms: 3_000,
        };
        let mut engine = PredictiveEchoEngine::new(MoshPredictMode::Adaptive, thresholds);

        // Low latency (10ms): stays hidden
        let low_emit = engine.on_user_input(b"a", 1_000);
        assert_eq!(low_emit, Vec::new());
        engine.on_server_output(b"a", 1_010);
        assert_eq!(
            engine.current_display_style(1_010),
            PredictionDisplayStyle::Hidden
        );

        // High latency (140ms): EWMA rises above underline threshold
        for step in 0..4u64 {
            let t = 2_000 + step * 200;
            engine.on_user_input(b"x", t);
            engine.on_server_output(b"x", t + 140);
        }
        assert!(engine.snapshot(3_000).rtt_ms.unwrap() >= 80);
        assert_eq!(
            engine.current_display_style(3_000),
            PredictionDisplayStyle::Underlined
        );
        let high_emit = engine.on_user_input(b"y", 3_010);
        assert_eq!(high_emit.len(), 1);
        assert_eq!(high_emit[0].style, PredictionDisplayStyle::Underlined);
    }

    #[test]
    fn never_mode_disables_all_predictions() {
        let mut engine =
            PredictiveEchoEngine::new(MoshPredictMode::Never, PredictionThresholds::default());
        let emitted = engine.on_user_input(b"hello", 100);
        assert_eq!(emitted, Vec::new());
        assert_eq!(engine.snapshot(100).pending_predictions, 0);
        assert_eq!(
            engine.current_display_style(100),
            PredictionDisplayStyle::Hidden
        );
    }

    #[test]
    fn roaming_banners_and_heartbeat_stall_transition_and_recover() {
        let thresholds = PredictionThresholds {
            adaptive_enable_ms: 30,
            underline_ms: 80,
            roaming_timeout_ms: 2_000,
        };
        let mut engine = PredictiveEchoEngine::new(MoshPredictMode::Always, thresholds);

        engine.on_user_input(b"k", 1_000);
        engine.on_heartbeat_tick(3_500);
        assert_eq!(engine.snapshot(3_500).roaming_state, RoamingState::Roaming);
        assert_eq!(
            engine.current_display_style(3_500),
            PredictionDisplayStyle::Dimmed
        );

        // Server echoes after network returns -> Connected
        engine.on_server_output(b"\x1b[32mk\x1b[0m", 3_600);
        let snap = engine.snapshot(3_600);
        assert_eq!(snap.roaming_state, RoamingState::Connected);
        assert_eq!(snap.confirmed_epochs, 1);

        // Explicit Mosh banner triggers Roaming
        engine.on_server_output(
            b"mosh: Nothing received from server on UDP port 60001 (5 s without contact).",
            5_000,
        );
        assert_eq!(engine.snapshot(5_000).roaming_state, RoamingState::Roaming);
    }

    #[test]
    fn handles_multibyte_utf8_predictions_and_network_wake_transitions() {
        let mut engine =
            PredictiveEchoEngine::new(MoshPredictMode::Always, PredictionThresholds::default());

        let emitted = engine.on_user_input("你好!".as_bytes(), 100);
        assert_eq!(emitted.len(), 3);
        assert_eq!(engine.pending_text(), "你好!");

        // Backspace removes single Unicode scalar (`!`)
        engine.on_user_input(b"\x08", 110);
        assert_eq!(engine.pending_text(), "你好");

        engine.on_server_output("你好".as_bytes(), 150);
        let snap = engine.snapshot(150);
        assert_eq!(snap.confirmed_epochs, 2);
        assert_eq!(snap.pending_predictions, 0);

        engine.on_network_change(false, 200);
        assert_eq!(engine.snapshot(200).roaming_state, RoamingState::Roaming);
        engine.on_network_change(true, 250);
        assert_eq!(
            engine.snapshot(250).roaming_state,
            RoamingState::Reconnecting
        );
        engine.on_server_output(b" ", 260);
        assert_eq!(engine.snapshot(260).roaming_state, RoamingState::Connected);
        engine.on_system_wake(300);
        assert_eq!(
            engine.snapshot(300).roaming_state,
            RoamingState::Reconnecting
        );
    }
}
