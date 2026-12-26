//! Zero-relayout prepaint motion container and retargetable per-`ElementId` scalar element.
//!
//! - [`PrepaintMotionElement`]: translates an arbitrary subtree during `prepaint` via
//!   `window.with_element_offset` (and optionally clips it via `window.with_content_mask`)
//!   with **zero Taffy layout thrash**.
//! - [`MotionValueElement`] / [`with_motion_value`]: animates a scalar `f32` keyed by
//!   `ElementId` using `gpui_kit::SpringConfig::step` when springs are enabled, falling back to
//!   eased duration interpolation when springs are disabled, capping redraws to
//!   `MotionPolicy::max_fps`, and snapping instantaneously with zero frame requests when
//!   disabled or reduced motion is active.

use crate::easing::{EasingCurve, lerp_f32};
use crate::policy::MotionPolicy;
use crate::spring::SpringPreset;
use crate::tokens::MotionTokens;
use gpui_kit::{
    AnyElement, App, Bounds, ContentMask, DispatchPhase, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, MouseExitEvent,
    MouseMoveEvent, ParentElement, Pixels, Point, SpringState, Task, Window,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const DEFAULT_EPSILON: f32 = 0.002;
const HOVER_EPSILON: f32 = 0.002;

#[cfg(test)]
thread_local! {
    static HOVER_CAPTURE_LISTENER_INSTALLS: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_hover_capture_listener_installs() {
    HOVER_CAPTURE_LISTENER_INSTALLS.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn hover_capture_listener_installs() -> usize {
    HOVER_CAPTURE_LISTENER_INSTALLS.with(Cell::get)
}

/// Semantic motion channel used to optionally gate a [`MotionValueElement`] against
/// granular [`MotionPolicy`] feature toggles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionChannel {
    /// Animate whenever `policy.enabled && !policy.effective_reduced_motion`.
    #[default]
    Always,
    /// Gate on `policy.should_animate_control()` (switches, segmented pills, tabs, buttons).
    Control,
    /// Gate on `policy.should_animate_page()` (OOBE steps, Settings categories).
    Page,
    /// Gate on `policy.should_animate_overlay()` (modals, popovers, toasts).
    Overlay,
    /// Gate on `policy.should_animate_panel()` (sidebars, right drawers).
    Panel,
}

impl MotionChannel {
    #[inline]
    pub(crate) const fn is_enabled(self, policy: &MotionPolicy) -> bool {
        match self {
            Self::Always => policy.enabled && !policy.effective_reduced_motion,
            Self::Control => policy.should_animate_control(),
            Self::Page => policy.should_animate_page(),
            Self::Overlay => policy.should_animate_overlay(),
            Self::Panel => policy.should_animate_panel(),
        }
    }
}

/// Custom GPUI [`Element`] translating its child during `prepaint` via
/// [`Window::with_element_offset`] (and optional [`Window::with_content_mask`]) without
/// mutating layout margins or triggering Taffy reflow.
pub struct PrepaintMotionElement<E> {
    element: Option<E>,
    offset: Point<Pixels>,
    clip_to_bounds: bool,
}

impl<E> PrepaintMotionElement<E> {
    /// Wraps `element` with a prepaint-phase visual offset and optional bounds clipping.
    #[inline]
    pub fn new(element: E, offset: Point<Pixels>, clip_to_bounds: bool) -> Self {
        Self {
            element: Some(element),
            offset,
            clip_to_bounds,
        }
    }

    /// Updates the prepaint-phase visual offset (useful inside `AnimationExt::with_animation`).
    #[inline]
    pub fn with_offset(mut self, offset: Point<Pixels>) -> Self {
        self.offset = offset;
        self
    }

    /// Enables clipping the translated subtree to its un-offset layout bounds.
    #[inline]
    pub fn clip_to_bounds(mut self) -> Self {
        self.clip_to_bounds = true;
        self
    }

    /// Maps the wrapped element before layout.
    #[inline]
    pub fn map_element(mut self, f: impl FnOnce(E) -> E) -> Self {
        self.element = self.element.map(f);
        self
    }
}

impl<E: ParentElement> ParentElement for PrepaintMotionElement<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        if let Some(el) = &mut self.element {
            el.extend(elements);
        }
    }
}

