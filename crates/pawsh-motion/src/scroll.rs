//! Policy-aware, velocity-preserving smooth scrolling physics and zero-wrapper GPUI 0.3
//! `SmoothScrollElement` / `SmoothScrollExt`.
//!
//! Discrete mouse-wheel steps (`ScrollDelta::Lines`) compound smoothly through a critically
//! damped harmonic spring (or lightweight exponential ease-out when `springs_enabled == false`),
//! reversing immediately on direction flips. Precise trackpad/touch deltas (`ScrollDelta::Pixels`
//! / `ScrollSource::Touch`) pass through 1:1 with zero added lag. Under `LowEnd` / `Minimal` /
//! `Off` / OS `reduce_motion`, scrolling snaps immediately with zero animation frames.

use crate::elements::schedule_frame_wake;
use crate::policy::MotionPolicy;
use crate::spring::{MAX_SPRING_DT_SECS, SpringSpec};
use gpui_kit::{
    AnyElement, App, Bounds, DispatchPhase, Div, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels, Point, ScrollEvent,
    ScrollHandle, ScrollSource, SharedString, SpringState, Stateful, StatefulInteractiveElement,
    StyleRefinement, Styled, Task, Window, px,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

/// Default position settling epsilon (logical pixels) for smooth UI scrolling.
pub const SMOOTH_SCROLL_POS_EPSILON_PX: f32 = 0.25;
/// Default velocity settling epsilon (logical pixels/sec) for smooth UI scrolling.
pub const SMOOTH_SCROLL_VEL_EPSILON_PX: f32 = 2.0;

const EXTERNAL_SYNC_EPSILON_PX: f32 = 0.02;
const WHEEL_DELTA_EPSILON_PX: f32 = 1e-4;

/// 1D velocity-preserving smooth scroll axis reusable for both pixel-space UI containers
/// and line-space terminal scrollback.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SmoothScrollAxis {
    pub current: f32,
    pub target: f32,
    pub velocity: f32,
    pub animating: bool,
}

impl SmoothScrollAxis {
    /// Creates a settled axis positioned at `initial`.
    #[inline]
    #[must_use]
    pub const fn new(initial: f32) -> Self {
        Self {
            current: initial,
            target: initial,
            velocity: 0.0,
            animating: false,
        }
    }

    /// Immediately snaps `current` and `target` to `value`, clearing velocity and animation state.
    #[inline]
    pub fn snap(&mut self, value: f32) {
        self.current = value;
        self.target = value;
        self.velocity = 0.0;
        self.animating = false;
    }

    /// Clamps `current` and `target` to `[min, max]`, zeroing wall-directed velocity and
    /// marking settled when already within tolerance.
    pub fn clamp_range(&mut self, min: f32, max: f32, pos_epsilon: f32, vel_epsilon: f32) {
        let lo = min.min(max);
        let hi = min.max(max);

        if self.target < lo {
            self.target = lo;
        } else if self.target > hi {
            self.target = hi;
        }

        if self.current <= lo {
            self.current = lo;
            if self.velocity < 0.0 {
                self.velocity = 0.0;
            }
        } else if self.current >= hi {
            self.current = hi;
            if self.velocity > 0.0 {
                self.velocity = 0.0;
            }
        }

        if (self.target - self.current).abs() <= pos_epsilon && self.velocity.abs() <= vel_epsilon {
            self.current = self.target;
            self.velocity = 0.0;
            self.animating = false;
        }
    }

    /// Shifts both `current` and `target` by `delta` and clamps to `[min, max]` without
    /// disturbing in-flight `velocity` or `animating` state (e.g. PTY scrollback growth).
    pub fn shift(&mut self, delta: f32, min: f32, max: f32) {
        if !delta.is_finite() {
            return;
        }
        let lo = min.min(max);
        let hi = min.max(max);
        self.current = (self.current + delta).clamp(lo, hi);
        self.target = (self.target + delta).clamp(lo, hi);
    }

