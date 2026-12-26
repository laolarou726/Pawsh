//! Analytic damped harmonic oscillator spring presets and GPUI 0.3 `SpringConfig` bridge.

use crate::easing::EasingCurve;
use gpui_kit::{SpringConfig, SpringState};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use std::time::Duration;

/// Maximum per-step delta time (seconds) fed to analytic spring integration so sleep/lag spikes
/// cannot jump excessively in one step.
pub const MAX_SPRING_DT_SECS: f32 = 0.1;

/// Physical parameters of a damped harmonic oscillator compatible with [`gpui_kit::SpringConfig`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringSpec {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
}

impl SpringSpec {
    /// Creates a spring specification from raw `(stiffness, damping, mass)`.
    #[inline]
    pub const fn new(stiffness: f32, damping: f32, mass: f32) -> Self {
        Self {
            stiffness,
            damping,
            mass,
        }
    }

    /// Constructs a perceptual spring from approximate `response_secs` (duration feel) and
    /// `bounce` (`0.0` = critically damped, `> 0.0` = bouncier, `< 0.0` = overdamped).
    #[inline]
    pub fn from_response(response_secs: f32, bounce: f32) -> Self {
        let response = response_secs.clamp(0.05, 4.0);
        let bounce = bounce.clamp(-0.6, 0.5);
        let omega = TAU / response;
        let stiffness = omega * omega;
        let zeta = (1.0 - bounce).clamp(0.2, 2.0);
        let damping = 2.0 * zeta * omega;
        Self {
            stiffness,
            damping,
            mass: 1.0,
        }
    }

    /// Returns a sanitized copy with guaranteed finite positive `stiffness`/`mass` and
    /// non-negative `damping`.
    #[inline]
    pub fn sanitized(self) -> Self {
        let stiffness = if self.stiffness.is_finite() && self.stiffness > 1.0 {
            self.stiffness
        } else {
            340.0
        };
        let mass = if self.mass.is_finite() && self.mass > 0.01 {
            self.mass
        } else {
            1.0
        };
        let damping = if self.damping.is_finite() && self.damping >= 0.0 {
            self.damping
        } else {
            32.0
        };
        Self {
            stiffness,
            damping,
            mass,
        }
    }

    /// Converts this specification into a GPUI 0.3 [`SpringConfig`].
    #[inline]
    pub const fn to_gpui(self) -> SpringConfig {
        SpringConfig::new(self.stiffness, self.damping, self.mass)
    }

    /// Advances `state` analytically toward `target` over `dt_secs` (clamped to [`MAX_SPRING_DT_SECS`]).
    #[inline]
    pub fn step(self, state: SpringState, target: f32, dt_secs: f32) -> SpringState {
        let dt = dt_secs.clamp(0.0, MAX_SPRING_DT_SECS);
        if dt <= 0.0 {
            return state;
        }
        self.sanitized().to_gpui().step(state, target, dt)
    }

    /// Returns `true` when both position and velocity are within settling tolerance `epsilon`.
    #[inline]
    pub fn is_settled(self, state: SpringState, target: f32, epsilon: f32) -> bool {
        self.sanitized()
            .to_gpui()
            .is_settled(state, target, epsilon)
    }

    /// Conservative upper bound on the time until this spring remains within `epsilon` of `target`.
    #[inline]
    pub fn settle_time(self, state: SpringState, target: f32, epsilon: f32) -> Duration {
        self.sanitized()
            .to_gpui()
            .settle_time(state, target, epsilon)
    }
}

impl From<SpringSpec> for SpringConfig {
    #[inline]
    fn from(spec: SpringSpec) -> Self {
        spec.sanitized().to_gpui()
    }
}

impl From<SpringConfig> for SpringSpec {
    #[inline]
    fn from(cfg: SpringConfig) -> Self {
        Self {
            stiffness: cfg.stiffness,
            damping: cfg.damping,
            mass: cfg.mass,
        }
    }
}

/// Semantic spring physics presets tuned for desktop UI controls, pages, and overlays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpringPreset {
    /// Crisp, zero-wobble spring for toggles, segmented pills, step dots, and button detents.
    Snappy,
    /// Critically damped smooth spring for page slides, drawers, cards, and tabs.
    #[default]
    Smooth,
    /// Softer spring for modals, floating panels, and OOBE hero sections.
    Gentle,
    /// Subtle celebratory overshoot (~4%) for checkmarks and completion feedback.
    Bouncy,
}

