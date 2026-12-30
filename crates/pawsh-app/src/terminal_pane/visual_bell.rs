//! Motion-aware, reduced-motion-safe, and WCAG AAA High-Contrast-aware visual bell flash
//! for isolated terminal panes (`[terminal].visual_bell`).
//!
//! Renders strictly as a zero-reflow `absolute` overlay so triggering a terminal bell (`BEL` /
//! `0x07`) never resizes the terminal canvas, never triggers `SIGWINCH`, never intercepts mouse
//! events, and produces zero idle redraw wakeups once the brief pulse completes.

use gpui_kit::{
    AnyElement, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use pawsh_core::{PaneId, RgbColor, contrast_ratio};
use pawsh_motion::{MotionPolicy, ease_out_cubic};
use pawsh_ui::{ResolvedTheme, rgb_to_hsla, ui_rem};
use std::time::{Duration, Instant};

/// Base duration of the animated visual bell pulse at `duration_scale = 1.0`.
pub const VISUAL_BELL_ANIMATED_BASE_MS: u64 = 220;
/// Lower duration clamp for animated pulses (preserves perceptibility on `Minimal` preset).
pub const VISUAL_BELL_ANIMATED_MIN_MS: u64 = 90;
/// Upper duration clamp for animated pulses (prevents sluggish overhang at high duration scales).
pub const VISUAL_BELL_ANIMATED_MAX_MS: u64 = 450;
/// Fixed static perimeter highlight hold duration when reduced motion is active.
pub const VISUAL_BELL_REDUCED_MOTION_MS: u64 = 300;
/// Minimum re-trigger interval in animated mode so rapid BEL storms coalesce cleanly.
pub const VISUAL_BELL_COALESCE_MS: u64 = 45;
/// Minimum alpha threshold below which the fading bell overlay is treated as finished.
const VISUAL_BELL_EPSILON: f32 = 0.004;
/// Minimum WCAG AAA contrast ratio (`7.0:1`) enforced for High-Contrast perimeter highlights.
const WCAG_AAA_CONTRAST: f32 = 7.0;

/// Presentation mode selected for a visual bell pulse from [`MotionPolicy`] and `reduce_motion`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VisualBellMode {
    /// Smooth single monotonic ease-out pulse (zero oscillation/strobing).
    Animated,
    /// Brief static perimeter highlight with zero opacity fading, zero wash, and a single
    /// one-shot clear timer (never flickers or strobes under reduced motion).
    ReducedMotionStatic,
}

/// Timer scheduling instruction returned by [`VisualBellState::trigger`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisualBellSchedule {
    /// Spawn a single one-shot timer that clears the static border after `duration`.
    OneShot { duration: Duration, generation: u64 },
    /// Drive a self-stopping animation loop at `interval` until [`VisualBellState::advance`]
    /// returns `false`.
    Animate { interval: Duration, generation: u64 },
    /// Rapid repeat BEL within [`VISUAL_BELL_COALESCE_MS`]; keep the existing animation running.
    Coalesced,
}

/// Evaluated frame state for an active visual bell pulse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualBellFrame {
    pub mode: VisualBellMode,
    /// Normalized intensity in `(0.0, 1.0]` (`1.0` throughout [`VisualBellMode::ReducedMotionStatic`],
    /// monotonically decaying from `1.0` to `0.0` in [`VisualBellMode::Animated`]).
    pub intensity: f32,
}

/// Resolved theme, contrast, and density-aware paint specification for the visual bell overlay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualBellStyle {
    pub mode: VisualBellMode,
    pub high_contrast: bool,
    pub border_rgb: RgbColor,
    pub border_alpha: f32,
    pub border_color: Hsla,
    /// Border thickness in `100%`-scale design units (scaled via [`ui_rem`] at render time).
    pub border_width_design_px: f32,
    /// Optional subtle inner pane wash (`None` for High-Contrast themes and Reduced Motion).
    pub wash_color: Option<Hsla>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActiveVisualBell {
    started_at: Instant,
    duration: Duration,
    mode: VisualBellMode,
    generation: u64,
}

/// Per-pane state machine for visual bell feedback (`0` timers and `0` elements when idle).
#[derive(Clone, Debug, Default)]
pub struct VisualBellState {
    active: Option<ActiveVisualBell>,
    next_generation: u64,
}

