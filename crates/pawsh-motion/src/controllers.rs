//! Stateful motion controllers for mount/unmount exits, directional page transitions,
//! sliding indicators, stagger timing, and frame-budget sampling.

use crate::easing::{EasingCurve, lerp_f32};
use crate::elements::schedule_wake_at;
use crate::policy::MotionPolicy;
use crate::presets::TransitionDirection;
use crate::spring::SpringPreset;
use gpui_kit::{App, SpringState, Task, Window};
use std::time::{Duration, Instant};

const PRESENCE_EPSILON: f32 = 0.002;

/// Lifecycle phase of a presence-tracked UI surface (modal, popover, drawer, toast).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PresencePhase {
    #[default]
    Hidden,
    Entering,
    Entered,
    Exiting,
}

impl PresencePhase {
    /// Returns `true` when the surface should remain mounted in the element tree.
    #[inline]
    #[must_use]
    pub const fn is_mounted(self) -> bool {
        !matches!(self, Self::Hidden)
    }

    /// Returns `true` when the surface is actively animating out and should be click-through.
    #[inline]
    #[must_use]
    pub const fn is_exiting(self) -> bool {
        matches!(self, Self::Exiting)
    }
}

/// Stateful open/close presence tracker supporting both velocity-preserving springs and
/// lightweight eased durations, plus `max_fps` throttling and instant reduced-motion snaps.
///
/// Drop-in evolution of `pawsh_ui::AnimatedPresence` — keeps all existing methods
/// (`new`, `sync_policy`, `set_open`, `set_immediate`, `tick`, `value`, `is_visible`,
/// `is_animating`, `target_open`, `lerp`) while adding `phase()`, `tick_with_cx()`,
/// `tick_at()`, and spring retargeting.
#[derive(Debug)]
pub struct PresenceController {
    target_open: bool,
    progress: f32,
    velocity: f32,
    start_value: f32,
    started_at: Option<Instant>,
    last_step_at: Option<Instant>,
    duration: Duration,
    duration_secs: f32,
    easing: EasingCurve,
    spring: SpringPreset,
    use_spring: bool,
    enabled: bool,
    wake: Option<(Instant, Task<()>)>,
}

impl Clone for PresenceController {
    fn clone(&self) -> Self {
        Self {
            target_open: self.target_open,
            progress: self.progress,
            velocity: self.velocity,
            start_value: self.start_value,
            started_at: self.started_at,
            last_step_at: self.last_step_at,
            duration: self.duration,
            duration_secs: self.duration_secs,
            easing: self.easing,
            spring: self.spring,
            use_spring: self.use_spring,
            enabled: self.enabled,
            wake: None,
        }
    }
}

impl PresenceController {
    /// Creates a new [`PresenceController`] configured from `policy.panel_duration` / `panel_easing`.
    #[must_use]
    pub fn new(initially_open: bool, policy: &MotionPolicy) -> Self {
        let value = if initially_open { 1.0 } else { 0.0 };
        Self {
            target_open: initially_open,
            progress: value,
            velocity: 0.0,
            start_value: value,
            started_at: None,
            last_step_at: None,
            duration: policy.panel_duration,
            duration_secs: policy.panel_duration.as_secs_f32(),
            easing: policy.panel_easing,
            spring: SpringPreset::Smooth,
            use_spring: policy.allows_springs() && policy.should_animate_panel(),
            enabled: policy.should_animate_panel(),
            wake: None,
        }
    }

    /// Creates a presence controller tuned for floating overlays (modals, popovers, toasts).
    #[must_use]
    pub fn for_overlay(initially_open: bool, policy: &MotionPolicy) -> Self {
        let mut ctrl = Self::new(initially_open, policy);
        ctrl.spring = SpringPreset::Gentle;
        ctrl.sync_overlay_policy(policy);
        ctrl
    }

    /// Creates a presence controller tuned for crisp floating popovers and context menus.
    #[must_use]
    pub fn for_popover(initially_open: bool, policy: &MotionPolicy) -> Self {
        let mut ctrl = Self::new(initially_open, policy);
        ctrl.spring = SpringPreset::Snappy;
        ctrl.sync_popover_policy(policy);
        ctrl
    }

    /// Overrides the [`SpringPreset`] used when springs are active.
    #[inline]
    #[must_use]
    pub fn with_spring(mut self, spring: SpringPreset) -> Self {
        self.spring = spring;
        self
    }

    /// Synchronizes duration, easing, and spring mode against a panel [`MotionPolicy`].
    pub fn sync_policy(&mut self, policy: &MotionPolicy) {
        self.duration = policy.panel_duration;
        self.duration_secs = policy.panel_duration.as_secs_f32();
        self.easing = policy.panel_easing;
        self.enabled = policy.should_animate_panel();
        self.use_spring = self.enabled && policy.allows_springs();
        if !self.enabled || (!self.use_spring && self.duration_secs <= 0.0) {
            self.set_immediate(self.target_open);
        }
    }

