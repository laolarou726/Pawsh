//! Runtime motion policy resolved from [`MotionSettings`] and OS reduced-motion state.
//!
//! [`MotionPolicy`] is `Copy`, implements [`gpui_kit::Global`], and provides zero-allocation
//! capability queries so UI components, OOBE pages, overlays, and terminal cursors adapt
//! instantaneously across `Ultra`, `Balanced`, `LowEnd`, `Minimal`, and `Off` presets.

use crate::easing::EasingCurve;
use crate::elements::PrepaintMotionElement;
use crate::presets::{PopoverEdge, TransitionPreset};
use crate::settings::{MotionPreset, MotionSettings};
use crate::tokens::MotionTokens;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, ElementId, Global, IntoElement, Styled, point, px,
};
use std::f32::consts::TAU;
use std::time::Duration;

/// ~30fps tick interval for smooth sine-breathing cursor animation.
pub const CURSOR_BREATHING_TICK: Duration = Duration::from_millis(33);
/// Low-power binary cursor blink interval when smooth breathing is disabled.
pub const CURSOR_BINARY_TICK: Duration = Duration::from_millis(530);

/// Smooth sine-eased cursor breathing opacity in `0.20..=1.0` over a `1.06s` cycle.
///
/// At `phase_secs = 0.0` (immediately after a keypress), returns `1.0` so the cursor locks
/// crisp and solid while typing and smoothly breathes when idle.
#[inline]
pub fn cursor_breathing_opacity(phase_secs: f32) -> f32 {
    const PERIOD_SECS: f32 = 1.06;
    let theta = (phase_secs.rem_euclid(PERIOD_SECS) / PERIOD_SECS) * TAU;
    let wave = f32::midpoint(1.0, theta.cos());
    let shaped = wave.powf(0.85);
    0.20 + 0.80 * shaped
}

/// Converts a non-negative `f32` count or interval to `u64` via saturating cast.
#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "callers bound v to non-negative tick counts or clamped millisecond intervals"
)]
fn f32_to_u64_nonneg(v: f32) -> u64 {
    v.max(0.0) as u64
}

/// Binary `530ms` on / `530ms` off cursor blink fallback when smooth breathing is disabled.
#[inline]
pub fn binary_cursor_blink(phase_secs: f32) -> f32 {
    const HALF_PERIOD_SECS: f32 = 0.53;
    let slot = f32_to_u64_nonneg((phase_secs.max(0.0) / HALF_PERIOD_SECS).floor());
    if slot.is_multiple_of(2) { 1.0 } else { 0.0 }
}

/// Immutable, `Copy` runtime motion policy shared via [`gpui_kit::Global`] and render views.
///
/// When `enabled == false` or `effective_reduced_motion == true` (such as [`MotionPolicy::instant`]
/// or `MotionPreset::Off`), all transitions snap instantaneously with zero animation frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionPolicy {
    /// Master switch (`false` => 0ms snaps, zero frame requests).
    pub enabled: bool,
    /// Active high-level preset (informational; granular flags below are authoritative).
    pub preset: MotionPreset,
    /// Effective reduced-motion state after combining user mode + OS reduced motion.
    pub effective_reduced_motion: bool,
    /// Duration multiplier (`0.0` when instant, else `0.25..=2.0`).
    pub duration_scale: f32,
    /// Optional redraw frame cap in FPS (`Some(30.0)` for low-end PCs, `None` = native Hz).
    pub max_fps: Option<f32>,

    // --- Pre-scaled semantic durations ---
    pub micro_duration: Duration,
    pub fast_duration: Duration,
    pub normal_duration: Duration,
    pub page_duration: Duration,
    pub popover_duration: Duration,
    pub modal_duration: Duration,
    pub panel_duration: Duration,
    pub toast_duration: Duration,
    stagger_step_ms: u16,
    stagger_max_ms: u16,

    // --- Granular motion capabilities ---
    pub springs_enabled: bool,
    pub smooth_scrolling: bool,
    pub control_transitions: bool,
    pub page_transitions: bool,
    pub page_slide_motion: bool,
    pub stagger_enabled: bool,
    pub panel_animations: bool,
    pub overlay_animations: bool,
    pub oobe_simplified: bool,
    pub animated_shadows: bool,
    pub smooth_cursor_breathing: bool,

    // --- Easing curves & cursor cadence ---
    pub cursor_tick_interval: Duration,
    pub panel_easing: EasingCurve,
    pub modal_easing: EasingCurve,
    pub control_easing: EasingCurve,
}

