//! Zero-cost motion policy abstraction shared between Core and `pawsh.motion`.
//!
//! When `pawsh.motion` is disabled, Core uses [`MotionPolicy::instant()`], snapping drawers,
//! tabs, and modals instantaneously with zero animation-frame requests and a low-power
//! `530ms` binary cursor blink instead of 30fps sine breathing.

use gpui::{Animation, AnimationExt, AnyElement, ElementId, IntoElement, Styled, Window, px};
use std::time::{Duration, Instant};

#[inline]
fn linear_step(t: f32) -> f32 {
    if t >= 1.0 { 1.0 } else { t.clamp(0.0, 1.0) }
}

/// Binary 530ms on / 530ms off blink curve used when `pawsh.motion` is disabled.
#[inline]
fn binary_cursor_blink(phase_secs: f32) -> f32 {
    const HALF_PERIOD_SECS: f32 = 0.53;
    let slot = (phase_secs.max(0.0) / HALF_PERIOD_SECS).floor() as u64;
    if slot.is_multiple_of(2) { 1.0 } else { 0.0 }
}

/// Active motion configuration supplied either by Core's instant fallback or by `pawsh.motion`.
#[derive(Clone, Copy, Debug)]
pub struct MotionPolicy {
    pub enabled: bool,
    pub fast_duration: Duration,
    pub popover_duration: Duration,
    pub modal_duration: Duration,
    pub panel_duration: Duration,
    pub smooth_cursor_breathing: bool,
    pub cursor_tick_interval: Duration,
    pub panel_easing: fn(f32) -> f32,
    pub modal_easing: fn(f32) -> f32,
    pub cursor_curve: fn(f32) -> f32,
}

impl Default for MotionPolicy {
    fn default() -> Self {
        Self::instant()
    }
}

impl MotionPolicy {
    /// Zero-cost Core fallback when `pawsh.motion` is disabled (0ms transitions, 530ms binary blink).
    pub const fn instant() -> Self {
        Self {
            enabled: false,
            fast_duration: Duration::ZERO,
            popover_duration: Duration::ZERO,
            modal_duration: Duration::ZERO,
            panel_duration: Duration::ZERO,
            smooth_cursor_breathing: false,
            cursor_tick_interval: Duration::from_millis(530),
            panel_easing: linear_step,
            modal_easing: linear_step,
            cursor_curve: binary_cursor_blink,
        }
    }

    /// Evaluates cursor opacity in `0.0..=1.0` for `phase_secs` elapsed since the last keypress.
    #[inline]
    pub fn cursor_opacity_at(&self, phase_secs: f32, reduce_motion: bool) -> f32 {
        if reduce_motion {
            return 1.0;
        }
        (self.cursor_curve)(phase_secs)
    }

    /// Wraps a centered modal card in an enter transition when motion is enabled, or returns it directly.
    pub fn wrap_modal_enter<E: Styled + IntoElement + 'static>(
        &self,
        id: impl Into<ElementId>,
        reduce_motion: bool,
        element: E,
    ) -> AnyElement {
        if !self.enabled || reduce_motion || self.modal_duration.is_zero() {
            return element.into_any_element();
        }
        let easing = self.modal_easing;
        element
            .with_animation(
                id,
                Animation::new(self.modal_duration).with_easing(easing),
                |el, t| {
                    let offset_y = (1.0 - t) * 10.0;
                    el.opacity(t.clamp(0.0, 1.0)).mt(px(offset_y))
                },
            )
            .into_any_element()
    }

    /// Wraps a floating popover in an enter transition when motion is enabled.
    pub fn wrap_popover_enter<E: Styled + IntoElement + 'static>(
        &self,
        id: impl Into<ElementId>,
        reduce_motion: bool,
        element: E,
    ) -> AnyElement {
        if !self.enabled || reduce_motion || self.popover_duration.is_zero() {
            return element.into_any_element();
        }
        let easing = self.panel_easing;
        element
            .with_animation(
                id,
                Animation::new(self.popover_duration).with_easing(easing),
                |el, t| {
                    let offset_y = (1.0 - t) * 6.0;
                    el.opacity(t.clamp(0.0, 1.0)).mb(px(-offset_y))
                },
            )
            .into_any_element()
    }

    /// Wraps a newly added tab or panel body in a subtle fade-in when motion is enabled.
    pub fn wrap_fade_in<E: Styled + IntoElement + 'static>(
        &self,
        id: impl Into<ElementId>,
        duration: Duration,
        reduce_motion: bool,
        element: E,
    ) -> AnyElement {
        if !self.enabled || reduce_motion || duration.is_zero() {
            return element.into_any_element();
        }
        let easing = self.panel_easing;
        element
            .with_animation(
                id,
                Animation::new(duration).with_easing(easing),
                |el, t| el.opacity(t.clamp(0.0, 1.0)),
            )
            .into_any_element()
    }
}