impl<E: IntoElement + 'static> Element for PrepaintMotionElement<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut element = self
            .element
            .take()
            .expect("PrepaintMotionElement::request_layout called once")
            .into_any_element();
        let layout_id = element.request_layout(window, cx);
        (layout_id, element)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let mask = self.clip_to_bounds.then_some(ContentMask { bounds });
        window.with_content_mask(mask, |window| {
            window.with_element_offset(self.offset, |window| {
                element.prepaint(window, cx);
            });
        });
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mask = self.clip_to_bounds.then_some(ContentMask { bounds });
        window.with_content_mask(mask, |window| {
            element.paint(window, cx);
        });
    }
}

/// Schedules a view re-render at `due`, deduplicating against an already-earlier pending wake.
///
/// Mirrors GPUI 0.3's internal `AnimationState::render_at` so `max_fps` throttling works
/// deterministically on both native windows and `TestAppContext` fake clocks.
pub(crate) fn schedule_wake_at(
    slot: &mut Option<(Instant, Task<()>)>,
    due: Instant,
    window: &Window,
    cx: &App,
) {
    let now = cx.background_executor().now();
    if let Some((existing_due, _)) = slot
        && now < *existing_due
        && *existing_due <= due
    {
        return;
    }
    let view = window.current_view();
    let task = window.spawn(cx, async move |cx| {
        loop {
            let delay = due.saturating_duration_since(cx.background_executor().now());
            if delay.is_zero() {
                break;
            }
            cx.background_executor().timer(delay).await;
        }
        let _ = cx.update(move |_, cx| cx.notify(view));
    });
    *slot = Some((due, task));
}

/// Schedules either a vsync animation frame or a `max_fps`-throttled timer wakeup.
pub fn schedule_frame_wake(
    slot: &mut Option<(Instant, Task<()>)>,
    policy: &MotionPolicy,
    now: Instant,
    window: &Window,
    cx: &App,
) {
    if let Some(interval) = policy.frame_interval() {
        schedule_wake_at(slot, now + interval, window, cx);
    } else {
        window.request_animation_frame();
    }
}

struct MotionValueState {
    current: f32,
    velocity: f32,
    target: f32,
    tween_start: f32,
    tween_started_at: Instant,
    updated_at: Instant,
    wake: Option<(Instant, Task<()>)>,
}

/// Retargetable per-`ElementId` animated scalar element (requires zero parent state fields).
///
/// Ideal for `Switch` thumbs, `SegmentedControl` sliding pills, `StepDots`, `Checkbox` check
/// reveals, `ProgressBar` fills, and `Slider` preset glides.
pub struct MotionValueElement<E> {
    id: ElementId,
    element: Option<E>,
    target: f32,
    initial: Option<f32>,
    policy: MotionPolicy,
    spring: SpringPreset,
    duration: Duration,
    easing: EasingCurve,
    epsilon: f32,
    channel: MotionChannel,
    render_fn: Option<Box<dyn FnOnce(E, f32) -> E + 'static>>,
}

impl<E> MotionValueElement<E> {
    /// Sets the initial value used on first mount (defaults to `target` so freshly mounted
    /// controls do not spuriously animate from zero).
    #[inline]
    pub fn from(mut self, initial: f32) -> Self {
        self.initial = Some(initial);
        self
    }

    /// Overrides the settling tolerance used for spring convergence.
    #[inline]
    pub fn with_epsilon(mut self, epsilon: f32) -> Self {
        if epsilon.is_finite() && epsilon > 0.0 {
            self.epsilon = epsilon;
        }
        self
    }

    /// Overrides the fallback easing curve used when springs are disabled.
    #[inline]
    pub fn with_easing(mut self, easing: EasingCurve) -> Self {
        self.easing = easing;
        self
    }

    /// Restricts this element to a specific [`MotionChannel`] (e.g. [`MotionChannel::Control`]).
    #[inline]
    pub fn channel(mut self, channel: MotionChannel) -> Self {
        self.channel = channel;
        self
    }

    /// Maps the wrapped element before layout.
    #[inline]
    pub fn map_element(mut self, f: impl FnOnce(E) -> E) -> Self {
        self.element = self.element.map(f);
        self
    }
}

impl<E: ParentElement> ParentElement for MotionValueElement<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        if let Some(el) = &mut self.element {
            el.extend(elements);
        }
    }
}

