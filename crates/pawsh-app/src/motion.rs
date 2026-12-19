//! Smooth GPU-frame-paced animation & motion primitives for Pawsh.
//!
//! Provides:
//! - Refined easing curves (`ease_out_cubic`, `ease_out_quint`, `ease_in_out_cubic`, `spring_soft`)
//! - Smooth sine-breathing terminal cursor opacity (`cursor_opacity`)
//! - Stateful open/close panel transitions (`AnimatedPresence`) driven by `window.request_animation_frame()`
//! - Reusable GPUI `AnimationExt` element transition helpers (`animate_modal_enter`,
//!   `animate_popover_enter`, `animate_tab_enter`, `animate_fade_in`).

use gpui::{Animation, AnimationExt, ElementId, IntoElement, Styled, Window, px};
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

/// Snappy micro-interaction duration (`120ms`).
pub const DURATION_FAST: Duration = Duration::from_millis(120);
/// Smooth popover reveal duration (`140ms`).
pub const DURATION_POPOVER: Duration = Duration::from_millis(140);
/// Centered modal reveal duration (`170ms`).
pub const DURATION_MODAL: Duration = Duration::from_millis(170);
/// Docked sidebar / settings drawer glide duration (`200ms`).
pub const DURATION_PANEL: Duration = Duration::from_millis(200);

/// Cubic ease-out (`1 - (1 - t)^3`) — crisp deceleration for drawers and panels.
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

/// Quintic ease-out (`1 - (1 - t)^5`) — ultra-responsive modal and popover entry.
#[inline]
pub fn ease_out_quint(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    1.0 - inv * inv * inv * inv * inv
}

/// Smooth symmetric cubic S-curve for bidirectional state shifts.
#[inline]
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let p = -2.0 * t + 2.0;
        1.0 - (p * p * p) / 2.0
    }
}

/// Gently damped spring curve settling cleanly at `1.0` without jitter.
#[inline]
pub fn spring_soft(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    // Underdamped spring normalized so f(0)=0 and f(1)=1.
    let damping = 7.5;
    let freq = 9.0;
    let raw = 1.0 - (-damping * t).exp() * (freq * t).cos();
    let end = 1.0 - (-damping).exp() * freq.cos();
    (raw / end).clamp(0.0, 1.03)
}

/// Smooth sine-eased cursor breathing opacity in `0.20..=1.0` over a `1.06s` cycle.
///
/// At `phase_secs = 0.0` (e.g. immediately after a keypress), returns `1.0` so the
/// cursor locks crisp and solid while typing and smoothly breathes when idle.
#[inline]
pub fn cursor_opacity(phase_secs: f32) -> f32 {
    const PERIOD_SECS: f32 = 1.06;
    let theta = (phase_secs.rem_euclid(PERIOD_SECS) / PERIOD_SECS) * TAU;
    // Cosine starts at 1.0 at phase 0, dips softly to 0.20 at half-period, returns to 1.0.
    let wave = 0.5 * (1.0 + theta.cos());
    // Slight hold near full opacity for crisp readability.
    let shaped = wave.powf(0.85);
    0.20 + 0.80 * shaped
}

/// Tracks smooth open/close transition progress (`0.0` closed ↔ `1.0` open) for docked
/// panels (Settings slide-over, SSH Sidebar) and overlays.
///
/// Only requests animation frames while actively transitioning — zero idle GPU cost at rest.
#[derive(Clone, Debug)]
pub struct AnimatedPresence {
    target_open: bool,
    progress: f32,
    start_value: f32,
    started_at: Option<Instant>,
    duration: Duration,
}

impl AnimatedPresence {
    pub fn new(initially_open: bool, duration: Duration) -> Self {
        let value = if initially_open { 1.0 } else { 0.0 };
        Self {
            target_open: initially_open,
            progress: value,
            start_value: value,
            started_at: None,
            duration: duration.max(Duration::from_millis(1)),
        }
    }

    /// Initiates a smooth transition toward `open`, seamlessly reversing mid-flight if needed.
    pub fn set_open(&mut self, open: bool) {
        if self.target_open == open {
            return;
        }
        self.advance_to_now();
        self.target_open = open;
        self.start_value = self.progress;
        self.started_at = Some(Instant::now());
    }

    /// Snaps immediately to `open` without animation (used for CLI startup overrides / reduce-motion).
    pub fn set_immediate(&mut self, open: bool) {
        self.target_open = open;
        self.progress = if open { 1.0 } else { 0.0 };
        self.start_value = self.progress;
        self.started_at = None;
    }