impl VisualBellState {
    /// Resolves whether visual bell should animate or render a static reduced-motion border.
    #[inline]
    #[must_use]
    pub const fn resolve_mode(motion: &MotionPolicy, reduce_motion: bool) -> VisualBellMode {
        if reduce_motion || motion.effective_reduced_motion || !motion.enabled {
            VisualBellMode::ReducedMotionStatic
        } else {
            VisualBellMode::Animated
        }
    }

    /// Resolves the pulse duration for `mode` respecting `motion.duration_scale`.
    #[inline]
    #[must_use]
    pub fn resolve_duration(mode: VisualBellMode, motion: &MotionPolicy) -> Duration {
        match mode {
            VisualBellMode::ReducedMotionStatic => {
                Duration::from_millis(VISUAL_BELL_REDUCED_MOTION_MS)
            }
            VisualBellMode::Animated => {
                let scaled =
                    motion.scale_duration(Duration::from_millis(VISUAL_BELL_ANIMATED_BASE_MS));
                let min = Duration::from_millis(VISUAL_BELL_ANIMATED_MIN_MS);
                let max = Duration::from_millis(VISUAL_BELL_ANIMATED_MAX_MS);
                scaled.clamp(min, max)
            }
        }
    }

    /// Resolves the animation tick cadence respecting `motion.max_fps` (e.g. `33ms` at 30 FPS).
    #[inline]
    #[must_use]
    pub fn resolve_tick_interval(motion: &MotionPolicy) -> Duration {
        motion
            .frame_interval()
            .unwrap_or(Duration::from_millis(16))
            .clamp(Duration::from_millis(16), Duration::from_millis(66))
    }

    /// Triggers or extends a visual bell pulse at `now`, returning how the pane should schedule
    /// its timer without leaking wakeups.
    pub fn trigger(
        &mut self,
        now: Instant,
        motion: &MotionPolicy,
        reduce_motion: bool,
    ) -> VisualBellSchedule {
        let mode = Self::resolve_mode(motion, reduce_motion);
        let duration = Self::resolve_duration(mode, motion);

        if mode == VisualBellMode::Animated
            && let Some(active) = self.active
            && active.mode == VisualBellMode::Animated
            && now.saturating_duration_since(active.started_at)
                < Duration::from_millis(VISUAL_BELL_COALESCE_MS)
        {
            return VisualBellSchedule::Coalesced;
        }

        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        let generation = self.next_generation;
        self.active = Some(ActiveVisualBell {
            started_at: now,
            duration,
            mode,
            generation,
        });

        match mode {
            VisualBellMode::ReducedMotionStatic => VisualBellSchedule::OneShot {
                duration,
                generation,
            },
            VisualBellMode::Animated => VisualBellSchedule::Animate {
                interval: Self::resolve_tick_interval(motion),
                generation,
            },
        }
    }

    /// Evaluates the visual bell frame at `now`, returning `None` when idle or expired.
    #[must_use]
    pub fn frame_at(&self, now: Instant) -> Option<VisualBellFrame> {
        let active = self.active?;
        let elapsed = now.saturating_duration_since(active.started_at);
        if elapsed >= active.duration {
            return None;
        }
        match active.mode {
            VisualBellMode::ReducedMotionStatic => Some(VisualBellFrame {
                mode: VisualBellMode::ReducedMotionStatic,
                intensity: 1.0,
            }),
            VisualBellMode::Animated => {
                let total_secs = active.duration.as_secs_f32().max(0.001);
                let progress = (elapsed.as_secs_f32() / total_secs).clamp(0.0, 1.0);
                // Immediate crisp peak decaying monotonically via ease_out_cubic (zero strobing).
                let intensity = (1.0 - ease_out_cubic(progress)).clamp(0.0, 1.0);
                (intensity > VISUAL_BELL_EPSILON).then_some(VisualBellFrame {
                    mode: VisualBellMode::Animated,
                    intensity,
                })
            }
        }
    }

    /// Advances the state at `now`, clearing internal state automatically once finished.
    ///
    /// Returns `true` while the bell overlay remains active.
    pub fn advance(&mut self, now: Instant) -> bool {
        if self.frame_at(now).is_some() {
            true
        } else {
            self.active = None;
            false
        }
    }