/// Wraps `element` in a retargetable per-`ElementId` animated scalar element driven by `policy`.
///
/// - When `policy.allows_springs()` is `true`: uses analytic velocity-preserving
///   [`SpringPreset`] physics (`gpui_kit::SpringConfig::step`).
/// - When `policy.allows_springs()` is `false` and the policy/channel is enabled: uses
///   lightweight eased interpolation over `policy.scale_duration(duration)`.
/// - When `policy.max_fps` is set: throttles redraws via timer wakeups rather than every vsync.
/// - When disabled or reduced motion is active: snaps immediately to `target` with **0** frame
///   requests.
pub fn with_motion_value<E: IntoElement + 'static>(
    id: impl Into<ElementId>,
    element: E,
    target: f32,
    policy: &MotionPolicy,
    spring: SpringPreset,
    duration: Duration,
    render_fn: impl FnOnce(E, f32) -> E + 'static,
) -> MotionValueElement<E> {
    MotionValueElement {
        id: id.into(),
        element: Some(element),
        target,
        initial: None,
        policy: *policy,
        spring,
        duration,
        easing: spring.fallback_easing(),
        epsilon: DEFAULT_EPSILON,
        channel: MotionChannel::Always,
        render_fn: Some(Box::new(render_fn)),
    }
}

impl<E: IntoElement + 'static> Element for MotionValueElement<E> {
    type RequestLayoutState = AnyElement;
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
        let global_id = global_id.expect("MotionValueElement always has an ElementId");
        // Exit `with_element_state` before invoking `render_fn` and laying out the rendered child
        // so nested `MotionValueElement`s can never collide on element-state borrows.
        let current =
            window.with_element_state(global_id, |state: Option<MotionValueState>, window| {
                let now = cx.background_executor().now();
                let initial = self.initial.unwrap_or(self.target);
                let mut state = state.unwrap_or_else(|| MotionValueState {
                    current: initial,
                    velocity: 0.0,
                    target: self.target,
                    tween_start: initial,
                    tween_started_at: now,
                    updated_at: now,
                    wake: None,
                });

                let target_changed = (state.target - self.target).abs() > f32::EPSILON;
                let scaled_duration = self.policy.scale_duration(self.duration);
                let channel_active = self.channel.is_enabled(&self.policy);
                let use_springs = channel_active && self.policy.allows_springs();
                let instant = !channel_active
                    || cx.reduce_motion()
                    || (!use_springs && scaled_duration.is_zero());

                let done = if instant {
                    state.current = self.target;
                    state.velocity = 0.0;
                    state.target = self.target;
                    state.tween_start = self.target;
                    state.tween_started_at = now;
                    state.updated_at = now;
                    state.wake = None;
                    true
                } else if use_springs {
                    let dt = now
                        .saturating_duration_since(state.updated_at)
                        .as_secs_f32();
                    let stepped = self.spring.step_preset(
                        SpringState {
                            position: state.current,
                            velocity: state.velocity,
                        },
                        state.target,
                        dt,
                    );
                    state.current = stepped.position;
                    state.velocity = stepped.velocity;
                    if target_changed {
                        state.target = self.target;
                    }
                    state.updated_at = now;

                    let settled = self.spring.is_settled_preset(
                        SpringState {
                            position: state.current,
                            velocity: state.velocity,
                        },
                        state.target,
                        self.epsilon,
                    );
                    if settled {
                        state.current = state.target;
                        state.velocity = 0.0;
                        state.wake = None;
                    }
                    settled
                } else {
                    // Lightweight eased duration fallback (e.g. Low-End / Minimal preset).
                    if target_changed {
                        state.tween_start = state.current;
                        state.tween_started_at = now;
                        state.target = self.target;
                        state.velocity = 0.0;
                    }
                    let elapsed = now.saturating_duration_since(state.tween_started_at);
                    let total = scaled_duration.as_secs_f32().max(1e-4);
                    let raw_t = (elapsed.as_secs_f32() / total).clamp(0.0, 1.0);
                    let eased = self.easing.evaluate(raw_t);
                    state.current = lerp_f32(state.tween_start, state.target, eased);
                    state.updated_at = now;

                    let settled =
                        raw_t >= 1.0 || (state.current - state.target).abs() <= self.epsilon * 0.25;
                    if settled {
                        state.current = state.target;
                        state.tween_start = state.target;
                        state.wake = None;
                    }
                    settled
                };

                if !done {
                    if let Some(interval) = self.policy.frame_interval() {
                        schedule_wake_at(&mut state.wake, now + interval, window, cx);
                    } else {
                        window.request_animation_frame();
                    }
                }

                (state.current, state)
            });

        let element = self
            .element
            .take()
            .expect("MotionValueElement::request_layout called once");
        let render_fn = self
            .render_fn
            .take()
            .expect("MotionValueElement::request_layout called once");
        let mut rendered = render_fn(element, current).into_any_element();
        let layout_id = rendered.request_layout(window, cx);
        (layout_id, rendered)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

