//! Continuous fill slider, gradient spectrum slider, and numeric stepper controls.
//!
//! Sliders preserve **0ms direct manipulation** during active pointer drags (never rubber-banding
//! behind the cursor) while smoothly gliding the fill bar and thumb on programmatic/preset value
//! jumps using [`MotionPolicy`] (springs on `Ultra`/`Balanced`, eased fallback or instant snap on
//! `LowEnd`/`Off`).

use crate::a11y::{
    A11yProps, ComponentA11yRole, FocusableControl, RovingDirection, RovingOrientation,
    apply_inset_focus_ring, roving_direction_for_key,
};
use crate::button::{ButtonVariant, IconButton};
use crate::icon::IconSource;
use crate::tokens::{
    ClickHandler, ComponentTheme, ControlSize, WhenExt, element_group_name, resolve_motion, ui_rem,
};
use gpui_kit::{
    AnyElement, App, Bounds, CursorStyle, DispatchPhase, Element, ElementId, FocusHandle,
    FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    InteractiveElement, IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, RenderOnce, Role, SharedString,
    SpringState, StatefulInteractiveElement, Styled, Task, Window, div, point, px, relative, rgba,
    size,
};
use pawsh_motion::{EasingCurve, MotionPolicy, MotionTokens, SpringPreset, lerp_f32};
use std::cell::Cell;
use std::panic::Location;
use std::rc::Rc;
use std::time::Instant;

/// Callback invoked when a user clicks or drags to a normalized position (`0.0..=1.0`) along a slider.
pub type SliderPickHandler = Rc<dyn Fn(f32, &mut Window, &mut App)>;

/// Horizontal hit slop extending beyond the slider track so the thumb stays grabbable at `0%` / `100%`.
pub const SLIDER_THUMB_HIT_SLOP_PX: f32 = 4.0;
const SLIDER_DRAG_EPSILON: f32 = 1e-4;
const SLIDER_SETTLE_EPSILON: f32 = 0.0015;

/// Maps an absolute horizontal coordinate `x` into `0.0..=1.0` across `bounds`.
#[inline]
#[must_use]
pub fn normalized_slider_position(x: Pixels, bounds: Bounds<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width);
    let x_val = f32::from(x);
    if !width.is_finite() || width <= f32::EPSILON || !x_val.is_finite() {
        return 0.0;
    }
    ((x_val - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0)
}

/// Expands `track_bounds` horizontally by [`SLIDER_THUMB_HIT_SLOP_PX`] for comfortable edge grabs.
#[inline]
#[must_use]
pub fn slider_hit_bounds(track_bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds {
        origin: point(
            track_bounds.origin.x - px(SLIDER_THUMB_HIT_SLOP_PX),
            track_bounds.origin.y,
        ),
        size: size(
            track_bounds.size.width + px(SLIDER_THUMB_HIT_SLOP_PX * 2.0),
            track_bounds.size.height,
        ),
    }
}