    /// Synchronizes duration, easing, and spring mode against an overlay [`MotionPolicy`].
    pub fn sync_overlay_policy(&mut self, policy: &MotionPolicy) {
        self.duration = policy.modal_duration;
        self.duration_secs = policy.modal_duration.as_secs_f32();
        self.easing = policy.modal_easing;
        self.enabled = policy.should_animate_overlay();
        self.use_spring = self.enabled && policy.allows_springs();
        if !self.enabled || (!self.use_spring && self.duration_secs <= 0.0) {
            self.set_immediate(self.target_open);
        }
    }

    /// Synchronizes duration, easing, and spring mode against a popover/context-menu [`MotionPolicy`].
    pub fn sync_popover_policy(&mut self, policy: &MotionPolicy) {
        self.duration = policy.popover_duration;
        self.duration_secs = policy.popover_duration.as_secs_f32();
        self.easing = policy.panel_easing;
        self.enabled = policy.should_animate_overlay();
        self.use_spring = self.enabled && policy.allows_springs();
        if !self.enabled || (!self.use_spring && self.duration_secs <= 0.0) {
            self.set_immediate(self.target_open);
        }
    }

    /// Requests opening (`true`) or closing (`false`), preserving spring velocity on mid-flight reversals.
    pub fn set_open(&mut self, open: bool) {
        self.set_open_at(open, Instant::now());
    }

    /// Deterministic variant of [`Self::set_open`] accepting an explicit timestamp `now`.
    pub fn set_open_at(&mut self, open: bool, now: Instant) {
        if self.target_open == open {
            return;
        }
        if !self.enabled || (!self.use_spring && self.duration_secs <= 0.0) {
            self.set_immediate(open);
            return;
        }
        if self.started_at.is_some() && self.last_step_at != Some(now) {
            self.advance_to(now);
        }
        self.target_open = open;
        self.start_value = self.progress;
        self.started_at = Some(now);
        self.last_step_at = Some(now);
    }

    /// Immediately snaps to `open` (`1.0` or `0.0`) with zero velocity and zero active animation.
    pub fn set_immediate(&mut self, open: bool) {
        self.target_open = open;
        self.progress = if open { 1.0 } else { 0.0 };
        self.velocity = 0.0;
        self.start_value = self.progress;
        self.started_at = None;
        self.last_step_at = None;
        self.wake = None;
    }

    /// Advances animation state cleanly to `now` (usable in headless unit tests).
    pub fn advance_to(&mut self, now: Instant) {
        let Some(started) = self.started_at else {
            return;
        };
        let target = if self.target_open { 1.0 } else { 0.0 };

        if !self.enabled || (!self.use_spring && self.duration_secs <= 0.0) {
            self.set_immediate(self.target_open);
            return;
        }
        if self.last_step_at == Some(now) {
            return;
        }

        if self.use_spring {
            let prev = self.last_step_at.unwrap_or(started);
            let dt = now.saturating_duration_since(prev).as_secs_f32();
            let next = self.spring.step_preset(
                SpringState {
                    position: self.progress,
                    velocity: self.velocity,
                },
                target,
                dt,
            );
            self.progress = next.position.clamp(0.0, 1.05);
            self.velocity = next.velocity;
            self.last_step_at = Some(now);

            let reached_closed = !self.target_open && next.position <= 0.0;
            if reached_closed
                || self
                    .spring
                    .is_settled_preset(next, target, PRESENCE_EPSILON)
            {
                self.progress = target;
                self.velocity = 0.0;
                self.started_at = None;
                self.last_step_at = None;
                self.wake = None;
            }
        } else {
            let elapsed = now.saturating_duration_since(started).as_secs_f32();
            let total = self.duration_secs.max(0.001);
            if elapsed >= total {
                self.progress = target;
                self.velocity = 0.0;
                self.started_at = None;
                self.last_step_at = None;
                self.wake = None;
                return;
            }
            let raw_t = (elapsed / total).clamp(0.0, 1.0);
            let eased = self.easing.evaluate(raw_t);
            self.progress = lerp_f32(self.start_value, target, eased);
            self.last_step_at = Some(now);
        }
    }

    /// Advances this controller during render using `&Window` (backward-compatible signature).
    pub fn tick(&mut self, window: &Window, policy: &MotionPolicy, reduce_motion: bool) -> f32 {
        self.sync_policy(policy);
        if !self.enabled || reduce_motion {
            self.set_immediate(self.target_open);
            return self.progress;
        }
        self.advance_to(Instant::now());
        if self.started_at.is_some() {
            window.request_animation_frame();
        }
        self.progress
    }

    /// Advances this controller using `cx.background_executor().now()` and true timer-based
    /// `max_fps` throttling (preferred for views with `&App` access and `#[gpui_kit::test]`).
    pub fn tick_with_cx(
        &mut self,
        window: &Window,
        cx: &App,
        policy: &MotionPolicy,
        is_overlay: bool,
    ) -> f32 {
        if is_overlay {
            self.sync_overlay_policy(policy);
        } else {
            self.sync_policy(policy);
        }
        self.step_with_cx(window, cx, policy)
    }