    /// Applies a discrete wheel delta, compounding same-direction notches and instantly
    /// rebasing on direction reversals so scrolling feels crisp and responsive.
    ///
    /// Returns `true` if `target` moved or the axis is actively animating.
    pub fn add_wheel_delta(
        &mut self,
        delta: f32,
        min: f32,
        max: f32,
        pos_epsilon: f32,
        vel_epsilon: f32,
    ) -> bool {
        if !delta.is_finite() || delta.abs() <= 1e-6 {
            return self.animating;
        }
        let lo = min.min(max);
        let hi = min.max(max);
        self.current = self.current.clamp(lo, hi);

        let prev_target = self.target;
        let rem = self.target - self.current;
        let reversing = (delta > 0.0 && (rem < -pos_epsilon || self.velocity < 0.0))
            || (delta < 0.0 && (rem > pos_epsilon || self.velocity > 0.0));

        if reversing {
            self.target = (self.current + delta).clamp(lo, hi);
            self.velocity = 0.0;
        } else {
            self.target = (self.target + delta).clamp(lo, hi);
        }

        self.animating =
            (self.target - self.current).abs() > pos_epsilon || self.velocity.abs() > vel_epsilon;
        if !self.animating {
            self.current = self.target;
            self.velocity = 0.0;
        }

        (self.target - prev_target).abs() > WHEEL_DELTA_EPSILON_PX || self.animating
    }

    /// Retargets smoothly to `target` (clamped to `[min, max]`), zeroing opposing velocity.
    pub fn set_target(
        &mut self,
        target: f32,
        min: f32,
        max: f32,
        pos_epsilon: f32,
        vel_epsilon: f32,
    ) {
        let lo = min.min(max);
        let hi = min.max(max);
        let next = target.clamp(lo, hi);
        if (next - self.current) * self.velocity < 0.0 {
            self.velocity = 0.0;
        }
        self.target = next;
        self.animating =
            (self.target - self.current).abs() > pos_epsilon || self.velocity.abs() > vel_epsilon;
        if !self.animating {
            self.current = self.target;
            self.velocity = 0.0;
        }
    }

    /// Advances this axis over `dt_secs` toward `target` honoring `policy`.
    ///
    /// Returns `true` while still animating and needing another frame wakeup.
    pub fn step(
        &mut self,
        dt_secs: f32,
        policy: &MotionPolicy,
        min: f32,
        max: f32,
        pos_epsilon: f32,
        vel_epsilon: f32,
    ) -> bool {
        if !self.animating {
            return false;
        }
        let lo = min.min(max);
        let hi = min.max(max);
        if !policy.allows_smooth_scrolling() {
            self.snap(self.target.clamp(lo, hi));
            return false;
        }

        let dt = dt_secs.clamp(0.0, MAX_SPRING_DT_SECS);
        if dt <= 0.0 {
            return true;
        }

        self.target = self.target.clamp(lo, hi);

        if policy.allows_springs() {
            let response = (0.20 * policy.duration_scale).clamp(0.08, 0.42);
            let spec = SpringSpec::from_response(response, 0.0);
            let next = spec.step(
                SpringState {
                    position: self.current,
                    velocity: self.velocity,
                },
                self.target,
                dt,
            );
            let mut pos = next.position;
            let mut vel = next.velocity;
            if pos <= lo {
                pos = lo;
                if vel < 0.0 {
                    vel = 0.0;
                }
            } else if pos >= hi {
                pos = hi;
                if vel > 0.0 {
                    vel = 0.0;
                }
            }
            self.current = pos;
            self.velocity = vel;
            if (self.current - self.target).abs() <= pos_epsilon
                && self.velocity.abs() <= vel_epsilon
            {
                self.snap(self.target);
            }
        } else {
            let tau = (0.055 * policy.duration_scale).clamp(0.02, 0.14);
            let alpha = 1.0 - (-dt / tau).exp();
            self.current = (self.current + (self.target - self.current) * alpha).clamp(lo, hi);
            self.velocity = 0.0;
            if (self.current - self.target).abs() <= pos_epsilon {
                self.snap(self.target);
            }
        }

        self.animating
    }
}

struct SmoothScrollRuntime {
    handle: ScrollHandle,
    displayed: Point<Pixels>,
    axis_x: SmoothScrollAxis,
    axis_y: SmoothScrollAxis,
    last_step_at: Instant,
    wake: Option<(Instant, Task<()>)>,
}

