//! Zero-relayout prepaint motion container and retargetable per-`ElementId` scalar element.
//!
//! - [`PrepaintMotionElement`]: translates an arbitrary subtree during `prepaint` via
//!   `window.with_element_offset` (and optionally clips it via `window.with_content_mask`)
//!   with **zero Taffy layout thrash**.
//! - [`MotionValueElement`] / [`with_motion_value`]: animates a scalar `f32` keyed by
//!   `ElementId` using `gpui::SpringConfig::step` when springs are enabled, falling back to
//!   eased duration interpolation when springs are disabled, capping redraws to
//!   `MotionPolicy::max_fps`, and snapping instantaneously with zero frame requests when
//!   disabled or reduced motion is active.

use crate::easing::{EasingCurve, lerp_f32};
use crate::policy::MotionPolicy;
use crate::spring::SpringPreset;
use gpui::{
    AnyElement, App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement, Pixels, Point, SpringState, Task, Window,
};
use std::time::{Duration, Instant};

const DEFAULT_EPSILON: f32 = 0.002;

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
///   [`SpringPreset`] physics (`gpui::SpringConfig::step`).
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
                let spec = self.spring.spec();
                let stepped = spec.step(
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

                let settled = spec.is_settled(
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

            let element = self
                .element
                .take()
                .expect("MotionValueElement::request_layout called once");
            let render_fn = self
                .render_fn
                .take()
                .expect("MotionValueElement::request_layout called once");
            let mut rendered = render_fn(element, state.current).into_any_element();

            if !done {
                if let Some(interval) = self.policy.frame_interval() {
                    schedule_wake_at(&mut state.wake, now + interval, window, cx);
                } else {
                    window.request_animation_frame();
                }
            }

            ((rendered.request_layout(window, cx), rendered), state)
        })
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