impl Global for MotionPolicy {}

impl Default for MotionPolicy {
    #[inline]
    fn default() -> Self {
        Self::instant()
    }
}

impl MotionPolicy {
    /// Zero-cost instant policy (`0ms` transitions, zero animation frames, `530ms` binary blink).
    #[must_use]
    pub const fn instant() -> Self {
        Self {
            enabled: false,
            preset: MotionPreset::Off,
            effective_reduced_motion: true,
            duration_scale: 0.0,
            max_fps: None,
            micro_duration: Duration::ZERO,
            fast_duration: Duration::ZERO,
            normal_duration: Duration::ZERO,
            page_duration: Duration::ZERO,
            popover_duration: Duration::ZERO,
            modal_duration: Duration::ZERO,
            panel_duration: Duration::ZERO,
            toast_duration: Duration::ZERO,
            stagger_step_ms: 0,
            stagger_max_ms: 0,
            springs_enabled: false,
            smooth_scrolling: false,
            control_transitions: false,
            page_transitions: false,
            page_slide_motion: false,
            stagger_enabled: false,
            panel_animations: false,
            overlay_animations: false,
            oobe_simplified: true,
            animated_shadows: false,
            smooth_cursor_breathing: false,
            cursor_tick_interval: CURSOR_BINARY_TICK,
            panel_easing: EasingCurve::Linear,
            modal_easing: EasingCurve::Linear,
            control_easing: EasingCurve::Linear,
        }
    }

    /// Resolves a runtime [`MotionPolicy`] from [`MotionSettings`] and OS `reduce_motion` state.
    #[must_use]
    pub fn from_settings(settings: &MotionSettings, os_reduce_motion: bool) -> Self {
        let cfg = settings.clamped();
        if cfg.is_reduced_motion(os_reduce_motion) {
            return Self::instant();
        }

        let scale = cfg.duration_scale;
        let tokens = MotionTokens::DEFAULT;
        let scale_dur = |d: Duration| scale_duration_raw(d, scale);

        let max_fps = cfg.max_fps.map(f32::from);
        let cursor_tick_interval = if cfg.smooth_cursor_breathing {
            match max_fps {
                Some(fps) if fps > 0.0 => {
                    let cap_ms = f32_to_u64_nonneg((1000.0 / fps).round().clamp(33.0, 250.0));
                    Duration::from_millis(cap_ms)
                }
                _ => CURSOR_BREATHING_TICK,
            }
        } else {
            CURSOR_BINARY_TICK
        };

        let panel_duration = if cfg.panel_animations {
            scale_dur(tokens.panel)
        } else {
            Duration::ZERO
        };
        let modal_duration = if cfg.overlay_animations {
            scale_dur(tokens.modal)
        } else {
            Duration::ZERO
        };
        let popover_duration = if cfg.overlay_animations {
            scale_dur(tokens.popover)
        } else {
            Duration::ZERO
        };
        let toast_duration = if cfg.overlay_animations {
            scale_dur(tokens.toast)
        } else {
            Duration::ZERO
        };
        let page_duration = if cfg.page_transitions {
            scale_dur(tokens.page)
        } else {
            Duration::ZERO
        };
        let (stagger_step_ms, stagger_max_ms) = if cfg.stagger_enabled {
            (
                u16::try_from(scale_dur(tokens.stagger_step).as_millis()).unwrap_or(u16::MAX),
                u16::try_from(scale_dur(tokens.stagger_max).as_millis()).unwrap_or(u16::MAX),
            )
        } else {
            (0, 0)
        };

        Self {
            enabled: true,
            preset: cfg.matched_preset().unwrap_or(cfg.preset),
            effective_reduced_motion: false,
            duration_scale: scale,
            max_fps,
            micro_duration: scale_dur(tokens.micro),
            fast_duration: scale_dur(tokens.fast),
            normal_duration: scale_dur(tokens.normal),
            page_duration,
            popover_duration,
            modal_duration,
            panel_duration,
            toast_duration,
            stagger_step_ms,
            stagger_max_ms,
            springs_enabled: cfg.springs_enabled,
            smooth_scrolling: cfg.smooth_scrolling,
            control_transitions: cfg.control_transitions,
            page_transitions: cfg.page_transitions,
            page_slide_motion: cfg.page_transitions && cfg.page_slide_motion,
            stagger_enabled: cfg.stagger_enabled,
            panel_animations: cfg.panel_animations,
            overlay_animations: cfg.overlay_animations,
            oobe_simplified: cfg.oobe_simplified,
            animated_shadows: cfg.animated_shadows,
            smooth_cursor_breathing: cfg.smooth_cursor_breathing,
            cursor_tick_interval,
            panel_easing: EasingCurve::EaseOutCubic,
            modal_easing: EasingCurve::EaseOutQuint,
            control_easing: EasingCurve::EaseOutQuart,
        }
    }