fn schedule_slider_wake(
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

struct SliderInternalState {
    dragging: Rc<Cell<bool>>,
    hovered: Rc<Cell<bool>>,
    last_emitted: Rc<Cell<Option<f32>>>,
    current: f32,
    velocity: f32,
    target: f32,
    tween_start: f32,
    tween_started_at: Instant,
    hover_current: f32,
    hover_target: f32,
    hover_tween_start: f32,
    hover_tween_started_at: Instant,
    updated_at: Instant,
    wake: Option<(Instant, Task<()>)>,
}

enum SliderVisualMode {
    Fill,
    Gradient { stops: Vec<Hsla>, thumb_color: Hsla },
}

struct SliderTrackElement {
    id: ElementId,
    normalized: f32,
    disabled: bool,
    theme: ComponentTheme,
    policy: MotionPolicy,
    mode: SliderVisualMode,
    on_pick: SliderPickHandler,
    #[cfg(test)]
    test_bounds: Option<Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>>,
}

struct SliderLayoutState {
    child: AnyElement,
    dragging: Rc<Cell<bool>>,
    hovered: Rc<Cell<bool>>,
    last_emitted: Rc<Cell<Option<f32>>>,
}

struct SliderPrepaintState {
    hitbox: Hitbox,
}

impl Element for SliderTrackElement {
    type RequestLayoutState = SliderLayoutState;
    type PrepaintState = SliderPrepaintState;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("SliderTrackElement requires ElementId");
        let target = self.normalized.clamp(0.0, 1.0);
        let disabled = self.disabled;
        let policy = self.policy;

        let (visual_frac, is_dragging, hover_emphasis, dragging_rc, hovered_rc, last_emitted_rc) =
            window.with_element_state(global_id, |prev: Option<SliderInternalState>, window| {
                let now = cx.background_executor().now();
                let mut state = prev.unwrap_or_else(|| SliderInternalState {
                    dragging: Rc::new(Cell::new(false)),
                    hovered: Rc::new(Cell::new(false)),
                    last_emitted: Rc::new(Cell::new(None)),
                    current: target,
                    velocity: 0.0,
                    target,
                    tween_start: target,
                    tween_started_at: now,
                    hover_current: 0.0,
                    hover_target: 0.0,
                    hover_tween_start: 0.0,
                    hover_tween_started_at: now,
                    updated_at: now,
                    wake: None,
                });

                if disabled {
                    state.dragging.set(false);
                    state.hovered.set(false);
                    state.last_emitted.set(None);
                }

                let dragging = state.dragging.get();
                let hovered = state.hovered.get();
                let target_changed = (state.target - target).abs() > f32::EPSILON;
                let scaled_dur = policy.scale_duration(MotionTokens::DEFAULT.fast);
                let control_active = policy.should_animate_control() && !cx.reduce_motion();
                let use_springs = control_active && policy.allows_springs();
                let instant = dragging || !control_active || (!use_springs && scaled_dur.is_zero());

                let value_done = if instant {
                    state.current = target;
                    state.velocity = 0.0;
                    state.target = target;
                    state.tween_start = target;
                    state.tween_started_at = now;
                    state.updated_at = now;
                    true
                } else if use_springs {
                    let dt = now
                        .saturating_duration_since(state.updated_at)
                        .as_secs_f32();
                    let spec = SpringPreset::Snappy.spec();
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
                        state.target = target;
                    }
                    state.updated_at = now;

                    let settled = spec.is_settled(
                        SpringState {
                            position: state.current,
                            velocity: state.velocity,
                        },
                        state.target,
                        SLIDER_SETTLE_EPSILON,
                    );
                    if settled {
                        state.current = state.target;
                        state.velocity = 0.0;
                    }
                    settled
                } else {
                    if target_changed {
                        state.tween_start = state.current;
                        state.tween_started_at = now;
                        state.target = target;
                        state.velocity = 0.0;
                    }
                    let elapsed = now.saturating_duration_since(state.tween_started_at);
                    let total = scaled_dur.as_secs_f32().max(1e-4);
                    let raw_t = (elapsed.as_secs_f32() / total).clamp(0.0, 1.0);
                    let eased = EasingCurve::EaseOutQuart.evaluate(raw_t);
                    state.current = lerp_f32(state.tween_start, state.target, eased);
                    state.updated_at = now;

                    let settled = raw_t >= 1.0
                        || (state.current - state.target).abs() <= SLIDER_SETTLE_EPSILON;
                    if settled {
                        state.current = state.target;
                        state.tween_start = state.target;
                    }
                    settled
                };

                let desired_hover = if !disabled && (dragging || hovered) {
                    1.0
                } else {
                    0.0
                };
                let hover_base_dur = if desired_hover > 0.5 {
                    MotionTokens::DEFAULT.hover_enter
                } else {
                    MotionTokens::DEFAULT.hover_exit
                };
                let hover_scaled_dur = policy.scale_duration(hover_base_dur);
                let hover_done = if dragging || !control_active || hover_scaled_dur.is_zero() {
                    state.hover_current = desired_hover;
                    state.hover_target = desired_hover;
                    state.hover_tween_start = desired_hover;
                    state.hover_tween_started_at = now;
                    true
                } else {
                    if (state.hover_target - desired_hover).abs() > f32::EPSILON {
                        state.hover_tween_start = state.hover_current;
                        state.hover_tween_started_at = now;
                        state.hover_target = desired_hover;
                    }
                    let dist = (state.hover_target - state.hover_tween_start)
                        .abs()
                        .clamp(0.25, 1.0);
                    let total = (hover_scaled_dur.as_secs_f32() * dist).max(1e-4);
                    let elapsed = now
                        .saturating_duration_since(state.hover_tween_started_at)
                        .as_secs_f32();
                    let raw_t = (elapsed / total).clamp(0.0, 1.0);
                    let eased = EasingCurve::EaseOutCubic.evaluate(raw_t);
                    state.hover_current =
                        lerp_f32(state.hover_tween_start, state.hover_target, eased)
                            .clamp(0.0, 1.0);
                    let settled =
                        raw_t >= 1.0 || (state.hover_current - state.hover_target).abs() <= 0.002;
                    if settled {
                        state.hover_current = state.hover_target;
                        state.hover_tween_start = state.hover_target;
                    }
                    settled
                };

                let done = value_done && hover_done;
                if done {
                    state.wake = None;
                } else if let Some(interval) = policy.frame_interval() {
                    schedule_slider_wake(&mut state.wake, now + interval, window, cx);
                } else {
                    window.request_animation_frame();
                }

                let out = (
                    state.current.clamp(0.0, 1.0),
                    dragging,
                    state.hover_current,
                    Rc::clone(&state.dragging),
                    Rc::clone(&state.hovered),
                    Rc::clone(&state.last_emitted),
                );
                (out, state)
            });

        let thumb_d = lerp_f32(14.0, 16.0, hover_emphasis);
        let half_thumb = thumb_d * 0.5;
        let mut thumb_shadows = self.theme.thumb_shadow();
        if hover_emphasis > 0.01 && policy.allows_animated_shadows() {
            let max_intensity = if is_dragging { 1.0 } else { 0.65 };
            thumb_shadows.extend(self.theme.focus_halo_shadow(lerp_f32(
                0.0,
                max_intensity,
                hover_emphasis,
            )));
        }

        let track_el = match &self.mode {
            SliderVisualMode::Fill => {
                let track_bg = if self.theme.is_light {
                    let ink: Hsla = rgba(0x181C2AFF).into();
                    ink.alpha(0.16)
                } else {
                    self.theme.control_active
                };
                let fill_bg = if disabled {
                    self.theme.text_muted.alpha(0.30)
                } else {
                    self.theme.accent
                };
                let thumb_bg: Hsla = if disabled {
                    self.theme.border_overlay.alpha(0.90)
                } else {
                    rgba(0xFFFFFFFA).into()
                };
                let thumb_ring = if disabled {
                    self.theme.border_subtle
                } else if self.theme.is_light {
                    self.theme.accent.alpha(0.65)
                } else {
                    Hsla::black().alpha(0.25)
                };

                div()
                    .relative()
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .w_full()
                            .h(ui_rem(6.0))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(track_bg)
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(visual_frac))
                                    .rounded_full()
                                    .bg(fill_bg),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(visual_frac))
                            .ml(ui_rem(-half_thumb))
                            .w(ui_rem(thumb_d))
                            .h(ui_rem(thumb_d))
                            .rounded_full()
                            .bg(thumb_bg)
                            .border_1()
                            .border_color(thumb_ring)
                            .shadow(thumb_shadows),
                    )
            }
            SliderVisualMode::Gradient { stops, thumb_color } => {
                let mut spectrum = div()
                    .w_full()
                    .h(ui_rem(6.0))
                    .rounded_full()
                    .overflow_hidden()
                    .flex();
                for &stop in stops {
                    spectrum = spectrum.child(div().flex_1().h_full().bg(stop));
                }
                let outer_border = if self.theme.is_light {
                    let ink: Hsla = rgba(0x181C2AFF).into();
                    ink.alpha(0.36)
                } else {
                    Hsla::black().alpha(0.35)
                };
                let thumb_frame_bg: Hsla = rgba(0xFFFFFFF5).into();

                div()
                    .relative()
                    .w_full()
                    .h_full()
                    .when(disabled, |d| d.opacity(0.45))
                    .flex()
                    .items_center()
                    .child(spectrum)
                    .child(
                        div()
                            .absolute()
                            .left(relative(visual_frac))
                            .ml(ui_rem(-half_thumb))
                            .w(ui_rem(thumb_d))
                            .h(ui_rem(thumb_d))
                            .p(ui_rem(1.5))
                            .rounded_full()
                            .bg(thumb_frame_bg)
                            .border_1()
                            .border_color(outer_border)
                            .shadow(thumb_shadows)
                            .child(div().size_full().rounded_full().bg(*thumb_color)),
                    )
            }
        };

        let mut child = track_el.into_any_element();
        let layout_id = child.request_layout(window, cx);
        (
            layout_id,
            SliderLayoutState {
                child,
                dragging: dragging_rc,
                hovered: hovered_rc,
                last_emitted: last_emitted_rc,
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
        #[cfg(test)]
        if let Some(ref probe) = self.test_bounds {
            *probe.borrow_mut() = Some(bounds);
        }
        state.child.prepaint(window, cx);
        let hitbox = window.insert_hitbox(slider_hit_bounds(bounds), HitboxBehavior::Normal);
        SliderPrepaintState { hitbox }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        state.child.paint(window, cx);

        if self.disabled {
            return;
        }

        let hitbox = prepaint.hitbox.clone();
        if state.dragging.get() {
            window.set_window_cursor_style(CursorStyle::PointingHand);
        } else {
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
        }

        // Mouse down (bubble): begin drag and emit immediately with 0ms latency.
        let down_hitbox = hitbox.clone();
        let down_dragging = Rc::clone(&state.dragging);
        let down_last = Rc::clone(&state.last_emitted);
        let down_cb = Rc::clone(&self.on_pick);
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && down_hitbox.is_hovered(window)
            {
                let t = normalized_slider_position(event.position.x, bounds);
                down_dragging.set(true);
                down_last.set(Some(t));
                cx.stop_propagation();
                window.refresh();
                down_cb(t, window, cx);
            }
        });

        // Mouse move (capture): track pointer anywhere while dragging + update hover emphasis.
        let move_hitbox = hitbox;
        let move_dragging = Rc::clone(&state.dragging);
        let move_hovered = Rc::clone(&state.hovered);
        let move_last = Rc::clone(&state.last_emitted);
        let move_cb = Rc::clone(&self.on_pick);
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            if !move_dragging.get() {
                let now_hovered = move_hitbox.is_hovered(window);
                if move_hovered.get() != now_hovered {
                    move_hovered.set(now_hovered);
                    window.refresh();
                }
                return;
            }
            if event.pressed_button != Some(MouseButton::Left) {
                move_dragging.set(false);
                move_last.set(None);
                window.refresh();
                return;
            }
            let t = normalized_slider_position(event.position.x, bounds);
            cx.stop_propagation();
            if move_last
                .get()
                .is_none_or(|prev| (t - prev).abs() >= SLIDER_DRAG_EPSILON)
            {
                move_last.set(Some(t));
                move_cb(t, window, cx);
            }
        });

        // Mouse up (capture): end drag cleanly.
        let up_dragging = Rc::clone(&state.dragging);
        let up_last = Rc::clone(&state.last_emitted);
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture
                && event.button == MouseButton::Left
                && up_dragging.get()
            {
                up_dragging.set(false);
                up_last.set(None);
                cx.stop_propagation();
                window.refresh();
            }
        });
    }
}