impl SmoothScrollRuntime {
    fn new(handle: ScrollHandle, now: Instant) -> Self {
        let initial = handle.offset();
        Self {
            handle,
            displayed: initial,
            axis_x: SmoothScrollAxis::new(f32::from(initial.x)),
            axis_y: SmoothScrollAxis::new(f32::from(initial.y)),
            last_step_at: now,
            wake: None,
        }
    }

    fn sync_from_offset(&mut self, offset: Point<Pixels>) {
        self.displayed = offset;
        self.axis_x.snap(f32::from(offset.x));
        self.axis_y.snap(f32::from(offset.y));
        self.wake = None;
    }

    fn is_animating(&self) -> bool {
        self.axis_x.animating || self.axis_y.animating
    }
}

#[doc(hidden)]
pub struct SmoothScrollLayoutState {
    inner: AnyElement,
    runtime: Rc<RefCell<SmoothScrollRuntime>>,
    policy: MotionPolicy,
}

/// Zero-wrapper GPUI 0.3 [`Element`] adding policy-aware smooth wheel scrolling to any
/// `Stateful<Div>` with `overflow_*_scroll()`.
pub struct SmoothScrollElement {
    id: ElementId,
    inner: Option<Stateful<Div>>,
    external_handle: Option<ScrollHandle>,
    policy: Option<MotionPolicy>,
}

impl SmoothScrollElement {
    /// Wraps a `Stateful<Div>` scroll container without adding an extra Taffy layout node.
    #[must_use]
    pub fn new(inner: Stateful<Div>) -> Self {
        let inner_id = Element::id(&inner).unwrap_or_else(|| ElementId::Name("scroll".into()));
        let id = ElementId::NamedChild(Arc::new(inner_id), SharedString::from("smooth-scroll"));
        Self {
            id,
            inner: Some(inner),
            external_handle: None,
            policy: None,
        }
    }

    /// Attaches an explicit external [`ScrollHandle`] (for `scroll_to_item`, `set_offset`, etc.).
    #[must_use]
    pub fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        self.external_handle = Some(handle.clone());
        self
    }

    /// Optionally attaches an external [`ScrollHandle`].
    #[must_use]
    pub fn track_scroll_opt(mut self, handle: Option<&ScrollHandle>) -> Self {
        self.external_handle = handle.cloned();
        self
    }

    /// Overrides the [`MotionPolicy`] (defaults to `MotionPolicy::from_cx(cx)`).
    #[inline]
    #[must_use]
    pub const fn motion(mut self, policy: MotionPolicy) -> Self {
        self.policy = Some(policy);
        self
    }
}

impl ParentElement for SmoothScrollElement {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        if let Some(inner) = &mut self.inner {
            inner.extend(elements);
        }
    }
}

impl Styled for SmoothScrollElement {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner
            .as_mut()
            .expect("SmoothScrollElement inner missing")
            .style()
    }
}

impl Element for SmoothScrollElement {
    type RequestLayoutState = SmoothScrollLayoutState;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("SmoothScrollElement always has an ElementId");
        let now = cx.background_executor().now();
        let policy = self.policy.unwrap_or_else(|| MotionPolicy::from_cx(cx));
        let ext_handle = self.external_handle.clone();

        // Fetch/initialize runtime state and exit `with_element_state` BEFORE laying out inner
        // so nested `SmoothScrollElement` containers never collide on element state borrows.
        let runtime = window.with_element_state(
            global_id,
            |state: Option<Rc<RefCell<SmoothScrollRuntime>>>, _window| {
                let rt = state.unwrap_or_else(|| {
                    let handle = ext_handle.clone().unwrap_or_default();
                    Rc::new(RefCell::new(SmoothScrollRuntime::new(handle, now)))
                });
                if let Some(ext) = &ext_handle {
                    let mut borrow = rt.borrow_mut();
                    let new_offset = ext.offset();
                    borrow.handle = ext.clone();
                    if (new_offset.x - borrow.displayed.x).abs() > px(EXTERNAL_SYNC_EPSILON_PX)
                        || (new_offset.y - borrow.displayed.y).abs() > px(EXTERNAL_SYNC_EPSILON_PX)
                    {
                        borrow.sync_from_offset(new_offset);
                    }
                }
                (Rc::clone(&rt), rt)
            },
        );