    /// Convenience constructor for the `Ultra` preset (assuming OS reduced motion is off).
    #[must_use]
    pub fn ultra() -> Self {
        Self::from_settings(&MotionSettings::from_preset(MotionPreset::Ultra), false)
    }

    /// Convenience constructor for the default `Balanced` preset.
    #[must_use]
    pub fn balanced() -> Self {
        Self::from_settings(&MotionSettings::from_preset(MotionPreset::Balanced), false)
    }

    /// Convenience constructor for the `LowEnd` PC preset.
    #[must_use]
    pub fn low_end() -> Self {
        Self::from_settings(&MotionSettings::from_preset(MotionPreset::LowEnd), false)
    }

    /// Convenience constructor for the `Minimal` preset.
    #[must_use]
    pub fn minimal() -> Self {
        Self::from_settings(&MotionSettings::from_preset(MotionPreset::Minimal), false)
    }

    /// Reads the active [`MotionPolicy`] from GPUI's global context, falling back to
    /// [`Self::instant`] if unset or if [`App::reduce_motion`] is active.
    #[inline]
    #[must_use]
    pub fn from_cx(cx: &App) -> Self {
        if cx.reduce_motion() {
            return Self::instant();
        }
        cx.try_global::<Self>()
            .copied()
            .unwrap_or_else(Self::instant)
    }

    /// Scales a base [`Duration`] by this policy's `duration_scale`, returning `Duration::ZERO`
    /// when motion is disabled or reduced.
    #[inline]
    #[must_use]
    pub fn scale_duration(&self, base: Duration) -> Duration {
        if !self.enabled || self.effective_reduced_motion || base.is_zero() {
            return Duration::ZERO;
        }
        scale_duration_raw(base, self.duration_scale)
    }

    /// Per-item stagger increment duration (`Duration::ZERO` when stagger is disabled).
    #[inline]
    #[must_use]
    pub const fn stagger_step(&self) -> Duration {
        Duration::from_millis(self.stagger_step_ms as u64)
    }

    /// Hard cap on total stagger delay (`Duration::ZERO` when stagger is disabled).
    #[inline]
    #[must_use]
    pub const fn stagger_max(&self) -> Duration {
        Duration::from_millis(self.stagger_max_ms as u64)
    }

    /// Computes a clamped stagger delay for child `index`, returning `Duration::ZERO` when
    /// stagger is disabled.
    #[inline]
    #[must_use]
    pub fn stagger_delay(&self, index: usize) -> Duration {
        if !self.allows_stagger() || index == 0 || self.stagger_step_ms == 0 {
            return Duration::ZERO;
        }
        let step_ms = u64::from(self.stagger_step_ms);
        let max_ms = u64::from(self.stagger_max_ms);
        let raw_ms = step_ms.saturating_mul(index as u64).min(max_ms);
        Duration::from_millis(raw_ms)
    }

    /// Returns `true` when interactive controls (toggles, segmented pills, tabs, buttons) should animate.
    #[inline]
    #[must_use]
    pub const fn should_animate_control(&self) -> bool {
        self.enabled && !self.effective_reduced_motion && self.control_transitions
    }

