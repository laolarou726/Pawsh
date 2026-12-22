//! Zero-reflow transition presets and the ergonomic [`MotionExt`] element extension trait.

use crate::easing::EasingCurve;
use crate::elements::{
    MotionChannel, MotionValueElement, PrepaintMotionElement, with_motion_value,
};
use crate::policy::MotionPolicy;
use crate::spring::SpringPreset;
use crate::tokens::MotionTokens;
use gpui_kit::{
    AnimationExt, AnyElement, ElementId, IntoElement, Pixels, Point, Styled, point, px,
};
use std::time::Duration;

/// Directional travel axis hint for sequential page/step transitions (OOBE, Settings tabs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TransitionDirection {
    /// Moving forward (e.g. Step 1 -> Step 2, top tab -> lower tab).
    Forward,
    /// Moving backward (e.g. Step 2 -> Step 1, lower tab -> upper tab).
    Backward,
    /// Non-directional / initial mount.
    #[default]
    Neutral,
}

impl TransitionDirection {
    /// Signed scalar (`+1.0` forward, `-1.0` backward, `0.0` neutral).
    #[inline]
    #[must_use]
    pub const fn sign(self) -> f32 {
        match self {
            Self::Forward => 1.0,
            Self::Backward => -1.0,
            Self::Neutral => 0.0,
        }
    }

    /// Computes direction from `(from_index, to_index)`.
    #[inline]
    #[must_use]
    pub const fn from_indices(from: usize, to: usize) -> Self {
        if to > from {
            Self::Forward
        } else if to < from {
            Self::Backward
        } else {
            Self::Neutral
        }
    }
}

/// Anchor edge of a floating popover, determining its natural entrance slide vector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PopoverEdge {
    /// Anchored beneath a top trigger (e.g. titlebar Local Profiles) -> slides downward.
    Top,
    /// Anchored above a bottom trigger (e.g. status bar Theme/Acrylic) -> slides upward.
    #[default]
    Bottom,
    /// Anchored to the right of a left trigger -> slides right.
    Left,
    /// Anchored to the left of a right trigger -> slides left.
    Right,
}

impl PopoverEdge {
    /// Returns the starting `(dx, dy)` prepaint offset in logical pixels for an entrance reveal.
    #[inline]
    #[must_use]
    pub const fn enter_offset(self, travel: f32) -> (f32, f32) {
        match self {
            Self::Top => (0.0, -travel),
            Self::Bottom => (0.0, travel),
            Self::Left => (-travel, 0.0),
            Self::Right => (travel, 0.0),
        }
    }
}

/// High-level, zero-reflow entrance transition presets driven by [`MotionPolicy`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransitionPreset {
    /// Crisp opacity fade over `policy.fast_duration`.
    Fade,
    /// Opacity fade + prepaint `(dx, dy)` settle over `policy.normal_duration`.
    Slide { dx: f32, dy: f32 },
    /// Centered modal entrance (opacity + gentle upward settle).
    ModalEnter,
    /// Floating popover entrance anchored to `edge`.
    PopoverEnter { edge: PopoverEdge },
    /// Toast notification entrance (opacity + subtle slide).
    ToastEnter,
    /// Newly added tab pill entrance.
    TabEnter,
    /// Directional page/step entrance (horizontal slide + fade, degrading to fade on Low-End).
    PageEnter { direction: TransitionDirection },
    /// Staggered child reveal (Phase 0 delay + Phase 1 fade & subtle vertical settle).
    StaggerItem { index: usize, dy: f32 },
}

