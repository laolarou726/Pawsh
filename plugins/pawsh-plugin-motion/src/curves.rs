//! Smooth GPU-frame-paced easing curves, breathing cursor math, and GPUI 0.3
//! transition helpers provided by `pawsh.motion`.

use gpui::{Animation, AnimationExt, ElementId, IntoElement, Styled, px};
use std::f32::consts::TAU;
use std::time::Duration;

/// Snappy micro-interaction duration (`120ms`).
pub const DURATION_FAST: Duration = Duration::from_millis(120);
/// Smooth popover reveal duration (`140ms`).
pub const DURATION_POPOVER: Duration = Duration::from_millis(140);
/// Centered modal reveal duration (`170ms`).
pub const DURATION_MODAL: Duration = Duration::from_millis(170);
/// Docked sidebar / settings drawer glide duration (`200ms`).
pub const DURATION_PANEL: Duration = Duration::from_millis(200);
/// ~30fps tick interval for smooth sine-breathing cursor animation.
pub const CURSOR_BREATHING_TICK: Duration = Duration::from_millis(33);
/// Low-power binary cursor blink interval when smooth breathing is disabled.
pub const CURSOR_BINARY_TICK: Duration = Duration::from_millis(530);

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
    let wave = f32::midpoint(1.0, theta.cos());
    // Slight hold near full opacity for crisp readability.
    let shaped = wave.powf(0.85);
    0.20 + 0.80 * shaped
}

/// Binary 530ms on / 530ms off cursor blink fallback when smooth breathing is turned off.
#[inline]
pub fn binary_cursor_blink(phase_secs: f32) -> f32 {
    const HALF_PERIOD_SECS: f32 = 0.53;
    let slot = (phase_secs.max(0.0) / HALF_PERIOD_SECS).floor() as u64;
    if slot.is_multiple_of(2) { 1.0 } else { 0.0 }
}

/// Smooth fade + gentle upward settle animation for centered modals.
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

/// Crisp fade + subtle upward glide animation for floating status-bar popovers.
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

/// Smooth appearance animation when a new tab pill enters the tab strip.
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

/// Generic smooth opacity fade-in helper.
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