        let handle = runtime.borrow().handle.clone();
        let inner = self
            .inner
            .take()
            .expect("SmoothScrollElement::request_layout called once")
            .track_scroll(&handle);
        let mut inner = inner.into_any_element();
        let layout_id = inner.request_layout(window, cx);
        (
            layout_id,
            SmoothScrollLayoutState {
                inner,
                runtime,
                policy,
            },
        )
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let now = cx.background_executor().now();
        let smooth_enabled = state.policy.allows_smooth_scrolling() && !cx.reduce_motion();

        // Step A: sync external ScrollHandle mutations or advance in-flight smooth animation.
        let expected_before_inner = {
            let mut rt = state.runtime.borrow_mut();
            let handle_offset = rt.handle.offset();
            if (handle_offset.x - rt.displayed.x).abs() > px(EXTERNAL_SYNC_EPSILON_PX)
                || (handle_offset.y - rt.displayed.y).abs() > px(EXTERNAL_SYNC_EPSILON_PX)
            {
                rt.sync_from_offset(handle_offset);
            }

            let max_off = rt.handle.max_offset();
            let min_x = -f32::from(max_off.x).max(0.0);
            let min_y = -f32::from(max_off.y).max(0.0);

            if !smooth_enabled {
                if rt.is_animating() {
                    let target_x = rt.axis_x.target.clamp(min_x, 0.0);
                    let target_y = rt.axis_y.target.clamp(min_y, 0.0);
                    let target = Point {
                        x: px(target_x),
                        y: px(target_y),
                    };
                    rt.sync_from_offset(target);
                    rt.handle.set_offset(target);
                }
            } else if rt.is_animating() {
                let dt = now.saturating_duration_since(rt.last_step_at).as_secs_f32();
                rt.last_step_at = now;
                let _ = rt.axis_x.step(
                    dt,
                    &state.policy,
                    min_x,
                    0.0,
                    SMOOTH_SCROLL_POS_EPSILON_PX,
                    SMOOTH_SCROLL_VEL_EPSILON_PX,
                );
                let _ = rt.axis_y.step(
                    dt,
                    &state.policy,
                    min_y,
                    0.0,
                    SMOOTH_SCROLL_POS_EPSILON_PX,
                    SMOOTH_SCROLL_VEL_EPSILON_PX,
                );
                let next_offset = Point {
                    x: px(rt.axis_x.current),
                    y: px(rt.axis_y.current),
                };
                rt.displayed = next_offset;
                rt.handle.set_offset(next_offset);
            }

            rt.displayed
        };

        // Step B: let inner Stateful<Div> run scroll_to_active_item, clamp max_offset, and prepaint.
        state.inner.prepaint(window, cx);

        // Step C: reconcile post-prepaint offset (handles scroll_to_item / scroll_to_bottom / resize clamps).
        let mut rt = state.runtime.borrow_mut();
        let post_offset = rt.handle.offset();
        let max_off = rt.handle.max_offset();
        let min_x = -f32::from(max_off.x).max(0.0);
        let min_y = -f32::from(max_off.y).max(0.0);

        let expected_clamped = Point {
            x: expected_before_inner.x.clamp(px(min_x), px(0.0)),
            y: expected_before_inner.y.clamp(px(min_y), px(0.0)),
        };

        if (post_offset.x - expected_clamped.x).abs() > px(EXTERNAL_SYNC_EPSILON_PX)
            || (post_offset.y - expected_clamped.y).abs() > px(EXTERNAL_SYNC_EPSILON_PX)
        {
            rt.sync_from_offset(post_offset);
        } else {
            rt.displayed = post_offset;
            rt.axis_x.clamp_range(
                min_x,
                0.0,
                SMOOTH_SCROLL_POS_EPSILON_PX,
                SMOOTH_SCROLL_VEL_EPSILON_PX,
            );
            rt.axis_y.clamp_range(
                min_y,
                0.0,
                SMOOTH_SCROLL_POS_EPSILON_PX,
                SMOOTH_SCROLL_VEL_EPSILON_PX,
            );
            if !rt.is_animating() {
                rt.wake = None;
            }
        }