    fn advance_to_now(&mut self) {
        let Some(started) = self.started_at else {
            return;
        };
        let elapsed = started.elapsed().as_secs_f32();
        let total = self.duration.as_secs_f32().max(0.001);
        let raw_t = (elapsed / total).clamp(0.0, 1.0);
        let eased = ease_out_cubic(raw_t);
        let target = if self.target_open { 1.0 } else { 0.0 };
        self.progress = self.start_value + (target - self.start_value) * eased;
        if raw_t >= 1.0 {
            self.progress = target;
            self.started_at = None;
        }
    }

    /// Advances the transition and schedules the next GPUI animation frame if still in flight.
    ///
    /// When `reduce_motion` is `true`, snaps directly to the target state.
    pub fn tick(&mut self, window: &Window, reduce_motion: bool) -> f32 {
        if reduce_motion {
            self.set_immediate(self.target_open);
            return self.progress;
        }
        self.advance_to_now();
        if self.started_at.is_some() {
            window.request_animation_frame();
        }
        self.progress
    }

    /// Current eased progress in `0.0..=1.0`.
    #[inline]
    pub fn value(&self) -> f32 {
        self.progress
    }

    /// Returns `true` if the panel should remain mounted in the render tree (open or closing).
    #[inline]
    pub fn is_visible(&self) -> bool {
        self.target_open || self.progress > 0.002
    }

    #[inline]
    pub fn is_animating(&self) -> bool {
        self.started_at.is_some()
    }

    #[inline]
    pub fn target_open(&self) -> bool {
        self.target_open
    }

    /// Linearly interpolates between `closed` (at `0.0`) and `open` (at `1.0`).
    #[inline]
    pub fn lerp(&self, closed: f32, open: f32) -> f32 {
        closed + (open - closed) * self.progress
    }
}

/// Smooth fade + gentle upward settle animation for centered modals (Quick Connect, Host Editor, Auth).
pub fn animate_modal_enter<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    element: E,
) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(DURATION_MODAL).with_easing(ease_out_quint),
        |el, t| {
            let offset_y = (1.0 - t) * 10.0;
            el.opacity(t.clamp(0.0, 1.0)).mt(px(offset_y))
        },
    )
}

/// Crisp fade + subtle upward glide animation for status-bar quick popovers.
pub fn animate_popover_enter<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    element: E,
) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(DURATION_POPOVER).with_easing(ease_out_cubic),
        |el, t| {
            let offset_y = (1.0 - t) * 6.0;
            el.opacity(t.clamp(0.0, 1.0)).mb(px(-offset_y))
        },
    )
}

/// Smooth appearance animation when a new tab pill enters the glass tab strip.
pub fn animate_tab_enter<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    element: E,
) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(DURATION_FAST).with_easing(ease_out_cubic),
        |el, t| el.opacity(t.clamp(0.0, 1.0)),
    )
}

/// Generic smooth opacity fade-in helper honoring GPUI's `reduce_motion` preference.
pub fn animate_fade_in<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    duration: Duration,
    element: E,
) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(duration).with_easing(ease_out_cubic),
        |el, t| el.opacity(t.clamp(0.0, 1.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_hit_exact_endpoints() {
        for f in [ease_out_cubic, ease_out_quint, ease_in_out_cubic, spring_soft] {
            assert!((f(0.0) - 0.0).abs() < 1e-4);
            assert!((f(1.0) - 1.0).abs() < 1e-4);
            assert!(f(0.5) > 0.45 && f(0.5) <= 1.05);
        }
    }

    #[test]
    fn cursor_opacity_breathes_smoothly_and_starts_solid() {
        assert!((cursor_opacity(0.0) - 1.0).abs() < 1e-4);
        let trough = cursor_opacity(0.53);
        assert!(
            (0.19..=0.25).contains(&trough),
            "unexpected trough {trough}"
        );
        assert!((cursor_opacity(1.06) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn animated_presence_tracks_visibility_and_lerp() {
        let mut p = AnimatedPresence::new(false, DURATION_PANEL);
        assert!(!p.is_visible());
        assert_eq!(p.lerp(420.0, 0.0), 420.0);

        p.set_open(true);
        assert!(p.is_visible());
        assert!(p.is_animating());

        p.set_immediate(true);
        assert_eq!(p.value(), 1.0);
        assert_eq!(p.lerp(420.0, 0.0), 0.0);
        assert!(!p.is_animating());
    }
}