struct HoverMotionState {
    hovered: Rc<Cell<bool>>,
    pointer_outside: Rc<Cell<bool>>,
    hovered_changed_at: Rc<Cell<Option<Instant>>>,
    current: f32,
    target: f32,
    tween_start: f32,
    tween_started_at: Instant,
    wake: Option<(Instant, Task<()>)>,
}

struct HoverTrackingState {
    hovered: Rc<Cell<bool>>,
    pointer_outside: Rc<Cell<bool>>,
    hovered_changed_at: Rc<Cell<Option<Instant>>>,
}

#[doc(hidden)]
pub struct HoverLayoutState {
    child: AnyElement,
    tracking: Option<HoverTrackingState>,
}

#[doc(hidden)]
pub struct HoverPrepaintState {
    hitbox: Option<Hitbox>,
}

/// Retargetable per-`ElementId` hover progress element (`0.0` resting ↔ `1.0` hovered).
///
/// Forwards its child's `LayoutId` directly with zero wrapper `div` and zero Taffy layout change.
/// Honors [`MotionPolicy`] (`MotionChannel::Control`, `duration_scale`, `max_fps`, `LowEnd`/`Off`,
/// and OS `reduce_motion`), snapping instantaneously with zero animation frames when disabled.
pub struct HoverMotionElement {
    id: ElementId,
    enabled: bool,
    policy: Option<MotionPolicy>,
    enter_duration: Duration,
    exit_duration: Duration,
    enter_easing: EasingCurve,
    exit_easing: EasingCurve,
    channel: MotionChannel,
    render_fn: Option<Box<dyn FnOnce(f32) -> AnyElement + 'static>>,
}

impl HoverMotionElement {
    /// Overrides the [`MotionPolicy`] used to animate hover transitions.
    #[inline]
    pub fn policy(mut self, policy: MotionPolicy) -> Self {
        self.policy = Some(policy);
        self
    }

    /// Overrides the hover-in transition duration (before `policy.duration_scale`).
    #[inline]
    pub fn enter_duration(mut self, duration: Duration) -> Self {
        self.enter_duration = duration;
        self
    }

    /// Overrides the hover-out transition duration (before `policy.duration_scale`).
    #[inline]
    pub fn exit_duration(mut self, duration: Duration) -> Self {
        self.exit_duration = duration;
        self
    }

    /// Sets both hover-in and hover-out transition durations.
    #[inline]
    pub fn duration(mut self, duration: Duration) -> Self {
        self.enter_duration = duration;
        self.exit_duration = duration;
        self
    }

    /// Overrides the easing curve used while transitioning into hover (`0.0 -> 1.0`).
    #[inline]
    pub fn enter_easing(mut self, easing: EasingCurve) -> Self {
        self.enter_easing = easing;
        self
    }

    /// Overrides the easing curve used while transitioning out of hover (`1.0 -> 0.0`).
    #[inline]
    pub fn exit_easing(mut self, easing: EasingCurve) -> Self {
        self.exit_easing = easing;
        self
    }

    /// Restricts this element to a specific [`MotionChannel`] (defaults to [`MotionChannel::Control`]).
    #[inline]
    pub fn channel(mut self, channel: MotionChannel) -> Self {
        self.channel = channel;
        self
    }

    /// Returns `true` when hover animation is active under `policy` and requires window mouse
    /// capture listeners. Returns `false` on `LowEnd`/`Minimal`/`Off`, OS `reduce_motion`,
    /// disabled controls, or zero enter/exit durations so zero global capture listeners are
    /// installed on the fast path.
    #[inline]
    fn should_install_listeners(&self, policy: &MotionPolicy, reduce_motion: bool) -> bool {
        self.enabled
            && !reduce_motion
            && self.channel.is_enabled(policy)
            && (!policy.scale_duration(self.enter_duration).is_zero()
                || !policy.scale_duration(self.exit_duration).is_zero())
    }
}