/// Sleek continuous `6px` rounded bar slider with floating `14px` (`16px` on hover/drag) thumb.
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    normalized: f32,
    disabled: bool,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_pick: SliderPickHandler,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
    #[cfg(test)]
    test_bounds: Option<Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>>,
}

impl Slider {
    /// Creates a continuous fill slider with normalized value `0.0..=1.0`.
    pub fn new(
        id: impl Into<ElementId>,
        normalized: f32,
        theme: &ComponentTheme,
        on_pick: SliderPickHandler,
    ) -> Self {
        Self {
            id: id.into(),
            normalized,
            disabled: false,
            theme: *theme,
            motion: None,
            on_pick,
            a11y: A11yProps::new().role(ComponentA11yRole::Region),
            focus_handle: None,
            #[cfg(test)]
            test_bounds: None,
        }
    }

    #[cfg(test)]
    fn with_bounds_probe(mut self, probe: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>) -> Self {
        self.test_bounds = Some(probe);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn focus_ring(mut self, focused: bool) -> Self {
        self.a11y.focus_ring = focused;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }
}

impl FocusableControl for Slider {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        props.disabled = self.disabled;
        props
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let disabled = self.disabled;
        let normalized = self.normalized.clamp(0.0, 1.0);
        let show_focus_ring = !disabled
            && (self.a11y.focus_ring
                || self
                    .focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let wrap_id = element_group_name("slider-wrap", &self.id);
        let key_pick = Rc::clone(&self.on_pick);

        div()
            .id(wrap_id)
            .role(Role::Slider)
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(1.0)
            .aria_numeric_value(f64::from(normalized))
            .aria_numeric_value_step(0.05)
            .relative()
            .when_some(self.a11y.label, StatefulInteractiveElement::aria_label)
            .w_full()
            .flex_1()
            .min_w(ui_rem(48.0))
            .h(ui_rem(22.0))
            .min_h(ui_rem(22.0))
            .max_h(ui_rem(22.0))
            .px(ui_rem(8.0))
            .rounded(ui_rem(self.theme.radius_sm))
            .flex()
            .items_center()
            .when(show_focus_ring, |d| {
                apply_inset_focus_ring(
                    d,
                    true,
                    self.theme.radius_sm,
                    &self.theme,
                    self.theme.surface,
                )
            })
            .when_some(self.focus_handle, |d, fh| {
                d.track_focus(&fh)
                    .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                        if disabled {
                            return;
                        }
                        if let Some(dir) =
                            roving_direction_for_key(&ev.keystroke, RovingOrientation::Both)
                        {
                            let next = match dir {
                                RovingDirection::Prev => (normalized - 0.05).clamp(0.0, 1.0),
                                RovingDirection::Next => (normalized + 0.05).clamp(0.0, 1.0),
                                RovingDirection::First => 0.0,
                                RovingDirection::Last => 1.0,
                            };
                            cx.stop_propagation();
                            key_pick(next, window, cx);
                        }
                    })
            })
            .child(SliderTrackElement {
                id: self.id,
                normalized: self.normalized,
                disabled: self.disabled,
                theme: self.theme,
                policy,
                mode: SliderVisualMode::Fill,
                on_pick: self.on_pick,
                #[cfg(test)]
                test_bounds: self.test_bounds,
            })
    }
}