    /// Immediately clears any active visual bell state.
    #[inline]
    pub fn clear(&mut self) {
        self.active = None;
    }

    /// Clears the active state ONLY if its generation matches `generation` (so stale timers
    /// never prematurely cancel a newly triggered bell).
    pub fn clear_if_generation(&mut self, generation: u64) -> bool {
        if self.active.is_some_and(|a| a.generation == generation) {
            self.active = None;
            true
        } else {
            false
        }
    }

    /// Returns `true` while a visual bell pulse is currently active.
    #[inline]
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Returns the mode of the currently active pulse, if any.
    #[inline]
    #[must_use]
    pub fn mode(&self) -> Option<VisualBellMode> {
        self.active.map(|a| a.mode)
    }

    /// Returns the active pulse generation, if any.
    #[inline]
    #[must_use]
    pub fn generation(&self) -> Option<u64> {
        self.active.map(|a| a.generation)
    }
}

/// Selects a WCAG AAA (`>= 7:1`) perimeter border token on High-Contrast themes against `term_bg`.
fn pick_high_contrast_border_rgb(theme: &ResolvedTheme) -> RgbColor {
    let c = &theme.palette.colors;
    let accent_ratio = contrast_ratio(c.accent, c.term_bg);
    if accent_ratio >= WCAG_AAA_CONTRAST {
        return c.accent;
    }
    let candidates = [c.accent, c.border, c.term_fg];
    let mut best = c.accent;
    let mut best_ratio = accent_ratio;
    for candidate in candidates {
        let ratio = contrast_ratio(candidate, c.term_bg);
        if ratio > best_ratio {
            best = candidate;
            best_ratio = ratio;
        }
    }
    best
}

/// Resolves theme, High-Contrast, reduced-motion, and [`pawsh_components::DensityMetrics`] tokens
/// into a concrete [`VisualBellStyle`].
#[must_use]
pub fn resolve_visual_bell_style(theme: &ResolvedTheme, frame: VisualBellFrame) -> VisualBellStyle {
    let high_contrast = theme.palette.high_contrast;
    let compact = theme.components.metrics.mode.is_compact();
    let intensity = frame.intensity.clamp(0.0, 1.0);

    if high_contrast {
        // High-Contrast themes NEVER paint a tinted wash over terminal cells so WCAG AAA
        // foreground/background text contrast remains 100% preserved.
        let border_rgb = pick_high_contrast_border_rgb(theme);
        let border_alpha = match frame.mode {
            VisualBellMode::ReducedMotionStatic => 1.0,
            VisualBellMode::Animated => intensity,
        };
        let border_width_design_px = if compact { 2.5 } else { 3.0 };
        return VisualBellStyle {
            mode: frame.mode,
            high_contrast: true,
            border_rgb,
            border_alpha,
            border_color: rgb_to_hsla(border_rgb, border_alpha),
            border_width_design_px,
            wash_color: None,
        };
    }

    let border_rgb = theme.palette.colors.accent;
    match frame.mode {
        VisualBellMode::ReducedMotionStatic => {
            let border_alpha = 0.90;
            let border_width_design_px = if compact { 2.5 } else { 3.0 };
            VisualBellStyle {
                mode: frame.mode,
                high_contrast: false,
                border_rgb,
                border_alpha,
                border_color: rgb_to_hsla(border_rgb, border_alpha),
                border_width_design_px,
                wash_color: None,
            }
        }
        VisualBellMode::Animated => {
            let border_alpha = (0.85 * intensity).clamp(0.0, 1.0);
            let peak_wash = if theme.palette.is_light { 0.08 } else { 0.10 };
            let wash_alpha = (peak_wash * intensity).clamp(0.0, 0.12);
            let wash_color = (wash_alpha > 0.002).then(|| rgb_to_hsla(border_rgb, wash_alpha));
            let border_width_design_px = if compact { 2.0 } else { 2.5 };
            VisualBellStyle {
                mode: frame.mode,
                high_contrast: false,
                border_rgb,
                border_alpha,
                border_color: rgb_to_hsla(border_rgb, border_alpha),
                border_width_design_px,
                wash_color,
            }
        }
    }
}