/// Stateful open/close presence tracker for docked panels (sidebar, settings slide-over).
///
/// Automatically snaps instantaneously with zero animation frames when `MotionPolicy::instant()`
/// or OS `reduce_motion` is active.
#[derive(Clone, Debug)]
pub struct AnimatedPresence {
    target_open: bool,
    progress: f32,
    start_value: f32,
    started_at: Option<Instant>,
    duration: Duration,
    easing: fn(f32) -> f32,
}

impl AnimatedPresence {
    pub fn new(initially_open: bool, policy: &MotionPolicy) -> Self {
        let value = if initially_open { 1.0 } else { 0.0 };
        Self {
            target_open: initially_open,
            progress: value,
            start_value: value,
            started_at: None,
            duration: policy.panel_duration,
            easing: policy.panel_easing,
        }
    }

    pub fn sync_policy(&mut self, policy: &MotionPolicy) {
        self.duration = policy.panel_duration;
        self.easing = policy.panel_easing;
        if !policy.enabled || self.duration.is_zero() {
            self.set_immediate(self.target_open);
        }
    }

    pub fn set_open(&mut self, open: bool) {
        if self.target_open == open {
            return;
        }
        if self.duration.is_zero() {
            self.set_immediate(open);
            return;
        }
        self.advance_to_now();
        self.target_open = open;
        self.start_value = self.progress;
        self.started_at = Some(Instant::now());
    }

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
        if self.duration.is_zero() {
            self.set_immediate(self.target_open);
            return;
        }
        let elapsed = started.elapsed().as_secs_f32();
        let total = self.duration.as_secs_f32().max(0.001);
        let raw_t = (elapsed / total).clamp(0.0, 1.0);
        let eased = (self.easing)(raw_t);
        let target = if self.target_open { 1.0 } else { 0.0 };
        self.progress = self.start_value + (target - self.start_value) * eased;
        if raw_t >= 1.0 {
            self.progress = target;
            self.started_at = None;
        }
    }

    pub fn tick(&mut self, window: &Window, policy: &MotionPolicy, reduce_motion: bool) -> f32 {
        self.sync_policy(policy);
        if !policy.enabled || reduce_motion || self.duration.is_zero() {
            self.set_immediate(self.target_open);
            return self.progress;
        }
        self.advance_to_now();
        if self.started_at.is_some() {
            window.request_animation_frame();
        }
        self.progress
    }

    #[inline]
    pub fn value(&self) -> f32 {
        self.progress
    }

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

    #[inline]
    pub fn lerp(&self, closed: f32, open: f32) -> f32 {
        closed + (open - closed) * self.progress
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instant_motion_policy_snaps_immediately_with_zero_animation() {
        let policy = MotionPolicy::instant();
        assert!(!policy.enabled);
        assert_eq!(policy.cursor_opacity_at(0.0, false), 1.0);
        assert_eq!(policy.cursor_opacity_at(0.60, false), 0.0);
        assert_eq!(policy.cursor_opacity_at(0.60, true), 1.0);

        let mut presence = AnimatedPresence::new(false, &policy);
        assert!(!presence.is_visible());
        presence.set_open(true);
        assert!(presence.is_visible());
        assert!(!presence.is_animating());
        assert_eq!(presence.value(), 1.0);
    }
}