/// Wraps an element built from `hover_t in 0.0..=1.0` with smooth policy-aware hover transitions.
pub fn with_hover_motion<R: IntoElement + 'static>(
    id: impl Into<ElementId>,
    enabled: bool,
    policy: &MotionPolicy,
    render_fn: impl FnOnce(f32) -> R + 'static,
) -> HoverMotionElement {
    let tokens = MotionTokens::DEFAULT;
    HoverMotionElement {
        id: id.into(),
        enabled,
        policy: Some(*policy),
        enter_duration: tokens.hover_enter,
        exit_duration: tokens.hover_exit,
        enter_easing: EasingCurve::EaseOutCubic,
        exit_easing: EasingCurve::EaseOutCubic,
        channel: MotionChannel::Control,
        render_fn: Some(Box::new(move |t| render_fn(t).into_any_element())),
    }
}

/// Variant of [`with_hover_motion`] that resolves [`MotionPolicy::from_cx`] automatically.
pub fn with_hover_motion_cx<R: IntoElement + 'static>(
    id: impl Into<ElementId>,
    enabled: bool,
    render_fn: impl FnOnce(f32) -> R + 'static,
) -> HoverMotionElement {
    let tokens = MotionTokens::DEFAULT;
    HoverMotionElement {
        id: id.into(),
        enabled,
        policy: None,
        enter_duration: tokens.hover_enter,
        exit_duration: tokens.hover_exit,
        enter_easing: EasingCurve::EaseOutCubic,
        exit_easing: EasingCurve::EaseOutCubic,
        channel: MotionChannel::Control,
        render_fn: Some(Box::new(move |t| render_fn(t).into_any_element())),
    }
}

impl Element for HoverMotionElement {
    type RequestLayoutState = HoverLayoutState;
    type PrepaintState = HoverPrepaintState;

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
        let global_id = global_id.expect("HoverMotionElement always has an ElementId");
        let policy = self.policy.unwrap_or_else(|| MotionPolicy::from_cx(cx));

        // Zero-listener fast path for `LowEnd`, `Minimal`, `Off`, OS `reduce_motion`, disabled
        // controls, or zero-duration hovers: skip element-state lookup, hitbox insertion, and
        // global window `MouseMoveEvent`/`MouseExitEvent` capture listeners completely.
        if !self.should_install_listeners(&policy, cx.reduce_motion()) {
            let mut child =
                (self
                    .render_fn
                    .take()
                    .expect("HoverMotionElement::request_layout called once"))(0.0);
            let layout_id = child.request_layout(window, cx);
            return (
                layout_id,
                HoverLayoutState {
                    child,
                    tracking: None,
                },
            );
        }

        let enter_duration = self.enter_duration;
        let exit_duration = self.exit_duration;
        let enter_easing = self.enter_easing;
        let exit_easing = self.exit_easing;

        let (current, tracking) =
            window.with_element_state(global_id, |state: Option<HoverMotionState>, window| {
                let now = cx.background_executor().now();
                let mut state = state.unwrap_or_else(|| HoverMotionState {
                    hovered: Rc::new(Cell::new(false)),
                    pointer_outside: Rc::new(Cell::new(false)),
                    hovered_changed_at: Rc::new(Cell::new(None)),
                    current: 0.0,
                    target: 0.0,
                    tween_start: 0.0,
                    tween_started_at: now,
                    wake: None,
                });

                let desired_target = if state.hovered.get() { 1.0 } else { 0.0 };
                let base_dur = if desired_target > 0.5 {
                    enter_duration
                } else {
                    exit_duration
                };
                let scaled_duration = policy.scale_duration(base_dur);

                let done = if scaled_duration.is_zero() {
                    state.hovered_changed_at.set(None);
                    state.current = desired_target;
                    state.target = desired_target;
                    state.tween_start = desired_target;
                    state.tween_started_at = now;
                    state.wake = None;
                    true
                } else {
                    if (state.target - desired_target).abs() > f32::EPSILON {
                        state.tween_start = state.current;
                        let changed_at = state.hovered_changed_at.take().unwrap_or(now);
                        state.tween_started_at = if changed_at <= now { changed_at } else { now };
                        state.target = desired_target;
                    }
                    // Proportional duration scaling for crisp mid-flight retargeting.
                    let dist = (state.target - state.tween_start).abs().clamp(0.25, 1.0);
                    let total = (scaled_duration.as_secs_f32() * dist).max(1e-4);
                    let elapsed = now
                        .saturating_duration_since(state.tween_started_at)
                        .as_secs_f32();
                    let raw_t = (elapsed / total).clamp(0.0, 1.0);
                    let curve = if state.target > 0.5 {
                        enter_easing
                    } else {
                        exit_easing
                    };
                    state.current =
                        lerp_f32(state.tween_start, state.target, curve.evaluate(raw_t))
                            .clamp(0.0, 1.0);

                    let settled =
                        raw_t >= 1.0 || (state.current - state.target).abs() <= HOVER_EPSILON;
                    if settled {
                        state.current = state.target;
                        state.tween_start = state.target;
                        state.wake = None;
                    }
                    settled
                };

                if !done {
                    schedule_frame_wake(&mut state.wake, &policy, now, window, cx);
                }

                let tracking = HoverTrackingState {
                    hovered: Rc::clone(&state.hovered),
                    pointer_outside: Rc::clone(&state.pointer_outside),
                    hovered_changed_at: Rc::clone(&state.hovered_changed_at),
                };
                ((state.current, tracking), state)
            });