    /// Popover/context-menu variant of [`Self::tick_with_cx`] using `policy.popover_duration`
    /// and `policy.panel_easing` when springs are disabled.
    pub fn tick_popover_with_cx(
        &mut self,
        window: &Window,
        cx: &App,
        policy: &MotionPolicy,
    ) -> f32 {
        self.sync_popover_policy(policy);
        self.step_with_cx(window, cx, policy)
    }

    fn step_with_cx(&mut self, window: &Window, cx: &App, policy: &MotionPolicy) -> f32 {
        if !self.enabled || cx.reduce_motion() {
            self.set_immediate(self.target_open);
            return self.progress;
        }
        let now = cx.background_executor().now();
        self.advance_to(now);
        if self.started_at.is_some() {
            if let Some(interval) = policy.frame_interval() {
                schedule_wake_at(&mut self.wake, now + interval, window, cx);
            } else {
                window.request_animation_frame();
            }
        }
        self.progress
    }

    /// Returns the current semantic [`PresencePhase`].
    #[inline]
    #[must_use]
    pub fn phase(&self) -> PresencePhase {
        if self.started_at.is_some() {
            if self.target_open {
                PresencePhase::Entering
            } else {
                PresencePhase::Exiting
            }
        } else if self.target_open && self.progress > PRESENCE_EPSILON {
            PresencePhase::Entered
        } else {
            PresencePhase::Hidden
        }
    }

    /// Current progress value (`0.0` closed -> `1.0` open; may briefly reach ~1.03 on bouncy springs).
    #[inline]
    #[must_use]
    pub fn value(&self) -> f32 {
        self.progress
    }

    /// Clamped progress in `0.0..=1.0` (safe for `opacity`).
    #[inline]
    #[must_use]
    pub fn clamped_value(&self) -> f32 {
        self.progress.clamp(0.0, 1.0)
    }

    /// Returns `true` when the surface should remain mounted (`target_open` or exit still in flight).
    #[inline]
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.target_open || self.progress > PRESENCE_EPSILON
    }

    #[inline]
    #[must_use]
    pub fn is_animating(&self) -> bool {
        self.started_at.is_some()
    }

    #[inline]
    #[must_use]
    pub fn target_open(&self) -> bool {
        self.target_open
    }

    /// Linearly interpolates between `closed` and `open` using current `progress`.
    #[inline]
    #[must_use]
    pub fn lerp(&self, closed: f32, open: f32) -> f32 {
        lerp_f32(closed, open, self.progress)
    }
}

/// Keeps an exiting modal/popover/toast identifier mounted during its exit animation while
/// signaling click-through [`PresencePhase::Exiting`], clearing cleanly once settled.
#[derive(Clone, Debug)]
pub struct PresenceSlot<Id> {
    target: Option<Id>,
    rendered: Option<Id>,
    presence: PresenceController,
    popover: bool,
    epoch: u64,
}

impl<Id: Clone + PartialEq> PresenceSlot<Id> {
    /// Creates an initially empty [`PresenceSlot`] configured for overlays.
    #[must_use]
    pub fn new(policy: &MotionPolicy) -> Self {
        Self {
            target: None,
            rendered: None,
            presence: PresenceController::for_overlay(false, policy),
            popover: false,
            epoch: 0,
        }
    }

    /// Creates an initially empty [`PresenceSlot`] tuned for crisp floating popovers and context menus.
    #[must_use]
    pub fn for_popover(policy: &MotionPolicy) -> Self {
        Self {
            target: None,
            rendered: None,
            presence: PresenceController::for_popover(false, policy),
            popover: true,
            epoch: 0,
        }
    }

    /// Updates the desired target ID (`Some(id)` to present/switch, `None` to dismiss).
    pub fn set_target(&mut self, next: Option<Id>, now: Instant, policy: &MotionPolicy) {
        if self.popover {
            self.presence.sync_popover_policy(policy);
        } else {
            self.presence.sync_overlay_policy(policy);
        }
        if self.target == next {
            return;
        }
        if let Some(id) = next {
            let switched = self.rendered.as_ref().is_some_and(|prev| prev != &id);
            self.target = Some(id.clone());
            self.rendered = Some(id);
            self.epoch = self.epoch.saturating_add(1);
            if switched {
                // Restart cleanly from 0.0 when switching directly between two different overlays.
                self.presence.set_immediate(false);
            }
            self.presence.set_open_at(true, now);
        } else {
            self.target = None;
            self.presence.set_open_at(false, now);
            if !self.presence.is_visible() {
                self.rendered = None;
            }
        }
    }

    /// Immediately clears target and rendered ID with zero animation frames.
    pub fn clear_immediate(&mut self) {
        self.target = None;
        self.rendered = None;
        self.presence.set_immediate(false);
    }

    /// Advances the presence state and clears `rendered` once an exit finishes.
    pub fn tick_with_cx(&mut self, window: &Window, cx: &App, policy: &MotionPolicy) -> f32 {
        let p = if self.popover {
            self.presence.tick_popover_with_cx(window, cx, policy)
        } else {
            self.presence.tick_with_cx(window, cx, policy, true)
        };
        if self.target.is_none() && !self.presence.is_visible() {
            self.rendered = None;
            self.presence.set_immediate(false);
        }
        p
    }