/// Applies a [`TransitionPreset`] to `element` respecting `policy`, with zero layout reflow and
/// zero frame requests when disabled.
pub fn apply_transition_preset<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    policy: &MotionPolicy,
    preset: TransitionPreset,
    element: E,
) -> AnyElement {
    if !policy.enabled || policy.effective_reduced_motion {
        return element.into_any_element();
    }

    let tokens = MotionTokens::DEFAULT;
    match preset {
        TransitionPreset::Fade => {
            if policy.fast_duration.is_zero() {
                return element.into_any_element();
            }
            let anim = policy.build_animation(policy.fast_duration, policy.panel_easing);
            element
                .with_animation(id, anim, |el, t| el.opacity(t.clamp(0.0, 1.0)))
                .into_any_element()
        }
        TransitionPreset::Slide { dx, dy } => {
            if policy.normal_duration.is_zero() {
                return element.into_any_element();
            }
            let (eff_dx, eff_dy) = if policy.page_slide_motion {
                (dx, dy)
            } else {
                (0.0, 0.0)
            };
            let anim = policy.build_animation(policy.normal_duration, EasingCurve::EaseOutCubic);
            PrepaintMotionElement::new(element, point(px(0.0), px(0.0)), false)
                .with_animation(id, anim, move |el, t| {
                    let inv = 1.0 - t;
                    el.with_offset(point(px(eff_dx * inv), px(eff_dy * inv)))
                        .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
                })
                .into_any_element()
        }
        TransitionPreset::ModalEnter => policy.wrap_modal_enter(id, false, element),
        TransitionPreset::PopoverEnter { edge } => {
            policy.wrap_popover_enter_from(id, edge, false, element)
        }
        TransitionPreset::ToastEnter => {
            if !policy.should_animate_overlay() || policy.toast_duration.is_zero() {
                return element.into_any_element();
            }
            let dy = if policy.page_slide_motion {
                tokens.slide_md
            } else {
                0.0
            };
            let anim = policy.build_animation(policy.toast_duration, policy.modal_easing);
            PrepaintMotionElement::new(element, point(px(0.0), px(0.0)), false)
                .with_animation(id, anim, move |el, t| {
                    let inv = 1.0 - t;
                    el.with_offset(point(px(0.0), px(dy * inv)))
                        .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
                })
                .into_any_element()
        }
        TransitionPreset::TabEnter => {
            if !policy.should_animate_control() || policy.fast_duration.is_zero() {
                return element.into_any_element();
            }
            let dx = if policy.page_slide_motion { -6.0 } else { 0.0 };
            let anim = policy.build_animation(policy.fast_duration, policy.control_easing);
            PrepaintMotionElement::new(element, point(px(0.0), px(0.0)), false)
                .with_animation(id, anim, move |el, t| {
                    let inv = 1.0 - t;
                    el.with_offset(point(px(dx * inv), px(0.0)))
                        .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
                })
                .into_any_element()
        }
        TransitionPreset::PageEnter { direction } => {
            if !policy.should_animate_page() || policy.page_duration.is_zero() {
                return element.into_any_element();
            }
            let travel_x = policy.page_slide_px(tokens.slide_page) * direction.sign();
            let anim =
                policy.build_animation(policy.page_duration, EasingCurve::STANDARD_DECELERATE);
            PrepaintMotionElement::new(element, point(px(0.0), px(0.0)), false)
                .with_animation(id, anim, move |el, t| {
                    let inv = 1.0 - t;
                    el.with_offset(point(px(travel_x * inv), px(0.0)))
                        .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
                })
                .into_any_element()
        }
        TransitionPreset::StaggerItem { index, dy } => {
            if !policy.allows_stagger() || policy.normal_duration.is_zero() {
                return element.into_any_element();
            }
            let delay = policy.stagger_delay(index);
            let travel_y = if policy.page_slide_motion { dy } else { 0.0 };
            let enter_anim =
                policy.build_animation(policy.normal_duration, EasingCurve::EaseOutCubic);
            if delay.is_zero() {
                PrepaintMotionElement::new(element, point(px(0.0), px(0.0)), false)
                    .with_animation(id, enter_anim, move |el, t| {
                        let inv = 1.0 - t;
                        el.with_offset(point(px(0.0), px(travel_y * inv)))
                            .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
                    })
                    .into_any_element()
            } else {
                let wait_anim = policy.build_animation(delay, EasingCurve::Linear);
                PrepaintMotionElement::new(element, point(px(0.0), px(0.0)), false)
                    .with_animations(id, vec![wait_anim, enter_anim], move |el, phase_ix, t| {
                        let progress = if phase_ix == 0 { 0.0 } else { t };
                        let inv = 1.0 - progress;
                        el.with_offset(point(px(0.0), px(travel_y * inv)))
                            .map_element(|inner| inner.opacity(progress.clamp(0.0, 1.0)))
                    })
                    .into_any_element()
            }
        }
    }
}

/// Fluent motion extension trait implemented for GPUI elements.
pub trait MotionExt: Sized {
    /// Translates this element during `prepaint` by `offset` with zero Taffy layout reflow.
    fn prepaint_translate(self, offset: Point<Pixels>) -> PrepaintMotionElement<Self>
    where
        Self: IntoElement + 'static,
    {
        PrepaintMotionElement::new(self, offset, false)
    }

    /// Translates this element during `prepaint` by `offset` and clips it to its layout bounds.
    fn prepaint_clip(self, offset: Point<Pixels>) -> PrepaintMotionElement<Self>
    where
        Self: IntoElement + 'static,
    {
        PrepaintMotionElement::new(self, offset, true)
    }

    /// Wraps this element in a zero-reflow [`TransitionPreset`] respecting `policy`.
    fn motion_enter(
        self,
        id: impl Into<ElementId>,
        policy: &MotionPolicy,
        preset: TransitionPreset,
    ) -> AnyElement
    where
        Self: Styled + IntoElement + 'static,
    {
        apply_transition_preset(id, policy, preset, self)
    }

    /// Wraps this element in a policy-aware staggered child entrance (`StaggerItem`).
    fn motion_stagger(
        self,
        id: impl Into<ElementId>,
        policy: &MotionPolicy,
        index: usize,
        dy: f32,
    ) -> AnyElement
    where
        Self: Styled + IntoElement + 'static,
    {
        apply_transition_preset(
            id,
            policy,
            TransitionPreset::StaggerItem { index, dy },
            self,
        )
    }

    /// Drives a retargetable per-`ElementId` animated scalar on this element (defaults to
    /// [`MotionChannel::Control`] so switches, pills, and tabs obey low-end control toggles).
    fn motion_spring_value(
        self,
        id: impl Into<ElementId>,
        target: f32,
        policy: &MotionPolicy,
        spring: SpringPreset,
        duration: Duration,
        render_fn: impl FnOnce(Self, f32) -> Self + 'static,
    ) -> MotionValueElement<Self>
    where
        Self: IntoElement + 'static,
    {
        with_motion_value(id, self, target, policy, spring, duration, render_fn)
            .channel(MotionChannel::Control)
    }
}

impl<E: IntoElement + 'static> MotionExt for E {}