        if rt.is_animating() {
            schedule_frame_wake(&mut rt.wake, &state.policy, now, window, cx);
        }
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Capture view entity during paint — GPUI forbids calling `window.current_view()` inside
        // input event callbacks.
        let current_view = window.current_view();
        let rt_for_event = Rc::clone(&state.runtime);
        let policy = state.policy;

        // Register BEFORE `state.inner.paint(...)` so in GPUI's LIFO Bubble phase:
        // 1. Nested child scrollables run first.
        // 2. Inner `Stateful<Div>`'s `paint_scroll_listener` adds `delta` to `handle.offset`.
        // 3. This listener runs immediately afterward to intercept & smooth discrete wheel jumps.
        window.on_mouse_event(move |event: &ScrollEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }

            let mut rt = rt_for_event.borrow_mut();
            let mutated = rt.handle.offset();
            let displayed = rt.displayed;
            let raw_dx = f32::from(mutated.x - displayed.x);
            let raw_dy = f32::from(mutated.y - displayed.y);
            if raw_dx.abs() <= WHEEL_DELTA_EPSILON_PX && raw_dy.abs() <= WHEEL_DELTA_EPSILON_PX {
                return;
            }

            let max_off = rt.handle.max_offset();
            let min_x = -f32::from(max_off.x).max(0.0);
            let min_y = -f32::from(max_off.y).max(0.0);
            let smooth_enabled = policy.allows_smooth_scrolling() && !cx.reduce_motion();
            let is_precise = event.delta.precise() || event.source == ScrollSource::Touch;

            if !smooth_enabled || is_precise {
                let clamped = Point {
                    x: mutated.x.clamp(px(min_x), px(0.0)),
                    y: mutated.y.clamp(px(min_y), px(0.0)),
                };
                let moved = (clamped.x - displayed.x).abs() > px(WHEEL_DELTA_EPSILON_PX)
                    || (clamped.y - displayed.y).abs() > px(WHEEL_DELTA_EPSILON_PX);
                rt.handle.set_offset(clamped);
                rt.sync_from_offset(clamped);
                if moved {
                    cx.stop_propagation();
                    cx.notify(current_view);
                }
                return;
            }

            // Discrete wheel event with smooth scrolling enabled: undo instant jump and feed target.
            rt.handle.set_offset(displayed);
            if !rt.is_animating() {
                rt.last_step_at = cx.background_executor().now();
                rt.axis_x.snap(f32::from(displayed.x));
                rt.axis_y.snap(f32::from(displayed.y));
            }

            let active_x = rt.axis_x.add_wheel_delta(
                raw_dx,
                min_x,
                0.0,
                SMOOTH_SCROLL_POS_EPSILON_PX,
                SMOOTH_SCROLL_VEL_EPSILON_PX,
            );
            let active_y = rt.axis_y.add_wheel_delta(
                raw_dy,
                min_y,
                0.0,
                SMOOTH_SCROLL_POS_EPSILON_PX,
                SMOOTH_SCROLL_VEL_EPSILON_PX,
            );

            if active_x || active_y {
                cx.stop_propagation();
                cx.notify(current_view);
            }
        });

        state.inner.paint(window, cx);
    }
}

/// Fluent extension trait attaching policy-aware smooth wheel scrolling to `Stateful<Div>`.
pub trait SmoothScrollExt: Sized {
    /// Wraps this scrollable `Stateful<Div>` in a zero-wrapper [`SmoothScrollElement`].
    fn smooth_scroll(self) -> SmoothScrollElement;

    /// Wraps this scrollable `Stateful<Div>` in a [`SmoothScrollElement`] tracking `handle`.
    fn smooth_scroll_with(self, handle: &ScrollHandle) -> SmoothScrollElement;

    /// Wraps this scrollable `Stateful<Div>` in a [`SmoothScrollElement`] optionally tracking `handle`.
    fn smooth_scroll_opt(self, handle: Option<&ScrollHandle>) -> SmoothScrollElement;
}

impl SmoothScrollExt for Stateful<Div> {
    fn smooth_scroll(self) -> SmoothScrollElement {
        SmoothScrollElement::new(self)
    }

    fn smooth_scroll_with(self, handle: &ScrollHandle) -> SmoothScrollElement {
        SmoothScrollElement::new(self).track_scroll(handle)
    }