    /// Returns `true` when page/step/category transitions should animate (fade or slide).
    #[inline]
    #[must_use]
    pub const fn should_animate_page(&self) -> bool {
        self.enabled && !self.effective_reduced_motion && self.page_transitions
    }

    /// Returns `true` when OOBE step switches should include directional horizontal slide travel.
    #[inline]
    #[must_use]
    pub const fn should_animate_oobe_slide(&self) -> bool {
        self.should_animate_page() && self.page_slide_motion && !self.oobe_simplified
    }

    /// Returns `true` when modals, popovers, and toasts should animate on enter/exit.
    #[inline]
    #[must_use]
    pub const fn should_animate_overlay(&self) -> bool {
        self.enabled && !self.effective_reduced_motion && self.overlay_animations
    }

    /// Returns `true` when docked sidebars and right drawers should glide instead of snapping.
    #[inline]
    #[must_use]
    pub const fn should_animate_panel(&self) -> bool {
        self.enabled && !self.effective_reduced_motion && self.panel_animations
    }

    /// Returns `true` when analytic velocity-preserving springs are enabled.
    #[inline]
    #[must_use]
    pub const fn allows_springs(&self) -> bool {
        self.enabled && !self.effective_reduced_motion && self.springs_enabled
    }

    /// Returns `true` when smooth scroll interpolation is enabled.
    #[inline]
    #[must_use]
    pub const fn allows_smooth_scrolling(&self) -> bool {
        self.enabled && !self.effective_reduced_motion && self.smooth_scrolling
    }

    /// Returns `true` when staggered child reveal choreography is enabled.
    #[inline]
    #[must_use]
    pub const fn allows_stagger(&self) -> bool {
        self.enabled && !self.effective_reduced_motion && self.stagger_enabled
    }

    /// Returns `true` when OOBE should run staggered child reveals.
    #[inline]
    #[must_use]
    pub const fn allows_oobe_stagger(&self) -> bool {
        self.allows_stagger() && !self.oobe_simplified
    }

    /// Returns `true` when animated blurred box shadows are allowed.
    #[inline]
    #[must_use]
    pub const fn allows_animated_shadows(&self) -> bool {
        self.enabled && !self.effective_reduced_motion && self.animated_shadows
    }

    /// Returns `true` when high-frequency smooth cursor breathing (`SmoothFade`/`Pulse`) is allowed.
    #[inline]
    #[must_use]
    pub const fn allows_smooth_cursor(&self) -> bool {
        self.enabled && !self.effective_reduced_motion && self.smooth_cursor_breathing
    }

    /// Optional minimum interval (milliseconds) for terminal cursor repaint ticks under FPS caps.
    #[inline]
    #[must_use]
    pub fn cursor_tick_cap_ms(&self) -> Option<u64> {
        self.max_fps
            .filter(|fps| fps.is_finite() && *fps > 0.0)
            .map(|fps| f32_to_u64_nonneg((1000.0 / fps).round().clamp(16.0, 250.0)))
    }

    /// Effective directional slide travel distance in logical pixels (`0.0` when slide motion is off).
    #[inline]
    #[must_use]
    pub fn page_slide_px(&self, base_px: f32) -> f32 {
        if self.should_animate_page() && self.page_slide_motion {
            base_px
        } else {
            0.0
        }
    }

    /// Configured animation redraw FPS cap (`None` = native display refresh).
    #[inline]
    #[must_use]
    pub const fn max_fps(&self) -> Option<f32> {
        self.max_fps
    }

    /// Frame interval corresponding to [`Self::max_fps`], if capped.
    #[inline]
    #[must_use]
    pub fn frame_interval(&self) -> Option<Duration> {
        self.max_fps
            .filter(|fps| fps.is_finite() && *fps > 0.0)
            .map(|fps| Duration::from_secs_f32(1.0 / fps))
    }

    /// Returns `true` when reduced motion is effectively active.
    #[inline]
    #[must_use]
    pub const fn effective_reduced_motion(&self) -> bool {
        self.effective_reduced_motion
    }