    /// Deterministic non-GPUI advance helper for unit tests.
    pub fn advance_to(&mut self, now: Instant) -> f32 {
        self.presence.advance_to(now);
        if self.target.is_none() && !self.presence.is_visible() {
            self.rendered = None;
            self.presence.set_immediate(false);
        }
        self.presence.value()
    }

    /// Returns the ID that should currently be rendered (stays `Some` while exiting).
    #[inline]
    #[must_use]
    pub fn rendered(&self) -> Option<&Id> {
        self.rendered.as_ref()
    }

    /// Returns the logically active target ID (`None` as soon as dismissal begins).
    #[inline]
    #[must_use]
    pub fn target(&self) -> Option<&Id> {
        self.target.as_ref()
    }

    /// Returns the current [`PresencePhase`].
    #[inline]
    #[must_use]
    pub fn phase(&self) -> PresencePhase {
        self.presence.phase()
    }

    /// Returns `true` while dismissing (callers should make exiting scrims/cards click-through).
    #[inline]
    #[must_use]
    pub fn is_exiting(&self) -> bool {
        self.target.is_none() && self.rendered.is_some()
    }

    /// Returns `true` when the slot should mount a visual surface.
    #[inline]
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.rendered.is_some() && self.presence.is_visible()
    }

    /// Normalized progress in `0.0..=1.0`.
    #[inline]
    #[must_use]
    pub fn progress(&self) -> f32 {
        self.presence.clamped_value()
    }

    /// Monotonic generation counter bumped on every open/switch (for unique animation keys).
    #[inline]
    #[must_use]
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }
}

/// Stateful directional page/step transition controller (for OOBE steps, Settings tabs, views).
///
/// Tracks `current`, optional `outgoing` page during transit, travel `direction`, monotonic
/// `epoch`, and progress `0.0..=1.0`. Degrades automatically to opacity-only crossfade on
/// `LowEnd`/`Minimal` (`outgoing_slide_px() == 0.0`) and instant swap (`outgoing == None`,
/// 0 frames) when `Off` or reduced motion is active.
#[derive(Debug)]
pub struct PageTransitionController<K> {
    current: K,
    outgoing: Option<K>,
    direction: TransitionDirection,
    epoch: u64,
    progress: f32,
    velocity: f32,
    started_at: Option<Instant>,
    last_step_at: Option<Instant>,
    duration: Duration,
    duration_secs: f32,
    easing: EasingCurve,
    spring: SpringPreset,
    use_spring: bool,
    wake: Option<(Instant, Task<()>)>,
}

impl<K: Clone + PartialEq> PageTransitionController<K> {
    /// Creates a settled controller on `initial_page`.
    #[must_use]
    pub fn new(initial_page: K) -> Self {
        Self {
            current: initial_page,
            outgoing: None,
            direction: TransitionDirection::Neutral,
            epoch: 0,
            progress: 1.0,
            velocity: 0.0,
            started_at: None,
            last_step_at: None,
            duration: Duration::ZERO,
            duration_secs: 0.0,
            easing: EasingCurve::STANDARD_DECELERATE,
            spring: SpringPreset::Smooth,
            use_spring: false,
            wake: None,
        }
    }

    /// Transitions to `next` with `direction` at `now` under `policy`.
    pub fn transition_to(
        &mut self,
        next: K,
        direction: TransitionDirection,
        policy: &MotionPolicy,
        now: Instant,
    ) {
        if self.current == next {
            return;
        }
        self.epoch = self.epoch.saturating_add(1);
        self.direction = direction;

        if !policy.should_animate_page() || policy.page_duration.is_zero() {
            self.current = next;
            self.outgoing = None;
            self.progress = 1.0;
            self.velocity = 0.0;
            self.started_at = None;
            self.last_step_at = None;
            self.wake = None;
            return;
        }

        let prev = std::mem::replace(&mut self.current, next);
        self.outgoing = Some(prev);
        self.progress = 0.0;
        self.velocity = 0.0;
        self.duration = policy.page_duration;
        self.duration_secs = policy.page_duration.as_secs_f32();
        self.easing = EasingCurve::STANDARD_DECELERATE;
        self.use_spring = policy.allows_springs();
        self.started_at = Some(now);
        self.last_step_at = Some(now);
    }

    /// Immediately snaps to `page` with no outgoing layer and zero animation frames.
    pub fn snap_to(&mut self, page: K) {
        self.current = page;
        self.outgoing = None;
        self.direction = TransitionDirection::Neutral;
        self.progress = 1.0;
        self.velocity = 0.0;
        self.started_at = None;
        self.last_step_at = None;
        self.wake = None;
    }