    fn smooth_scroll_opt(self, handle: Option<&ScrollHandle>) -> SmoothScrollElement {
        SmoothScrollElement::new(self).track_scroll_opt(handle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{MotionPreset, MotionSettings};
    use gpui_kit::{
        Context, InputEvent, Render, ScrollDelta, TestAppContext, div, point, prelude::*, size,
    };
    use std::time::Duration;

    #[test]
    fn axis_compounds_reverses_clamps_shifts_and_degrades_cleanly() {
        let balanced = MotionPolicy::balanced();
        let mut axis = SmoothScrollAxis::new(0.0);

        // Same-direction wheel notches compound targets.
        assert!(axis.add_wheel_delta(-60.0, -300.0, 0.0, 0.25, 2.0));
        assert!(axis.add_wheel_delta(-60.0, -300.0, 0.0, 0.25, 2.0));
        assert_eq!(axis.target, -120.0);
        assert!(axis.animating);

        // Step mid-flight: moves smoothly toward -120 without overshooting past target.
        assert!(axis.step(1.0 / 60.0, &balanced, -300.0, 0.0, 0.25, 2.0));
        assert!(axis.current < 0.0 && axis.current > -120.0);
        assert!(axis.velocity < 0.0);
        let mid = axis.current;

        // Instant direction flip rebases target from `current`, zeroing opposing velocity.
        assert!(axis.add_wheel_delta(40.0, -300.0, 0.0, 0.25, 2.0));
        assert!((axis.target - (mid + 40.0).min(0.0)).abs() < 1e-3);
        assert_eq!(axis.velocity, 0.0);

        // Edge clamping stops at bounds cleanly.
        axis.add_wheel_delta(500.0, -300.0, 0.0, 0.25, 2.0);
        assert_eq!(axis.target, 0.0);
        for _ in 0..80 {
            if !axis.step(1.0 / 60.0, &balanced, -300.0, 0.0, 0.25, 2.0) {
                break;
            }
        }
        assert!(!axis.animating);
        assert_eq!(axis.current, 0.0);
        assert_eq!(axis.velocity, 0.0);

        // Shift moves both current and target without disturbing in-flight velocity/animating.
        axis.add_wheel_delta(-80.0, -300.0, 0.0, 0.25, 2.0);
        axis.step(1.0 / 60.0, &balanced, -300.0, 0.0, 0.25, 2.0);
        let before_cur = axis.current;
        let before_tgt = axis.target;
        let before_vel = axis.velocity;
        axis.shift(-10.0, -300.0, 0.0);
        assert!((axis.current - (before_cur - 10.0)).abs() < 1e-4);
        assert!((axis.target - (before_tgt - 10.0)).abs() < 1e-4);
        assert_eq!(axis.velocity, before_vel);
        assert!(axis.animating);

        // Ease-out fallback when springs_enabled == false && smooth_scrolling == true.
        let mut ease_cfg = MotionSettings::from_preset(MotionPreset::Balanced);
        ease_cfg.springs_enabled = false;
        ease_cfg.smooth_scrolling = true;
        let ease_policy = MotionPolicy::from_settings(&ease_cfg, false);
        assert!(ease_policy.allows_smooth_scrolling());
        assert!(!ease_policy.allows_springs());
        let mut ease_axis = SmoothScrollAxis::new(0.0);
        ease_axis.add_wheel_delta(-100.0, -300.0, 0.0, 0.25, 2.0);
        assert!(ease_axis.step(1.0 / 60.0, &ease_policy, -300.0, 0.0, 0.25, 2.0));
        assert!(ease_axis.current < -10.0 && ease_axis.current > -100.0);
        assert_eq!(ease_axis.velocity, 0.0);

        // Low-End policy snaps immediately.
        let low = MotionPolicy::low_end();
        assert!(!ease_axis.step(1.0 / 60.0, &low, -300.0, 0.0, 0.25, 2.0));
        assert_eq!(ease_axis.current, -100.0);
        assert!(!ease_axis.animating);
    }

    struct SingleScrollTestView {
        handle: ScrollHandle,
        policy: MotionPolicy,
        horizontal: bool,
    }

    impl Render for SingleScrollTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let inner = if self.horizontal {
                div()
                    .w(px(200.0))
                    .h(px(200.0))
                    .id("test-h-scroll")
                    .overflow_x_scroll()
                    .flex()
                    .flex_row()
                    .child(div().flex_shrink_0().w(px(1000.0)).h(px(200.0)))
            } else {
                div()
                    .w(px(200.0))
                    .h(px(200.0))
                    .id("test-v-scroll")
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children((0..20).map(|i| div().flex_shrink_0().w_full().h(px(50.0)).id(i)))
            };
            div()
                .size_full()
                .child(inner.smooth_scroll_with(&self.handle).motion(self.policy))
        }
    }