    /// Configures a GPUI [`Animation`] with this policy's `max_fps` cap (if any) and `easing`.
    #[inline]
    #[must_use]
    pub fn build_animation(&self, duration: Duration, easing: EasingCurve) -> Animation {
        let mut anim = Animation::new(duration).with_easing(easing.as_fn());
        if let Some(fps) = self.max_fps
            && fps.is_finite()
            && fps > 0.0
        {
            anim = anim.with_max_fps(fps);
        }
        anim
    }

    /// Evaluates cursor opacity in `0.0..=1.0` for `phase_secs` elapsed since the last keypress.
    #[inline]
    #[must_use]
    pub fn cursor_opacity_at(&self, phase_secs: f32, reduce_motion: bool) -> f32 {
        if reduce_motion || self.effective_reduced_motion {
            return 1.0;
        }
        if self.allows_smooth_cursor() {
            cursor_breathing_opacity(phase_secs)
        } else {
            binary_cursor_blink(phase_secs)
        }
    }

    /// Zero-reflow modal entrance wrapper (uses prepaint offset + opacity; zero layout shift).
    pub fn wrap_modal_enter<E: Styled + IntoElement + 'static>(
        &self,
        id: impl Into<ElementId>,
        reduce_motion: bool,
        element: E,
    ) -> AnyElement {
        if reduce_motion || !self.should_animate_overlay() || self.modal_duration.is_zero() {
            return element.into_any_element();
        }
        let travel_y = if self.page_slide_motion {
            MotionTokens::DEFAULT.slide_md
        } else {
            0.0
        };
        let anim = self.build_animation(self.modal_duration, self.modal_easing);
        PrepaintMotionElement::new(element, point(px(0.0), px(0.0)), false)
            .with_animation(id, anim, move |el, t| {
                let offset_y = (1.0 - t) * travel_y;
                el.with_offset(point(px(0.0), px(offset_y)))
                    .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
            })
            .into_any_element()
    }

    /// Zero-reflow popover entrance wrapper anchored to the bottom edge (slides up gently).
    ///
    /// For top/left/right anchored popovers, prefer [`Self::wrap_popover_enter_from`] or
    /// [`crate::MotionExt::motion_enter`] with [`TransitionPreset::PopoverEnter`].
    pub fn wrap_popover_enter<E: Styled + IntoElement + 'static>(
        &self,
        id: impl Into<ElementId>,
        reduce_motion: bool,
        element: E,
    ) -> AnyElement {
        self.wrap_popover_enter_from(id, PopoverEdge::Bottom, reduce_motion, element)
    }

    /// Zero-reflow directional popover entrance wrapper anchored to `edge`.
    pub fn wrap_popover_enter_from<E: Styled + IntoElement + 'static>(
        &self,
        id: impl Into<ElementId>,
        edge: PopoverEdge,
        reduce_motion: bool,
        element: E,
    ) -> AnyElement {
        if reduce_motion || !self.should_animate_overlay() || self.popover_duration.is_zero() {
            return element.into_any_element();
        }
        let travel = if self.page_slide_motion {
            MotionTokens::DEFAULT.slide_sm
        } else {
            0.0
        };
        let (dx, dy) = edge.enter_offset(travel);
        let anim = self.build_animation(self.popover_duration, self.panel_easing);
        PrepaintMotionElement::new(element, point(px(0.0), px(0.0)), false)
            .with_animation(id, anim, move |el, t| {
                let inv = 1.0 - t;
                el.with_offset(point(px(dx * inv), px(dy * inv)))
                    .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
            })
            .into_any_element()
    }

    /// Wraps an element in a smooth policy-aware opacity fade-in.
    pub fn wrap_fade_in<E: Styled + IntoElement + 'static>(
        &self,
        id: impl Into<ElementId>,
        duration: Duration,
        reduce_motion: bool,
        element: E,
    ) -> AnyElement {
        if reduce_motion || !self.enabled || self.effective_reduced_motion || duration.is_zero() {
            return element.into_any_element();
        }
        let anim = self.build_animation(duration, self.panel_easing);
        element
            .with_animation(id, anim, |el, t| el.opacity(t.clamp(0.0, 1.0)))
            .into_any_element()
    }

    /// Applies any [`TransitionPreset`] cleanly using this policy (zero layout shift).
    pub fn wrap_transition<E: Styled + IntoElement + 'static>(
        &self,
        id: impl Into<ElementId>,
        preset: TransitionPreset,
        element: E,
    ) -> AnyElement {
        crate::presets::apply_transition_preset(id, self, preset, element)
    }
}