impl SpringPreset {
    /// All built-in spring presets in canonical order.
    pub const ALL: [Self; 4] = [Self::Snappy, Self::Smooth, Self::Gentle, Self::Bouncy];

    /// Physical `(stiffness, damping, mass)` parameters for this preset.
    #[inline]
    pub const fn spec(self) -> SpringSpec {
        match self {
            Self::Snappy => SpringSpec::new(520.0, 36.0, 1.0),
            Self::Smooth => SpringSpec::new(340.0, 32.0, 1.0),
            Self::Gentle => SpringSpec::new(240.0, 28.0, 1.0),
            Self::Bouncy => SpringSpec::new(380.0, 24.0, 1.0),
        }
    }

    /// Direct GPUI 0.3 [`SpringConfig`] for this preset.
    #[inline]
    pub const fn to_gpui(self) -> SpringConfig {
        self.spec().to_gpui()
    }

    /// Lightweight eased duration used when `springs_enabled == false` (e.g. Low-End PC mode).
    #[inline]
    pub const fn fallback_duration(self) -> Duration {
        match self {
            Self::Snappy => Duration::from_millis(130),
            Self::Smooth | Self::Bouncy => Duration::from_millis(200),
            Self::Gentle => Duration::from_millis(240),
        }
    }

    /// Lightweight eased duration in seconds (avoids `Duration` <-> `f64` round-trips in hot loops).
    #[inline]
    pub(crate) const fn fallback_duration_secs(self) -> f32 {
        match self {
            Self::Snappy => 0.130,
            Self::Smooth | Self::Bouncy => 0.200,
            Self::Gentle => 0.240,
        }
    }

    /// Fast analytic spring step for pre-validated constant presets (skips redundant `sanitized()`).
    #[inline]
    pub(crate) fn step_preset(self, state: SpringState, target: f32, dt_secs: f32) -> SpringState {
        let dt = dt_secs.clamp(0.0, MAX_SPRING_DT_SECS);
        if dt <= 0.0 {
            return state;
        }
        self.to_gpui().step(state, target, dt)
    }

    /// Fast settling check for pre-validated constant presets (skips redundant `sanitized()`).
    #[inline]
    pub(crate) fn is_settled_preset(self, state: SpringState, target: f32, epsilon: f32) -> bool {
        self.to_gpui().is_settled(state, target, epsilon)
    }

    /// Lightweight analytic easing curve used when `springs_enabled == false`.
    #[inline]
    pub const fn fallback_easing(self) -> EasingCurve {
        match self {
            Self::Snappy => EasingCurve::EaseOutQuart,
            Self::Smooth => EasingCurve::EaseOutCubic,
            Self::Gentle => EasingCurve::EaseOutQuint,
            Self::Bouncy => EasingCurve::EaseOutBackSubtle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_presets_settle_cleanly_within_budget() {
        let initial = SpringState {
            position: 0.0,
            velocity: 0.0,
        };
        for preset in SpringPreset::ALL {
            let spec = preset.spec();
            let settle = spec.settle_time(initial, 1.0, 0.005);
            assert!(
                settle > Duration::from_millis(80) && settle < Duration::from_millis(900),
                "{preset:?} settle_time = {settle:?}"
            );
            let mut st = initial;
            for _ in 0..80 {
                st = spec.step(st, 1.0, 1.0 / 60.0);
            }
            assert!(
                spec.is_settled(st, 1.0, 0.01),
                "{preset:?} did not settle: {st:?}"
            );
        }
    }

    #[test]
    fn spring_from_response_produces_valid_gpui_config() {
        let crit = SpringSpec::from_response(0.25, 0.0);
        let (_, zeta) = crit.to_gpui().canonical();
        assert!((zeta - 1.0).abs() < 1e-3);

        let bouncy = SpringSpec::from_response(0.30, 0.30);
        let (_, zeta_b) = bouncy.to_gpui().canonical();
        assert!(zeta_b < 0.8);
    }
}