/// Renders the zero-reflow, non-occluding visual bell perimeter overlay for a terminal pane.
///
/// Uses [`ui_rem`] for border thickness so scaling stays crisp across `0.75x..=2.0x` UI scales
/// and `Comfortable` / `Compact` density modes without resizing the terminal canvas.
pub fn render_visual_bell_overlay(pane_id: PaneId, style: VisualBellStyle) -> AnyElement {
    render_visual_bell_overlay_with_right_inset(pane_id, style, 0.0)
}

/// Renders the zero-reflow visual bell perimeter overlay inset by `right_inset_px` from the
/// right edge so an active minimap/custom scrollbar rail never covers the right perimeter strip.
pub fn render_visual_bell_overlay_with_right_inset(
    pane_id: PaneId,
    style: VisualBellStyle,
    right_inset_px: f32,
) -> AnyElement {
    let bw = ui_rem(style.border_width_design_px);
    let right_inset = if right_inset_px.is_finite() {
        right_inset_px.max(0.0)
    } else {
        0.0
    };
    let mut layer = div()
        .id(ElementId::from(("terminal-visual-bell", pane_id.as_u64())))
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right(px(right_inset))
        .overflow_hidden();

    if let Some(wash) = style.wash_color {
        layer = layer.child(div().absolute().inset_0().bg(wash));
    }

    layer
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(bw)
                .bg(style.border_color),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(bw)
                .bg(style.border_color),
        )
        .child(
            div()
                .absolute()
                .top(bw)
                .bottom(bw)
                .left_0()
                .w(bw)
                .bg(style.border_color),
        )
        .child(
            div()
                .absolute()
                .top(bw)
                .bottom(bw)
                .right_0()
                .w(bw)
                .bg(style.border_color),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_config::UiDensity;
    use pawsh_core::{SurfaceStyle, ThemeColors, ThemePalette};
    use pawsh_motion::{MotionPreset, MotionSettings};

    fn hc_palette(
        id: &str,
        name: &str,
        is_light: bool,
        term_bg: u32,
        term_fg: u32,
        accent: u32,
        border: u32,
    ) -> ThemePalette {
        let mut p = if is_light {
            ThemePalette::core_high_contrast_light()
        } else {
            ThemePalette::core_high_contrast_dark()
        };
        p.id = id.to_string();
        p.name = name.to_string();
        p.is_light = is_light;
        p.high_contrast = true;
        p.colors = ThemeColors {
            term_bg: RgbColor::from_u32(term_bg),
            term_fg: RgbColor::from_u32(term_fg),
            accent: RgbColor::from_u32(accent),
            border: RgbColor::from_u32(border),
            ..p.colors
        };
        p
    }

    #[test]
    fn animated_visual_bell_decays_monotonically_and_stops_cleanly() {
        let mut state = VisualBellState::default();
        let balanced = MotionPolicy::balanced();
        let t0 = Instant::now();

        let sched = state.trigger(t0, &balanced, false);
        assert!(matches!(
            sched,
            VisualBellSchedule::Animate { generation: 1, .. }
        ));
        assert!(state.is_active());
        assert_eq!(state.mode(), Some(VisualBellMode::Animated));

        let expected_dur = VisualBellState::resolve_duration(VisualBellMode::Animated, &balanced);
        assert!(expected_dur >= Duration::from_millis(VISUAL_BELL_ANIMATED_MIN_MS));
        assert!(expected_dur <= Duration::from_millis(VISUAL_BELL_ANIMATED_MAX_MS));

        // Sample across the curve: strictly monotonic decay from 1.0 -> 0.0 (no strobing).
        let f0 = state.frame_at(t0).expect("active at t=0");
        assert!((f0.intensity - 1.0).abs() < 1e-5);
        let mut prev = f0.intensity;
        for pct in [15u32, 35, 55, 75, 90] {
            let dt = expected_dur.mul_f32(pct as f32 / 100.0);
            if let Some(frame) = state.frame_at(t0 + dt) {
                assert!(
                    frame.intensity < prev,
                    "expected monotonic decay at {pct}%: prev={prev}, cur={}",
                    frame.intensity
                );
                prev = frame.intensity;
            }
        }

        // Rapid BEL within coalesce window does not thrash timer/generation.
        let coalesced = state.trigger(
            t0 + Duration::from_millis(VISUAL_BELL_COALESCE_MS - 10),
            &balanced,
            false,
        );
        assert_eq!(coalesced, VisualBellSchedule::Coalesced);
        assert_eq!(state.generation(), Some(1));

        // After full duration, advance() clears state cleanly (zero idle churn).
        assert!(!state.advance(t0 + expected_dur));
        assert!(!state.is_active());
        assert!(state.frame_at(t0 + expected_dur).is_none());
    }

    #[test]
    fn reduced_motion_and_off_preset_use_static_border_with_one_shot_timer_and_no_flicker() {
        let balanced = MotionPolicy::balanced();
        let off = MotionPolicy::instant();
        let t0 = Instant::now();

        for (label, policy, reduce) in [
            ("os_reduce_motion", &balanced, true),
            ("motion_preset_off", &off, false),
            ("both_reduced", &off, true),
        ] {
            let mut state = VisualBellState::default();
            let sched = state.trigger(t0, policy, reduce);
            let gen1 = match sched {
                VisualBellSchedule::OneShot {
                    duration,
                    generation,
                } => {
                    assert_eq!(
                        duration,
                        Duration::from_millis(VISUAL_BELL_REDUCED_MOTION_MS),
                        "{label}: expected fixed static hold duration"
                    );
                    generation
                }
                other => panic!("{label}: expected OneShot schedule, got {other:?}"),
            };

            // Intensity stays rock-solid 1.0 throughout hold (no opacity fade or strobe).
            for ms in [0u64, 50, 150, 299] {
                let frame = state
                    .frame_at(t0 + Duration::from_millis(ms))
                    .expect("static frame should stay active during hold");
                assert_eq!(frame.mode, VisualBellMode::ReducedMotionStatic);
                assert_eq!(frame.intensity, 1.0);
            }

            // Repeat BEL mid-hold extends deadline cleanly with a new generation, and stale
            // gen1 timer must NOT cancel gen2.
            let t1 = t0 + Duration::from_millis(120);
            let sched2 = state.trigger(t1, policy, reduce);
            let gen2 = match sched2 {
                VisualBellSchedule::OneShot { generation, .. } => generation,
                other => panic!("{label}: expected extended OneShot, got {other:?}"),
            };
            assert!(gen2 > gen1);
            assert!(!state.clear_if_generation(gen1));
            assert!(state.is_active());
            assert!(state.clear_if_generation(gen2));
            assert!(!state.is_active());
        }
    }

    #[test]
    fn low_end_and_minimal_presets_respect_fps_cap_and_duration_bounds() {
        let low_end = MotionPolicy::low_end();
        let minimal = MotionPolicy::minimal();
        assert_eq!(
            VisualBellState::resolve_tick_interval(&low_end),
            Duration::from_secs_f32(1.0 / 30.0)
        );
        assert!(
            VisualBellState::resolve_duration(VisualBellMode::Animated, &minimal)
                >= Duration::from_millis(VISUAL_BELL_ANIMATED_MIN_MS)
        );

        let mut slow = MotionSettings::from_preset(MotionPreset::Ultra);
        slow.duration_scale = 2.0;
        let slow_policy = MotionPolicy::from_settings(&slow, false);
        assert!(
            VisualBellState::resolve_duration(VisualBellMode::Animated, &slow_policy)
                <= Duration::from_millis(VISUAL_BELL_ANIMATED_MAX_MS)
        );
    }

    #[test]
    fn all_four_high_contrast_themes_preserve_wcag_aaa_with_zero_text_wash() {
        // Mirrors all 4 built-in High-Contrast themes + both Core High-Contrast fallbacks.
        let palettes = vec![
            hc_palette(
                "pawsh-hc-dark",
                "High Contrast Dark",
                false,
                0x000000,
                0xFFFFFF,
                0x5CE1FF,
                0xA3BDD9,
            ),
            hc_palette(
                "pawsh-hc-light",
                "High Contrast Light",
                true,
                0xFFFFFF,
                0x000000,
                0x0044CC,
                0x1F2328,
            ),
            hc_palette(
                "pawsh-hc-amber",
                "High Contrast Amber",
                false,
                0x000000,
                0xFFF5CC,
                0xFFD43B,
                0xE5B842,
            ),
            hc_palette(
                "pawsh-hc-desert",
                "High Contrast Desert",
                true,
                0xFFFDF5,
                0x14100A,
                0x00428A,
                0x3D3224,
            ),
            ThemePalette::core_high_contrast_dark(),
            ThemePalette::core_high_contrast_light(),
        ];

        for palette in &palettes {
            let resolved = ResolvedTheme::resolve(palette, &SurfaceStyle::core_opaque());
            for mode in [
                VisualBellMode::Animated,
                VisualBellMode::ReducedMotionStatic,
            ] {
                let style = resolve_visual_bell_style(
                    &resolved,
                    VisualBellFrame {
                        mode,
                        intensity: 1.0,
                    },
                );
                assert!(
                    style.high_contrast,
                    "{} must flag high_contrast",
                    palette.name
                );
                assert!(
                    style.wash_color.is_none(),
                    "{} ({mode:?}) must NOT apply a translucent wash over WCAG AAA terminal text",
                    palette.name
                );
                let ratio = contrast_ratio(style.border_rgb, palette.colors.term_bg);
                assert!(
                    ratio >= WCAG_AAA_CONTRAST,
                    "{} ({mode:?}) visual bell border contrast {ratio:.2}:1 fell below WCAG AAA (7.0:1)",
                    palette.name
                );
                assert_eq!(style.border_alpha, 1.0);
            }
        }
    }

    #[cfg(feature = "plugin-themes")]
    #[test]
    fn plugin_builtin_high_contrast_themes_meet_wcag_aaa_visual_bell_invariants() {
        let builtins = [
            pawsh_plugin_themes::builtins::pawsh_hc_dark(),
            pawsh_plugin_themes::builtins::pawsh_hc_light(),
            pawsh_plugin_themes::builtins::pawsh_hc_amber(),
            pawsh_plugin_themes::builtins::pawsh_hc_desert(),
        ];
        for palette in &builtins {
            let resolved = ResolvedTheme::resolve(palette, &SurfaceStyle::acrylic_default());
            for mode in [
                VisualBellMode::Animated,
                VisualBellMode::ReducedMotionStatic,
            ] {
                let style = resolve_visual_bell_style(
                    &resolved,
                    VisualBellFrame {
                        mode,
                        intensity: 1.0,
                    },
                );
                assert!(style.high_contrast);
                assert!(style.wash_color.is_none());
                let ratio = contrast_ratio(style.border_rgb, palette.colors.term_bg);
                assert!(
                    ratio >= WCAG_AAA_CONTRAST,
                    "{} visual bell contrast {ratio:.2}:1 < 7.0:1",
                    palette.name
                );
            }
        }
    }

    #[test]
    fn visual_bell_style_respects_density_metrics_and_reduced_motion_no_wash() {
        let dark_comf = ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::acrylic_default(),
        );
        let dark_compact = dark_comf.with_density(UiDensity::Compact);

        let anim_comf = resolve_visual_bell_style(
            &dark_comf,
            VisualBellFrame {
                mode: VisualBellMode::Animated,
                intensity: 1.0,
            },
        );
        let anim_compact = resolve_visual_bell_style(
            &dark_compact,
            VisualBellFrame {
                mode: VisualBellMode::Animated,
                intensity: 1.0,
            },
        );
        assert!(anim_comf.wash_color.is_some());
        assert!(anim_compact.wash_color.is_some());
        assert!(anim_comf.border_width_design_px > anim_compact.border_width_design_px);

        let rm_comf = resolve_visual_bell_style(
            &dark_comf,
            VisualBellFrame {
                mode: VisualBellMode::ReducedMotionStatic,
                intensity: 1.0,
            },
        );
        let rm_compact = resolve_visual_bell_style(
            &dark_compact,
            VisualBellFrame {
                mode: VisualBellMode::ReducedMotionStatic,
                intensity: 1.0,
            },
        );
        assert!(rm_comf.wash_color.is_none());
        assert!(rm_compact.wash_color.is_none());
        assert!(rm_comf.border_width_design_px > rm_compact.border_width_design_px);
    }
}