    /// Deterministic advance helper for headless tests.
    pub fn advance_to(&mut self, now: Instant) -> f32 {
        let Some(started) = self.started_at else {
            return 1.0;
        };
        if self.last_step_at == Some(now) {
            return self.progress.clamp(0.0, 1.0);
        }
        if self.use_spring {
            let prev = self.last_step_at.unwrap_or(started);
            let dt = now.saturating_duration_since(prev).as_secs_f32();
            let next = self.spring.step_preset(
                SpringState {
                    position: self.progress,
                    velocity: self.velocity,
                },
                1.0,
                dt,
            );
            self.progress = next.position.clamp(0.0, 1.02);
            self.velocity = next.velocity;
            self.last_step_at = Some(now);

            if self.spring.is_settled_preset(next, 1.0, PRESENCE_EPSILON) {
                self.finish_transition();
            }
        } else {
            let elapsed = now.saturating_duration_since(started).as_secs_f32();
            let total = self.duration_secs.max(0.001);
            if elapsed >= total {
                self.finish_transition();
                return 1.0;
            }
            let raw_t = (elapsed / total).clamp(0.0, 1.0);
            self.progress = self.easing.evaluate(raw_t);
            self.last_step_at = Some(now);
        }
        self.progress.clamp(0.0, 1.0)
    }

    fn finish_transition(&mut self) {
        self.progress = 1.0;
        self.velocity = 0.0;
        self.outgoing = None;
        self.started_at = None;
        self.last_step_at = None;
        self.wake = None;
    }

    /// Advances the transition during render and schedules the next frame/timer when in flight.
    pub fn tick_with_cx(&mut self, window: &Window, cx: &App, policy: &MotionPolicy) -> f32 {
        if !policy.should_animate_page() || cx.reduce_motion() {
            if self.started_at.is_some() {
                self.finish_transition();
            }
            return 1.0;
        }
        let now = cx.background_executor().now();
        let p = self.advance_to(now);
        if self.started_at.is_some() {
            if let Some(interval) = policy.frame_interval() {
                schedule_wake_at(&mut self.wake, now + interval, window, cx);
            } else {
                window.request_animation_frame();
            }
        }
        p
    }

    #[inline]
    #[must_use]
    pub fn current(&self) -> &K {
        &self.current
    }

    #[inline]
    #[must_use]
    pub fn outgoing(&self) -> Option<&K> {
        self.outgoing.as_ref()
    }

    #[inline]
    #[must_use]
    pub const fn direction(&self) -> TransitionDirection {
        self.direction
    }

    #[inline]
    #[must_use]
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }

    #[inline]
    #[must_use]
    pub fn progress(&self) -> f32 {
        self.progress.clamp(0.0, 1.0)
    }

    #[inline]
    #[must_use]
    pub fn is_transitioning(&self) -> bool {
        self.started_at.is_some()
    }

    /// Incoming page opacity (`0.0 -> 1.0`).
    #[inline]
    #[must_use]
    pub fn incoming_opacity(&self) -> f32 {
        self.progress()
    }

    /// Outgoing page opacity (`1.0 -> 0.0`), clearing across the first 65% of the transition
    /// so outgoing content never muddies the incoming landing.
    #[inline]
    #[must_use]
    pub fn outgoing_opacity(&self) -> f32 {
        let fast = (self.progress() / 0.65).clamp(0.0, 1.0);
        1.0 - EasingCurve::EaseInCubic.evaluate(fast)
    }

    /// Incoming directional prepaint offset (`+dir * travel -> 0.0`; returns `0.0` in Low-End fade mode).
    #[inline]
    #[must_use]
    pub fn incoming_offset(&self, base_travel_px: f32, policy: &MotionPolicy) -> f32 {
        let travel = policy.page_slide_px(base_travel_px) * self.direction.sign();
        travel * (1.0 - self.progress())
    }

    /// Outgoing directional prepaint offset (`0.0 -> -dir * travel * 0.78`; `0.0` in Low-End fade mode).
    #[inline]
    #[must_use]
    pub fn outgoing_offset(&self, base_travel_px: f32, policy: &MotionPolicy) -> f32 {
        let travel = policy.page_slide_px(base_travel_px) * 0.78 * self.direction.sign();
        -travel * self.progress()
    }
}

/// Stateful 1D scalar animator (for sliding active tab/segment indicators, progress bars, etc.).
#[derive(Debug)]
pub struct SpringValue {
    current: f32,
    velocity: f32,
    target: f32,
    tween_start: f32,
    started_at: Option<Instant>,
    last_step_at: Option<Instant>,
    spring: SpringPreset,
    epsilon: f32,
    wake: Option<(Instant, Task<()>)>,
}

impl SpringValue {
    /// Creates a settled [`SpringValue`] at `initial`.
    #[must_use]
    pub fn new(initial: f32, spring: SpringPreset) -> Self {
        Self {
            current: initial,
            velocity: 0.0,
            target: initial,
            tween_start: initial,
            started_at: None,
            last_step_at: None,
            spring,
            epsilon: PRESENCE_EPSILON,
            wake: None,
        }
    }

    /// Sets a new animation target (preserves velocity when springs are enabled).
    pub fn set_target(&mut self, target: f32, policy: &MotionPolicy, now: Instant) {
        if (self.target - target).abs() <= f32::EPSILON {
            return;
        }
        if !policy.enabled || policy.effective_reduced_motion {
            self.snap(target);
            return;
        }
        if self.started_at.is_some() && self.last_step_at != Some(now) {
            self.advance_to(now, policy);
        }
        self.tween_start = self.current;
        self.target = target;
        self.started_at = Some(now);
        self.last_step_at = Some(now);
    }