#[inline]
fn scale_duration_raw(base: Duration, scale: f32) -> Duration {
    if base.is_zero() || !scale.is_finite() || scale <= 0.0 {
        return Duration::ZERO;
    }
    Duration::from_secs_f64((base.as_secs_f64() * f64::from(scale)).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instant_policy_disables_all_motion_and_snaps_cursor() {
        let p = MotionPolicy::instant();
        assert!(!p.enabled);
        assert!(p.effective_reduced_motion());
        assert!(p.panel_duration.is_zero());
        assert!(p.modal_duration.is_zero());
        assert!(!p.should_animate_control());
        assert!(!p.should_animate_page());
        assert!(!p.should_animate_oobe_slide());
        assert!(!p.should_animate_overlay());
        assert!(!p.should_animate_panel());
        assert!(!p.allows_springs());
        assert!(!p.allows_smooth_scrolling());
        assert!(!p.allows_stagger());
        assert!(!p.allows_animated_shadows());
        assert!(!p.allows_smooth_cursor());
        assert_eq!(p.page_slide_px(28.0), 0.0);
        assert_eq!(p.stagger_delay(3), Duration::ZERO);
        assert_eq!(p.cursor_opacity_at(0.53, false), 1.0);
    }

    #[test]
    fn low_end_policy_caps_fps_disables_springs_slides_stagger_and_shadows() {
        let p = MotionPolicy::low_end();
        assert!(p.enabled);
        assert!(!p.effective_reduced_motion());
        assert_eq!(p.max_fps(), Some(30.0));
        assert_eq!(p.cursor_tick_cap_ms(), Some(33));
        assert!(!p.allows_springs());
        assert!(!p.allows_smooth_scrolling());
        assert!(!p.should_animate_control());
        assert!(p.should_animate_page());
        assert!(!p.should_animate_oobe_slide());
        assert!(p.should_animate_overlay());
        assert!(!p.should_animate_panel());
        assert!(!p.allows_stagger());
        assert!(!p.allows_animated_shadows());
        assert!(!p.allows_smooth_cursor());
        assert_eq!(p.page_slide_px(28.0), 0.0);
        assert!(p.panel_duration.is_zero());
        assert!(!p.modal_duration.is_zero());
        assert_eq!(p.cursor_tick_interval, CURSOR_BINARY_TICK);
    }

    #[test]
    fn ultra_and_balanced_honor_os_reduce_motion_according_to_mode() {
        let ultra = MotionSettings::from_preset(MotionPreset::Ultra);
        let p_normal = MotionPolicy::from_settings(&ultra, false);
        assert!(p_normal.enabled);
        assert!(p_normal.allows_springs());
        assert!(p_normal.allows_smooth_scrolling());
        assert!(p_normal.should_animate_oobe_slide());
        assert!(p_normal.allows_stagger());
        assert_eq!(p_normal.page_slide_px(28.0), 28.0);
        assert!(p_normal.stagger_delay(2) > Duration::ZERO);
        assert!(p_normal.stagger_delay(50) <= p_normal.stagger_max());
        assert!(size_of::<MotionPolicy>() <= 240);

        // FollowSystem + OS reduced motion => instant.
        let p_os_reduced = MotionPolicy::from_settings(&ultra, true);
        assert!(!p_os_reduced.enabled);
        assert!(p_os_reduced.effective_reduced_motion());
        assert!(!p_os_reduced.allows_smooth_scrolling());

        // Balanced enables smooth scrolling; Minimal disables it.
        assert!(MotionPolicy::balanced().allows_smooth_scrolling());
        assert!(!MotionPolicy::minimal().allows_smooth_scrolling());

        // IgnoreSystem + OS reduced motion => stays enabled.
        let mut ignore = ultra;
        ignore.reduced_motion_mode = crate::ReducedMotionMode::IgnoreSystem;
        let p_ignored = MotionPolicy::from_settings(&ignore, true);
        assert!(p_ignored.enabled);
        assert!(!p_ignored.effective_reduced_motion());
    }
}