/// Sleek continuous `6px` rounded color-spectrum gradient slider using pure GPUI [`Hsla`] stops.
#[derive(IntoElement)]
pub struct GradientSlider {
    id: ElementId,
    normalized: f32,
    thumb_color: Hsla,
    stops: Vec<Hsla>,
    disabled: bool,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_pick: SliderPickHandler,
}

impl GradientSlider {
    /// Default visual segment count matching smooth spectrum rendering.
    pub const DEFAULT_STOPS: usize = 32;

    /// Creates a gradient slider from pre-sampled `Hsla` color stops.
    pub fn new(
        id: impl Into<ElementId>,
        normalized: f32,
        thumb_color: Hsla,
        stops: Vec<Hsla>,
        theme: &ComponentTheme,
        on_pick: SliderPickHandler,
    ) -> Self {
        Self {
            id: id.into(),
            normalized,
            thumb_color,
            stops,
            disabled: false,
            theme: *theme,
            motion: None,
            on_pick,
        }
    }

    /// Creates a 32-stop gradient slider by sampling `sample_stop(t)` across `0.0..=1.0`.
    pub fn from_sampler(
        id: impl Into<ElementId>,
        normalized: f32,
        thumb_color: Hsla,
        sample_stop: impl Fn(f32) -> Hsla,
        theme: &ComponentTheme,
        on_pick: SliderPickHandler,
    ) -> Self {
        let count = Self::DEFAULT_STOPS;
        let stops = (0..count)
            .map(|idx| sample_stop(idx as f32 / (count - 1) as f32))
            .collect();
        Self::new(id, normalized, thumb_color, stops, theme, on_pick)
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }
}