    /// Immediately snaps to `value` with zero velocity and no scheduled frames.
    pub fn snap(&mut self, value: f32) {
        self.current = value;
        self.velocity = 0.0;
        self.target = value;
        self.tween_start = value;
        self.started_at = None;
        self.last_step_at = None;
        self.wake = None;
    }

    /// Deterministic advance helper.
    pub fn advance_to(&mut self, now: Instant, policy: &MotionPolicy) -> f32 {
        let Some(started) = self.started_at else {
            return self.current;
        };
        if !policy.enabled || policy.effective_reduced_motion {
            self.snap(self.target);
            return self.current;
        }
        if self.last_step_at == Some(now) {
            return self.current;
        }
        if policy.allows_springs() {
            let prev = self.last_step_at.unwrap_or(started);
            let dt = now.saturating_duration_since(prev).as_secs_f32();
            let next = self.spring.step_preset(
                SpringState {
                    position: self.current,
                    velocity: self.velocity,
                },
                self.target,
                dt,
            );
            self.current = next.position;
            self.velocity = next.velocity;
            self.last_step_at = Some(now);
            if self
                .spring
                .is_settled_preset(next, self.target, self.epsilon)
            {
                self.snap(self.target);
            }
        } else {
            let total_secs = self.spring.fallback_duration_secs() * policy.duration_scale;
            if !total_secs.is_finite() || total_secs <= 0.0 {
                self.snap(self.target);
                return self.current;
            }
            let elapsed = now.saturating_duration_since(started).as_secs_f32();
            let total = total_secs.max(0.001);
            if elapsed >= total {
                self.snap(self.target);
                return self.current;
            }
            let raw_t = (elapsed / total).clamp(0.0, 1.0);
            let eased = self.spring.fallback_easing().evaluate(raw_t);
            self.current = lerp_f32(self.tween_start, self.target, eased);
            self.last_step_at = Some(now);
        }
        self.current
    }

    /// Advances during render and schedules the next frame/timer if still moving.
    pub fn tick_with_cx(&mut self, window: &Window, cx: &App, policy: &MotionPolicy) -> f32 {
        if !policy.enabled || cx.reduce_motion() {
            self.snap(self.target);
            return self.current;
        }
        let now = cx.background_executor().now();
        let val = self.advance_to(now, policy);
        if self.started_at.is_some() {
            if let Some(interval) = policy.frame_interval() {
                schedule_wake_at(&mut self.wake, now + interval, window, cx);
            } else {
                window.request_animation_frame();
            }
        }
        val
    }

    #[inline]
    #[must_use]
    pub fn value(&self) -> f32 {
        self.current
    }

    #[inline]
    #[must_use]
    pub fn target(&self) -> f32 {
        self.target
    }

    #[inline]
    #[must_use]
    pub fn is_animating(&self) -> bool {
        self.started_at.is_some()
    }
}

/// Computed per-child stagger timing produced by [`StaggerGroup`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaggerTiming {
    pub delay: Duration,
    pub duration: Duration,
    pub offset_px: f32,
}

/// Helper computing capped, policy-aware stagger timings for a list or card group.
#[derive(Clone, Copy, Debug)]
pub struct StaggerGroup {
    enabled: bool,
    step: Duration,
    max_delay: Duration,
    item_duration: Duration,
    offset_px: f32,
}

impl StaggerGroup {
    /// Creates a [`StaggerGroup`] bound to `policy` and base vertical/horizontal `offset_px`.
    #[must_use]
    pub fn new(policy: &MotionPolicy, offset_px: f32) -> Self {
        Self {
            enabled: policy.allows_stagger(),
            step: policy.stagger_step(),
            max_delay: policy.stagger_max(),
            item_duration: policy.normal_duration,
            offset_px: if policy.page_slide_motion {
                offset_px
            } else {
                0.0
            },
        }
    }

    /// Creates a [`StaggerGroup`] respecting `policy.oobe_simplified` for OOBE screens.
    #[must_use]
    pub fn for_oobe(policy: &MotionPolicy, offset_px: f32) -> Self {
        let mut g = Self::new(policy, offset_px);
        g.enabled = policy.allows_oobe_stagger();
        g
    }

    /// Computes `(delay, duration, offset_px)` for child `index`.
    #[inline]
    #[must_use]
    pub fn timing(&self, index: usize) -> StaggerTiming {
        if !self.enabled {
            return StaggerTiming {
                delay: Duration::ZERO,
                duration: Duration::ZERO,
                offset_px: 0.0,
            };
        }
        let raw_ns = self
            .step
            .as_nanos()
            .saturating_mul(index as u128)
            .min(self.max_delay.as_nanos());
        StaggerTiming {
            delay: Duration::from_nanos(u64::try_from(raw_ns).unwrap_or(u64::MAX)),
            duration: self.item_duration,
            offset_px: self.offset_px,
        }
    }
}

/// Zero-allocation 8-sample ring buffer tracking recent frame intervals for live FPS readouts
/// and low-end hardware recommendations.
#[derive(Clone, Debug, Default)]
pub struct FrameBudgetSampler {
    samples_ms: [f32; 8],
    count: usize,
    cursor: usize,
    last_frame: Option<Instant>,
}