    fn dispatch_scroll(
        window: gpui_kit::AnyWindowHandle,
        cx: &mut TestAppContext,
        position: Point<Pixels>,
        delta: ScrollDelta,
    ) {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(
                ScrollEvent {
                    position,
                    delta,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn smooth_scroll_glides_wheel_tracks_trackpad_and_snaps_on_low_end(cx: &mut TestAppContext) {
        // 1. Discrete wheel glides smoothly under Balanced policy.
        let handle = ScrollHandle::new();
        let win = cx.open_window(size(px(200.0), px(200.0)), {
            let handle = handle.clone();
            move |_, _| SingleScrollTestView {
                handle,
                policy: MotionPolicy::balanced(),
                horizontal: false,
            }
        });
        cx.run_until_parked();
        assert_eq!(handle.offset().y, px(0.0));

        // Discrete line scroll down (-3 lines).
        dispatch_scroll(
            win.into(),
            cx,
            point(px(50.0), px(50.0)),
            ScrollDelta::Lines(point(0.0, -3.0)),
        );
        cx.run_until_parked();
        // Initial frame hasn't jumped instantly to full target.
        let after_event_y = f32::from(handle.offset().y);
        assert!(
            after_event_y == 0.0 || after_event_y > -45.0,
            "y={after_event_y}"
        );

        cx.executor().advance_clock(Duration::from_millis(24));
        let ran = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert!(ran > 0, "expected smooth scroll to schedule RAF");
        cx.run_until_parked();
        let mid_y = f32::from(handle.offset().y);
        assert!(
            mid_y < -2.0 && mid_y > -120.0,
            "expected mid-flight glide, got {mid_y}"
        );

        for _ in 0..40 {
            cx.executor().advance_clock(Duration::from_millis(16));
            let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        let settled_y = f32::from(handle.offset().y);
        assert!(
            settled_y < mid_y,
            "expected scroll to advance further, {settled_y} vs {mid_y}"
        );

        // 2. Precise trackpad delta applies 1:1 immediately with 0 RAFs.
        dispatch_scroll(
            win.into(),
            cx,
            point(px(50.0), px(50.0)),
            ScrollDelta::Pixels(point(px(0.0), px(-37.0))),
        );
        cx.run_until_parked();
        assert!((f32::from(handle.offset().y) - (settled_y - 37.0)).abs() < 0.5);
        let trackpad_raf = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(trackpad_raf, 0);

        // 3. scroll_to_item syncs cleanly without snapping back.
        handle.scroll_to_item(15);
        win.update(cx, |_, _, cx| cx.notify()).unwrap();
        cx.run_until_parked();
        let item_y = f32::from(handle.offset().y);
        assert!(
            item_y <= -550.0,
            "expected scroll_to_item(15) jump, got {item_y}"
        );

        // 4. Low-End snaps immediately with zero RAFs.
        let low_handle = ScrollHandle::new();
        let low_win = cx.open_window(size(px(200.0), px(200.0)), {
            let handle = low_handle.clone();
            move |_, _| SingleScrollTestView {
                handle,
                policy: MotionPolicy::low_end(),
                horizontal: false,
            }
        });
        cx.run_until_parked();
        dispatch_scroll(
            low_win.into(),
            cx,
            point(px(50.0), px(50.0)),
            ScrollDelta::Lines(point(0.0, -3.0)),
        );
        cx.run_until_parked();
        assert!(f32::from(low_handle.offset().y) < -10.0);
        let low_raf = low_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(low_raf, 0, "Low-End must not schedule smooth scroll frames");

        // 5. Horizontal scroll also smooth-glides.
        let h_handle = ScrollHandle::new();
        let h_win = cx.open_window(size(px(200.0), px(200.0)), {
            let handle = h_handle.clone();
            move |_, _| SingleScrollTestView {
                handle,
                policy: MotionPolicy::balanced(),
                horizontal: true,
            }
        });
        cx.run_until_parked();
        dispatch_scroll(
            h_win.into(),
            cx,
            point(px(50.0), px(50.0)),
            ScrollDelta::Lines(point(-4.0, 0.0)),
        );
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(24));
        let h_raf = h_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert!(h_raf > 0);
        cx.run_until_parked();
        assert!(f32::from(h_handle.offset().x) < -2.0);
    }

    #[gpui_kit::test]
    fn smooth_scroll_respects_max_fps_cap_and_nested_edge_chaining(cx: &mut TestAppContext) {
        struct NestedScrollView {
            outer: ScrollHandle,
            inner: ScrollHandle,
        }
        impl Render for NestedScrollView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div().size_full().child(
                    div()
                        .id("outer-scroll")
                        .w(px(200.0))
                        .h(px(200.0))
                        .overflow_y_scroll()
                        .smooth_scroll_with(&self.outer)
                        .motion(MotionPolicy::balanced())
                        .child(
                            div()
                                .id("inner-scroll")
                                .w(px(180.0))
                                .h(px(100.0))
                                .overflow_y_scroll()
                                .smooth_scroll_with(&self.inner)
                                .motion(MotionPolicy::balanced())
                                .child(div().w_full().h(px(400.0))),
                        )
                        .child(div().w_full().h(px(600.0))),
                )
            }
        }

        // 1. max_fps = 30 uses timer wake instead of immediate RAF.
        let mut capped_cfg = MotionSettings::from_preset(MotionPreset::Balanced);
        capped_cfg.max_fps = Some(30);
        let capped_policy = MotionPolicy::from_settings(&capped_cfg, false);
        let handle = ScrollHandle::new();
        let win = cx.open_window(size(px(200.0), px(200.0)), {
            let handle = handle.clone();
            move |_, _| SingleScrollTestView {
                handle,
                policy: capped_policy,
                horizontal: false,
            }
        });
        cx.run_until_parked();
        dispatch_scroll(
            win.into(),
            cx,
            point(px(50.0), px(50.0)),
            ScrollDelta::Lines(point(0.0, -3.0)),
        );
        cx.run_until_parked();
        let raf = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(raf, 0, "max_fps cap should use timer wakeup, not vsync RAF");
        cx.executor().advance_clock(Duration::from_millis(40));
        cx.run_until_parked();
        assert!(f32::from(handle.offset().y) < -2.0);

        // 2. Nested smooth scroll: inner consumes when scrollable, chains to outer when pinned.
        let outer = ScrollHandle::new();
        let inner = ScrollHandle::new();
        let n_win = cx.open_window(size(px(200.0), px(200.0)), {
            let outer = outer.clone();
            let inner = inner.clone();
            move |_, _| NestedScrollView { outer, inner }
        });
        cx.run_until_parked();

        // Scroll down over inner: inner consumes, outer stays at 0.
        dispatch_scroll(
            n_win.into(),
            cx,
            point(px(40.0), px(40.0)),
            ScrollDelta::Lines(point(0.0, -3.0)),
        );
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(24));
        let _ = n_win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        assert!(f32::from(inner.offset().y) < -1.0);
        assert_eq!(f32::from(outer.offset().y), 0.0);

        // Pin inner at top (0.0) and scroll up: inner is at edge so outer receives it (no crash, chains cleanly).
        inner.set_offset(point(px(0.0), px(0.0)));
        outer.set_offset(point(px(0.0), px(-100.0)));
        n_win.update(cx, |_, _, cx| cx.notify()).unwrap();
        cx.run_until_parked();
        dispatch_scroll(
            n_win.into(),
            cx,
            point(px(40.0), px(40.0)),
            ScrollDelta::Lines(point(0.0, 3.0)),
        );
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(24));
        let _ = n_win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        assert!(f32::from(outer.offset().y) > -99.0);
    }
}