impl RenderOnce for GradientSlider {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        div()
            .w_full()
            .flex_1()
            .min_w(ui_rem(48.0))
            .h(ui_rem(22.0))
            .min_h(ui_rem(22.0))
            .max_h(ui_rem(22.0))
            .px(ui_rem(8.0))
            .flex()
            .items_center()
            .child(SliderTrackElement {
                id: self.id,
                normalized: self.normalized,
                disabled: self.disabled,
                theme: self.theme,
                policy,
                mode: SliderVisualMode::Gradient {
                    stops: self.stops,
                    thumb_color: self.thumb_color,
                },
                on_pick: self.on_pick,
                #[cfg(test)]
                test_bounds: None,
            })
    }
}

/// Compact `[-]` / value / `[+]` numeric stepper built on [`IconButton`].
#[derive(IntoElement)]
pub struct NumericStepper {
    id: ElementId,
    value_label: SharedString,
    minus_icon: IconSource,
    plus_icon: IconSource,
    theme: ComponentTheme,
    size: ControlSize,
    can_decrement: bool,
    can_increment: bool,
    disabled: bool,
    min_value_width: f32,
    dec_tooltip: Option<SharedString>,
    inc_tooltip: Option<SharedString>,
    motion: Option<MotionPolicy>,
    on_decrement: Option<ClickHandler>,
    on_increment: Option<ClickHandler>,
}