impl FrameBudgetSampler {
    /// Creates an empty sampler.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            samples_ms: [0.0; 8],
            count: 0,
            cursor: 0,
            last_frame: None,
        }
    }

    /// Records a frame timestamp (ignores idle gaps `> 250ms` so pausing does not skew FPS).
    pub fn record_frame(&mut self, now: Instant) {
        if let Some(prev) = self.last_frame {
            let dt_ms = now.saturating_duration_since(prev).as_secs_f32() * 1000.0;
            if (1.0..=250.0).contains(&dt_ms) {
                self.samples_ms[self.cursor] = dt_ms;
                self.cursor = (self.cursor + 1) % self.samples_ms.len();
                self.count = (self.count + 1).min(self.samples_ms.len());
            }
        }
        self.last_frame = Some(now);
    }

    /// Resets collected samples (e.g. when a preview animation restarts).
    pub fn reset(&mut self) {
        self.samples_ms = [0.0; 8];
        self.count = 0;
        self.cursor = 0;
        self.last_frame = None;
    }

    /// Average frame duration in milliseconds over the collected window (`None` until ≥1 interval).
    #[must_use]
    pub fn avg_frame_ms(&self) -> Option<f32> {
        if self.count == 0 {
            return None;
        }
        let sum: f32 = self.samples_ms[..self.count].iter().sum();
        Some(sum / self.count as f32)
    }

    /// Estimated frames per second derived from [`Self::avg_frame_ms`].
    #[must_use]
    pub fn estimated_fps(&self) -> Option<f32> {
        self.avg_frame_ms()
            .filter(|ms| *ms > 0.0)
            .map(|ms| (1000.0 / ms).clamp(1.0, 480.0))
    }

    /// Returns `true` when sustained sampled frame time exceeds `28ms` (< ~35 FPS), suggesting
    /// the `LowEnd` PC motion preset would improve smoothness.
    #[must_use]
    pub fn suggests_low_end_preset(&self) -> bool {
        self.count >= 4 && self.avg_frame_ms().is_some_and(|ms| ms > 28.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_controller_animates_retargets_and_snaps_on_instant() {
        let t0 = Instant::now();
        let balanced = MotionPolicy::balanced();
        let mut p = PresenceController::new(false, &balanced);
        assert_eq!(p.phase(), PresencePhase::Hidden);
        assert!(!p.is_visible());

        p.set_open_at(true, t0);
        assert_eq!(p.phase(), PresencePhase::Entering);
        assert!(p.is_visible());
        assert!(p.is_animating());

        p.advance_to(t0 + Duration::from_millis(80));
        let mid = p.value();
        assert!(mid > 0.1 && mid < 1.0, "unexpected mid value {mid}");

        // Mid-flight reverse transitions cleanly to Exiting without teleporting.
        p.set_open_at(false, t0 + Duration::from_millis(80));
        assert_eq!(p.phase(), PresencePhase::Exiting);
        assert!(p.is_visible());

        // Advance well past settle time.
        let mut cur = t0 + Duration::from_millis(80);
        for _ in 0..80 {
            cur += Duration::from_millis(16);
            p.advance_to(cur);
        }
        assert_eq!(p.phase(), PresencePhase::Hidden);
        assert!(!p.is_visible());
        assert_eq!(p.value(), 0.0);

        // Switching to instant snaps cleanly with zero animation.
        p.sync_policy(&MotionPolicy::instant());
        p.set_open_at(true, cur);
        assert_eq!(p.phase(), PresencePhase::Entered);
        assert!(!p.is_animating());
        assert_eq!(p.value(), 1.0);
    }

    #[test]
    fn presence_slot_keeps_exiting_id_mounted_until_settled() {
        let t0 = Instant::now();
        let low = MotionPolicy::low_end();
        let mut slot = PresenceSlot::<&str>::new(&low);
        assert!(!slot.is_visible());

        slot.set_target(Some("modal-a"), t0, &low);
        assert_eq!(slot.rendered(), Some(&"modal-a"));
        assert_eq!(slot.epoch(), 1);
        slot.advance_to(t0 + Duration::from_secs(1));
        assert_eq!(slot.progress(), 1.0);

        // Dismissing clears `target` immediately but keeps `rendered` while exiting.
        let t1 = t0 + Duration::from_secs(1);
        slot.set_target(None, t1, &low);
        assert_eq!(slot.target(), None);
        assert_eq!(slot.rendered(), Some(&"modal-a"));
        assert!(slot.is_exiting());

        slot.advance_to(t1 + Duration::from_millis(50));
        assert!(slot.is_visible());
        assert!(slot.progress() < 1.0 && slot.progress() > 0.0);

        slot.advance_to(t1 + Duration::from_secs(1));
        assert!(!slot.is_visible());
        assert_eq!(slot.rendered(), None);
    }

    #[test]
    fn presence_slot_for_popover_uses_snappy_spring_and_popover_duration() {
        let t0 = Instant::now();
        let low = MotionPolicy::low_end();
        let mut slot = PresenceSlot::<&str>::for_popover(&low);
        slot.set_target(Some("ctx-menu"), t0, &low);
        assert_eq!(slot.rendered(), Some(&"ctx-menu"));
        assert_eq!(slot.phase(), PresencePhase::Entering);

        // Low-End popover_duration is ~91ms (faster than modal_duration ~136ms).
        slot.advance_to(t0 + Duration::from_millis(100));
        assert_eq!(slot.phase(), PresencePhase::Entered);
        assert_eq!(slot.progress(), 1.0);

        slot.set_target(None, t0 + Duration::from_millis(100), &low);
        assert!(slot.is_exiting());
        slot.advance_to(t0 + Duration::from_millis(200));
        assert!(!slot.is_visible());
        assert_eq!(slot.rendered(), None);
    }

    #[test]
    fn page_transition_degrades_cleanly_across_ultra_low_end_and_off() {
        let t0 = Instant::now();

        // Ultra: directional slide + outgoing page.
        let ultra = MotionPolicy::ultra();
        let mut page = PageTransitionController::new(0usize);
        page.transition_to(1, TransitionDirection::Forward, &ultra, t0);
        assert_eq!(*page.current(), 1);
        assert_eq!(page.outgoing(), Some(&0));
        assert!(page.incoming_offset(28.0, &ultra) > 20.0);

        // LowEnd: opacity crossfade only (zero slide offset).
        let low = MotionPolicy::low_end();
        let mut low_page = PageTransitionController::new(0usize);
        low_page.transition_to(1, TransitionDirection::Forward, &low, t0);
        assert_eq!(low_page.outgoing(), Some(&0));
        assert_eq!(low_page.incoming_offset(28.0, &low), 0.0);
        assert_eq!(low_page.outgoing_offset(28.0, &low), 0.0);
        low_page.advance_to(t0 + Duration::from_secs(1));
        assert_eq!(low_page.outgoing(), None);

        // Off: instant swap, zero outgoing layer.
        let off = MotionPolicy::instant();
        let mut off_page = PageTransitionController::new(0usize);
        off_page.transition_to(1, TransitionDirection::Forward, &off, t0);
        assert_eq!(*off_page.current(), 1);
        assert_eq!(off_page.outgoing(), None);
        assert!(!off_page.is_transitioning());
    }

    #[test]
    fn stagger_group_and_frame_budget_sampler_behave_accurately() {
        let ultra = MotionPolicy::ultra();
        let g = StaggerGroup::for_oobe(&ultra, 10.0);
        assert_eq!(g.timing(0).delay, Duration::ZERO);
        assert!(g.timing(2).delay > Duration::ZERO);
        assert!(g.timing(99).delay <= ultra.stagger_max());
        assert_eq!(g.timing(1).offset_px, 10.0);

        let low = MotionPolicy::low_end();
        let g_low = StaggerGroup::for_oobe(&low, 10.0);
        assert_eq!(g_low.timing(3).delay, Duration::ZERO);
        assert_eq!(g_low.timing(3).offset_px, 0.0);

        let mut sampler = FrameBudgetSampler::new();
        let t0 = Instant::now();
        for i in 0..6 {
            sampler.record_frame(t0 + Duration::from_millis(i * 40));
        }
        assert!(sampler.suggests_low_end_preset());
        let fps = sampler.estimated_fps().unwrap();
        assert!((fps - 25.0).abs() < 1.0, "unexpected fps {fps}");
    }

    #[test]
    fn spring_value_advances_cleanly_across_ultra_low_end_and_off_and_is_idempotent_at_same_ts() {
        let t0 = Instant::now();
        let ultra = MotionPolicy::ultra();
        let low = MotionPolicy::low_end();
        let off = MotionPolicy::instant();

        // LowEnd uses eased fallback without Duration round-trip and settles cleanly.
        let mut v_low = SpringValue::new(0.0, SpringPreset::Smooth);
        v_low.set_target(1.0, &low, t0);
        assert!(v_low.is_animating());
        let mid = v_low.advance_to(t0 + Duration::from_millis(50), &low);
        assert!(mid > 0.1 && mid < 1.0, "unexpected low_end mid {mid}");
        // Same-timestamp advance is a zero-work idempotent no-op.
        assert_eq!(v_low.advance_to(t0 + Duration::from_millis(50), &low), mid);
        let done = v_low.advance_to(t0 + Duration::from_millis(300), &low);
        assert_eq!(done, 1.0);
        assert!(!v_low.is_animating());

        // Ultra uses analytic spring preset and settles cleanly.
        let mut v_ultra = SpringValue::new(0.0, SpringPreset::Snappy);
        v_ultra.set_target(1.0, &ultra, t0);
        let mut cur = t0;
        for _ in 0..80 {
            cur += Duration::from_millis(16);
            v_ultra.advance_to(cur, &ultra);
        }
        assert_eq!(v_ultra.value(), 1.0);
        assert!(!v_ultra.is_animating());

        // Off snaps immediately with zero active animation.
        let mut v_off = SpringValue::new(0.0, SpringPreset::Smooth);
        v_off.set_target(1.0, &off, t0);
        assert_eq!(v_off.value(), 1.0);
        assert!(!v_off.is_animating());
    }
}