        let mut child =
            (self
                .render_fn
                .take()
                .expect("HoverMotionElement::request_layout called once"))(current);
        let layout_id = child.request_layout(window, cx);
        (
            layout_id,
            HoverLayoutState {
                child,
                tracking: Some(tracking),
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // Insert hitbox before prepainting children to match Div parent-before-children order;
        // skipped entirely on the zero-listener fast path.
        let hitbox = state
            .tracking
            .as_ref()
            .map(|_| window.insert_hitbox(bounds, HitboxBehavior::Normal));
        state.child.prepaint(window, cx);
        HoverPrepaintState { hitbox }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        state.child.paint(window, cx);

        let (Some(tracking), Some(hitbox)) = (&state.tracking, prepaint.hitbox.clone()) else {
            return;
        };

        let current_view = window.current_view();

        // Paint-phase sync catches scroll under stationary pointer, layout shifts, modal occlusion,
        // keyboard modality changes, and drag start/end without waiting for a mouse move event.
        // Guard with `pointer_outside` because `MouseExitEvent` can fire while `window.mouse_position()`
        // is still inside the element's bounds near a window edge.
        let live_hovered = !tracking.pointer_outside.get()
            && !window.last_input_was_touch()
            && !cx.has_active_drag()
            && hitbox.is_hovered(window);
        if live_hovered != tracking.hovered.get() {
            tracking.hovered.set(live_hovered);
            tracking
                .hovered_changed_at
                .set(Some(cx.background_executor().now()));
            window.defer(cx, move |_, cx| cx.notify(current_view));
        }

        let move_hitbox = hitbox;
        let move_hovered = Rc::clone(&tracking.hovered);
        let move_outside = Rc::clone(&tracking.pointer_outside);
        let move_changed_at = Rc::clone(&tracking.hovered_changed_at);
        #[cfg(test)]
        HOVER_CAPTURE_LISTENER_INSTALLS.with(|c| c.set(c.get() + 1));
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            move_outside.set(false);
            let hovered = !window.last_input_was_touch()
                && !cx.has_active_drag()
                && move_hitbox.is_hovered(window);
            if hovered != move_hovered.get() {
                move_hovered.set(hovered);
                move_changed_at.set(Some(cx.background_executor().now()));
                cx.notify(current_view);
            }
        });

        // Only attach a window-exit capture listener for controls that are currently hovered:
        // unhovered controls are a no-op on `MouseExitEvent`, halving global capture closures
        // on `Ultra`/`Balanced` chrome bars.
        if tracking.hovered.get() {
            let exit_hovered = Rc::clone(&tracking.hovered);
            let exit_outside = Rc::clone(&tracking.pointer_outside);
            let exit_changed_at = Rc::clone(&tracking.hovered_changed_at);
            #[cfg(test)]
            HOVER_CAPTURE_LISTENER_INSTALLS.with(|c| c.set(c.get() + 1));
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _window, cx| {
                if phase == DispatchPhase::Capture {
                    exit_outside.set(true);
                    if exit_hovered.get() {
                        exit_hovered.set(false);
                        exit_changed_at.set(Some(cx.background_executor().now()));
                        cx.notify(current_view);
                    }
                }
            });
        }
    }
}