impl NumericStepper {
    pub fn new(
        id: impl Into<ElementId>,
        value_label: impl Into<SharedString>,
        minus_icon: impl Into<IconSource>,
        plus_icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value_label: value_label.into(),
            minus_icon: minus_icon.into(),
            plus_icon: plus_icon.into(),
            theme: *theme,
            size: ControlSize::Sm,
            can_decrement: true,
            can_increment: true,
            disabled: false,
            min_value_width: 44.0,
            dec_tooltip: None,
            inc_tooltip: None,
            motion: None,
            on_decrement: None,
            on_increment: None,
        }
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn can_decrement(mut self, can: bool) -> Self {
        self.can_decrement = can;
        self
    }

    pub fn can_increment(mut self, can: bool) -> Self {
        self.can_increment = can;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn min_value_width(mut self, width_px: f32) -> Self {
        self.min_value_width = width_px;
        self
    }

    pub fn tooltips(mut self, dec: impl Into<SharedString>, inc: impl Into<SharedString>) -> Self {
        self.dec_tooltip = Some(dec.into());
        self.inc_tooltip = Some(inc.into());
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_decrement(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_decrement = Some(Rc::new(handler));
        self
    }

    pub fn on_increment(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_increment = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for NumericStepper {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let ctrl = self.theme.metrics.control(self.size);
        let outer_h = ctrl.height;
        let inner_pad = if outer_h <= 20.0 { 1.5 } else { 2.0 };
        let btn_size = (outer_h - 2.0 * inner_pad - 2.0).max(12.0);
        let icon_size = (self.size.icon_size_px() - 2.0).max(11.0);

        let dec_id = element_group_name("stepper-dec", &self.id);
        let inc_id = element_group_name("stepper-inc", &self.id);

        let mut dec = IconButton::new(dec_id, self.minus_icon, &self.theme)
            .variant(ButtonVariant::Ghost)
            .box_size(btn_size)
            .icon_size(icon_size)
            .radius(self.theme.radius_xs)
            .disabled(self.disabled || !self.can_decrement)
            .motion(policy);
        if let Some(tip) = self.dec_tooltip {
            dec = dec.tooltip(tip);
        }
        if let Some(handler) = self.on_decrement {
            dec = dec.on_click(move |w, cx| handler(w, cx));
        }

        let mut inc = IconButton::new(inc_id, self.plus_icon, &self.theme)
            .variant(ButtonVariant::Ghost)
            .box_size(btn_size)
            .icon_size(icon_size)
            .radius(self.theme.radius_xs)
            .disabled(self.disabled || !self.can_increment)
            .motion(policy);
        if let Some(tip) = self.inc_tooltip {
            inc = inc.tooltip(tip);
        }
        if let Some(handler) = self.on_increment {
            inc = inc.on_click(move |w, cx| handler(w, cx));
        }

        div()
            .id(self.id)
            .h(ui_rem(outer_h))
            .flex_shrink_0()
            .p(ui_rem(inner_pad))
            .rounded(ui_rem(ctrl.radius))
            .bg(self.theme.control_bg)
            .border_1()
            .border_color(self.theme.border_subtle)
            .flex()
            .items_center()
            .gap(ui_rem(2.0))
            .child(dec)
            .child(
                div()
                    .min_w(ui_rem(self.min_value_width))
                    .px(ui_rem(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .text_size(ui_rem(self.size.font_size_px()))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if self.disabled {
                        self.theme.disabled_text()
                    } else {
                        self.theme.text
                    })
                    .child(self.value_label),
            )
            .child(inc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_slider_position_maps_and_clamps() {
        let bounds = Bounds::new(point(px(100.0), px(20.0)), size(px(200.0), px(22.0)));
        assert_eq!(normalized_slider_position(px(100.0), bounds), 0.0);
        assert_eq!(normalized_slider_position(px(200.0), bounds), 0.5);
        assert_eq!(normalized_slider_position(px(300.0), bounds), 1.0);
        assert_eq!(normalized_slider_position(px(40.0), bounds), 0.0);
        assert_eq!(normalized_slider_position(px(420.0), bounds), 1.0);
    }

    #[test]
    fn normalized_slider_position_handles_degenerate_inputs() {
        let zero = Bounds::new(point(px(50.0), px(0.0)), size(px(0.0), px(22.0)));
        assert_eq!(normalized_slider_position(px(50.0), zero), 0.0);
        let neg = Bounds::new(point(px(50.0), px(0.0)), size(px(-10.0), px(22.0)));
        assert_eq!(normalized_slider_position(px(60.0), neg), 0.0);
        let valid = Bounds::new(point(px(50.0), px(0.0)), size(px(100.0), px(22.0)));
        assert_eq!(normalized_slider_position(px(f32::NAN), valid), 0.0);
    }

    #[test]
    fn slider_hit_bounds_expands_horizontally_only() {
        let track = Bounds::new(point(px(100.0), px(20.0)), size(px(200.0), px(22.0)));
        let hit = slider_hit_bounds(track);
        assert_eq!(hit.origin.x, px(100.0 - SLIDER_THUMB_HIT_SLOP_PX));
        assert_eq!(hit.origin.y, track.origin.y);
        assert_eq!(hit.size.width, px(200.0 + SLIDER_THUMB_HIT_SLOP_PX * 2.0));
        assert_eq!(hit.size.height, track.size.height);
    }

    #[gpui_kit::test]
    fn slider_lays_out_with_22px_height_and_positive_width_in_row_and_col(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext as _, Context, Render, div};
        use std::cell::RefCell;

        struct SliderLayoutHarness {
            row_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            col_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for SliderLayoutHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = ComponentTheme::dark_default();
                let policy = MotionPolicy::instant();
                let pick: SliderPickHandler = Rc::new(|_, _, _| {});

                div()
                    .w(ui_rem(320.0))
                    .h(ui_rem(240.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(12.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ui_rem(6.0))
                            .child(div().w(ui_rem(22.0)).h(ui_rem(22.0)).flex_shrink_0())
                            .child(
                                Slider::new("sl-row", 0.5, &theme, Rc::clone(&pick))
                                    .motion(policy)
                                    .with_bounds_probe(Rc::clone(&self.row_bounds)),
                            )
                            .child(div().w(ui_rem(22.0)).h(ui_rem(22.0)).flex_shrink_0()),
                    )
                    .child(
                        div().w_full().flex().flex_col().gap(ui_rem(6.0)).child(
                            Slider::new("sl-col", 0.5, &theme, pick)
                                .motion(policy)
                                .with_bounds_probe(Rc::clone(&self.col_bounds)),
                        ),
                    )
            }
        }

        let row_bounds = Rc::new(RefCell::new(None));
        let col_bounds = Rc::new(RefCell::new(None));
        let win = cx.open_window(size(px(360.0), px(280.0)), {
            let (r, c) = (Rc::clone(&row_bounds), Rc::clone(&col_bounds));
            move |_, _| SliderLayoutHarness {
                row_bounds: r,
                col_bounds: c,
            }
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let rb = row_bounds.borrow().expect("row slider should prepaint");
        let cb = col_bounds.borrow().expect("col slider should prepaint");

        assert!(
            (f32::from(rb.size.height) - 22.0).abs() < 0.5,
            "row slider height must be 22px, got {}",
            f32::from(rb.size.height)
        );
        assert!(
            f32::from(rb.size.width) > 200.0,
            "row slider width must expand cleanly, got {}",
            f32::from(rb.size.width)
        );
        assert!(
            (f32::from(cb.size.height) - 22.0).abs() < 0.5,
            "col slider height must be 22px, got {}",
            f32::from(cb.size.height)
        );
        assert!(
            f32::from(cb.size.width) > 250.0,
            "col slider width must fill column, got {}",
            f32::from(cb.size.width)
        );
    }
}
