//! Serializable motion settings and low-end PC performance presets.
//!
//! Designed to live cleanly inside `[plugins.settings."pawsh.motion"]` (or any host app's
//! config) while remaining 100% backward-compatible with legacy `reduce_motion = true` configs.

use serde::{Deserialize, Deserializer, Serialize};

/// Minimum allowed animation duration multiplier when animations are enabled.
pub const MIN_DURATION_SCALE: f32 = 0.25;
/// Maximum allowed animation duration multiplier.
pub const MAX_DURATION_SCALE: f32 = 2.0;
/// Minimum supported frame-rate cap (FPS).
pub const MIN_MAX_FPS: u16 = 15;
/// Maximum supported frame-rate cap (FPS).
pub const MAX_MAX_FPS: u16 = 240;

/// High-level animation quality & hardware performance preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionPreset {
    /// Uncapped native Hz, full analytic springs, directional slides, stagger, shadows, breathing cursor.
    Ultra,
    /// Default desktop preset: crisp 0.9x timing, smooth springs/slides, compact stagger.
    #[default]
    Balanced,
    /// Low-end PC / weak iGPU / VM / battery preset: 30 FPS cap, fade-only, no springs/stagger/shadows.
    LowEnd,
    /// Ultra-light fast opacity fades only (30 FPS cap, 0.35x speed).
    Minimal,
    /// Zero animations: 0ms instant snaps and zero animation-frame requests.
    Off,
}

impl MotionPreset {
    /// All presets in UI display order (highest fidelity -> lowest overhead).
    pub const ALL: [Self; 5] = [
        Self::Ultra,
        Self::Balanced,
        Self::LowEnd,
        Self::Minimal,
        Self::Off,
    ];

    /// Stable CLI/config slug for this preset.
    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Ultra => "ultra",
            Self::Balanced => "balanced",
            Self::LowEnd => "low_end",
            Self::Minimal => "minimal",
            Self::Off => "off",
        }
    }

    /// Parses a preset slug (case-insensitive, accepts `-` or `_` separators and aliases).
    pub fn from_slug(raw: &str) -> Option<Self> {
        let normalized = raw.trim().to_ascii_lowercase().replace('-', "_");
        match normalized.as_str() {
            "ultra" | "full" | "high" => Some(Self::Ultra),
            "balanced" | "default" | "normal" => Some(Self::Balanced),
            "low_end" | "lowend" | "low" | "reduced" | "performance" => Some(Self::LowEnd),
            "minimal" | "min" | "fast" => Some(Self::Minimal),
            "off" | "none" | "instant" | "disabled" => Some(Self::Off),
            _ => None,
        }
    }

    /// Cycles to the next preset in [`Self::ALL`].
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Ultra => Self::Balanced,
            Self::Balanced => Self::LowEnd,
            Self::LowEnd => Self::Minimal,
            Self::Minimal => Self::Off,
            Self::Off => Self::Ultra,
        }
    }
}

/// How the app responds to the operating system's reduced-motion accessibility preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReducedMotionMode {
    /// Automatically disable/reduce motion when the OS reports reduced motion.
    #[default]
    FollowSystem,
    /// Force instant 0ms reduced motion regardless of OS settings.
    AlwaysReduce,
    /// Ignore OS reduced-motion preference and follow the configured preset/toggles.
    IgnoreSystem,
}

impl ReducedMotionMode {
    pub const ALL: [Self; 3] = [Self::FollowSystem, Self::AlwaysReduce, Self::IgnoreSystem];

    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::FollowSystem => "follow_system",
            Self::AlwaysReduce => "always_reduce",
            Self::IgnoreSystem => "ignore_system",
        }
    }
}

/// Complete persisted motion configuration supporting presets and granular low-end PC tuning.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MotionSettings {
    /// Selected high-level performance preset.
    pub preset: MotionPreset,
    /// How OS reduced-motion preference interacts with this config.
    pub reduced_motion_mode: ReducedMotionMode,
    /// Multiplier applied to base durations (`0.25..=2.0`, or `0.0` for `MotionPreset::Off`).
    pub duration_scale: f32,
    /// Optional animation redraw cap in frames per second (`None` = native display refresh).
    pub max_fps: Option<u16>,
    /// Use velocity-preserving analytic springs instead of lightweight cubic easing.
    pub springs_enabled: bool,
    /// Smoothly interpolate discrete scroll wheel movements across UI lists and terminal scrollback.
    pub smooth_scrolling: bool,
    /// Animate interactive UI controls (switches, segmented pills, tabs, buttons, step dots).
    pub control_transitions: bool,
    /// Animate page/view/step transitions (OOBE steps, Settings tabs, plugin views).
    pub page_transitions: bool,
    /// Include directional horizontal/vertical slide travel on page transitions (vs fade-only).
    pub page_slide_motion: bool,
    /// Stagger child entrance choreography (OOBE cards, grids).
    pub stagger_enabled: bool,
    /// Smoothly glide docked sidebars and right drawers.
    pub panel_animations: bool,
    /// Animate modals, popovers, and toasts on enter and exit.
    pub overlay_animations: bool,
    /// Simplify OOBE transitions to crisp fade-only without stagger.
    pub oobe_simplified: bool,
    /// Allow blurred elevation box-shadow animations (disable on weak integrated GPUs).
    pub animated_shadows: bool,
    /// Allow smooth 30fps sine/cosine breathing terminal cursor (vs low-power 530ms binary blink).
    pub smooth_cursor_breathing: bool,
    /// Legacy v1 compatibility field (`reduce_motion = true` maps to `AlwaysReduce` on normalize).
    #[serde(default, skip_serializing)]
    pub reduce_motion: Option<bool>,
}

impl<'de> Deserialize<'de> for MotionSettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(default)]
        struct RawMotionSettings {
            preset: MotionPreset,
            reduced_motion_mode: ReducedMotionMode,
            duration_scale: f32,
            max_fps: Option<u16>,
            springs_enabled: bool,
            smooth_scrolling: Option<bool>,
            control_transitions: bool,
            page_transitions: bool,
            page_slide_motion: bool,
            stagger_enabled: bool,
            panel_animations: bool,
            overlay_animations: bool,
            oobe_simplified: bool,
            animated_shadows: bool,
            smooth_cursor_breathing: bool,
            #[serde(default)]
            reduce_motion: Option<bool>,
        }

        impl Default for RawMotionSettings {
            fn default() -> Self {
                let d = MotionSettings::default();
                Self {
                    preset: d.preset,
                    reduced_motion_mode: d.reduced_motion_mode,
                    duration_scale: d.duration_scale,
                    max_fps: d.max_fps,
                    springs_enabled: d.springs_enabled,
                    smooth_scrolling: None,
                    control_transitions: d.control_transitions,
                    page_transitions: d.page_transitions,
                    page_slide_motion: d.page_slide_motion,
                    stagger_enabled: d.stagger_enabled,
                    panel_animations: d.panel_animations,
                    overlay_animations: d.overlay_animations,
                    oobe_simplified: d.oobe_simplified,
                    animated_shadows: d.animated_shadows,
                    smooth_cursor_breathing: d.smooth_cursor_breathing,
                    reduce_motion: None,
                }
            }
        }

        let raw = RawMotionSettings::deserialize(deserializer)?;
        let smooth_scrolling = raw
            .smooth_scrolling
            .unwrap_or_else(|| Self::from_preset(raw.preset).smooth_scrolling);

        Ok(Self {
            preset: raw.preset,
            reduced_motion_mode: raw.reduced_motion_mode,
            duration_scale: raw.duration_scale,
            max_fps: raw.max_fps,
            springs_enabled: raw.springs_enabled,
            smooth_scrolling,
            control_transitions: raw.control_transitions,
            page_transitions: raw.page_transitions,
            page_slide_motion: raw.page_slide_motion,
            stagger_enabled: raw.stagger_enabled,
            panel_animations: raw.panel_animations,
            overlay_animations: raw.overlay_animations,
            oobe_simplified: raw.oobe_simplified,
            animated_shadows: raw.animated_shadows,
            smooth_cursor_breathing: raw.smooth_cursor_breathing,
            reduce_motion: raw.reduce_motion,
        })
    }
}

impl Default for MotionSettings {
    fn default() -> Self {
        Self::from_preset(MotionPreset::Balanced)
    }
}

impl MotionSettings {
    /// Builds canonical [`MotionSettings`] for the given [`MotionPreset`].
    #[must_use]
    pub const fn from_preset(preset: MotionPreset) -> Self {
        match preset {
            MotionPreset::Ultra => Self {
                preset,
                reduced_motion_mode: ReducedMotionMode::FollowSystem,
                duration_scale: 1.0,
                max_fps: None,
                springs_enabled: true,
                smooth_scrolling: true,
                control_transitions: true,
                page_transitions: true,
                page_slide_motion: true,
                stagger_enabled: true,
                panel_animations: true,
                overlay_animations: true,
                oobe_simplified: false,
                animated_shadows: true,
                smooth_cursor_breathing: true,
                reduce_motion: None,
            },
            MotionPreset::Balanced => Self {
                preset,
                reduced_motion_mode: ReducedMotionMode::FollowSystem,
                duration_scale: 0.9,
                max_fps: None,
                springs_enabled: true,
                smooth_scrolling: true,
                control_transitions: true,
                page_transitions: true,
                page_slide_motion: true,
                stagger_enabled: true,
                panel_animations: true,
                overlay_animations: true,
                oobe_simplified: false,
                animated_shadows: true,
                smooth_cursor_breathing: true,
                reduce_motion: None,
            },
            MotionPreset::LowEnd => Self {
                preset,
                reduced_motion_mode: ReducedMotionMode::FollowSystem,
                duration_scale: 0.65,
                max_fps: Some(30),
                springs_enabled: false,
                smooth_scrolling: false,
                control_transitions: false,
                page_transitions: true,
                page_slide_motion: false,
                stagger_enabled: false,
                panel_animations: false,
                overlay_animations: true,
                oobe_simplified: true,
                animated_shadows: false,
                smooth_cursor_breathing: false,
                reduce_motion: None,
            },
            MotionPreset::Minimal => Self {
                preset,
                reduced_motion_mode: ReducedMotionMode::FollowSystem,
                duration_scale: 0.35,
                max_fps: Some(30),
                springs_enabled: false,
                smooth_scrolling: false,
                control_transitions: false,
                page_transitions: true,
                page_slide_motion: false,
                stagger_enabled: false,
                panel_animations: false,
                overlay_animations: true,
                oobe_simplified: true,
                animated_shadows: false,
                smooth_cursor_breathing: false,
                reduce_motion: None,
            },
            MotionPreset::Off => Self {
                preset,
                reduced_motion_mode: ReducedMotionMode::FollowSystem,
                duration_scale: 0.0,
                max_fps: None,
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
                reduce_motion: None,
            },
        }
    }

    /// Applies a high-level preset onto `self`, resetting `AlwaysReduce` to `FollowSystem`
    /// when switching to an animated preset so the selection takes immediate effect.
    pub fn apply_preset(&mut self, preset: MotionPreset) {
        let prev_mode = self.reduced_motion_mode;
        *self = Self::from_preset(preset);
        self.reduced_motion_mode = match (preset, prev_mode) {
            (MotionPreset::Off, mode) => mode,
            (_, ReducedMotionMode::AlwaysReduce) => ReducedMotionMode::FollowSystem,
            (_, mode) => mode,
        };
    }

    /// Returns a sanitized copy with numeric bounds clamped and legacy `reduce_motion` normalized.
    #[must_use]
    pub fn clamped(&self) -> Self {
        let mut out = self.clone();

        // Migrate legacy v1 `reduce_motion = true` without overwriting an explicit non-default mode.
        if let Some(legacy_reduce) = out.reduce_motion.take()
            && legacy_reduce
            && out.reduced_motion_mode == ReducedMotionMode::FollowSystem
        {
            out.reduced_motion_mode = ReducedMotionMode::AlwaysReduce;
        }

        if out.preset == MotionPreset::Off && out.duration_scale <= 0.0 {
            out.duration_scale = 0.0;
        } else if !out.duration_scale.is_finite() {
            out.duration_scale = Self::from_preset(out.preset).duration_scale;
        } else if out.duration_scale <= 0.0 {
            out.duration_scale = 0.0;
        } else {
            out.duration_scale = out
                .duration_scale
                .clamp(MIN_DURATION_SCALE, MAX_DURATION_SCALE);
        }

        out.max_fps = out.max_fps.map(|fps| fps.clamp(MIN_MAX_FPS, MAX_MAX_FPS));
        out
    }

    /// Returns `Some(preset)` if all granular knobs exactly match a built-in preset,
    /// or `None` when the user has customized individual toggles/sliders.
    #[must_use]
    pub fn matched_preset(&self) -> Option<MotionPreset> {
        let norm = self.clamped();
        MotionPreset::ALL.into_iter().find(|&preset| {
            let base = Self::from_preset(preset);
            (norm.duration_scale - base.duration_scale).abs() < 1e-3
                && norm.max_fps == base.max_fps
                && norm.springs_enabled == base.springs_enabled
                && norm.smooth_scrolling == base.smooth_scrolling
                && norm.control_transitions == base.control_transitions
                && norm.page_transitions == base.page_transitions
                && norm.page_slide_motion == base.page_slide_motion
                && norm.stagger_enabled == base.stagger_enabled
                && norm.panel_animations == base.panel_animations
                && norm.overlay_animations == base.overlay_animations
                && norm.oobe_simplified == base.oobe_simplified
                && norm.animated_shadows == base.animated_shadows
                && norm.smooth_cursor_breathing == base.smooth_cursor_breathing
        })
    }

    /// Returns `true` when effective reduced motion should be active for the given OS flag.
    #[inline]
    #[must_use]
    pub fn is_reduced_motion(&self, os_reduce_motion: bool) -> bool {
        if self.reduce_motion == Some(true)
            && self.reduced_motion_mode == ReducedMotionMode::FollowSystem
        {
            return true;
        }
        if self.preset == MotionPreset::Off && self.matched_preset() == Some(MotionPreset::Off) {
            return true;
        }
        if self.duration_scale <= 0.0 {
            return true;
        }
        match self.reduced_motion_mode {
            ReducedMotionMode::FollowSystem => os_reduce_motion,
            ReducedMotionMode::AlwaysReduce => true,
            ReducedMotionMode::IgnoreSystem => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_match_themselves_and_detect_custom_overrides() {
        for preset in MotionPreset::ALL {
            let s = MotionSettings::from_preset(preset);
            assert_eq!(s.matched_preset(), Some(preset));
        }

        let mut custom = MotionSettings::from_preset(MotionPreset::Balanced);
        custom.max_fps = Some(45);
        assert_eq!(custom.matched_preset(), None);
    }

    #[test]
    fn legacy_reduce_motion_toml_deserializes_and_normalizes() {
        let raw = r"
reduce_motion = true
smooth_cursor_breathing = false
";
        let parsed: MotionSettings = toml::from_str(raw).unwrap();
        assert!(parsed.is_reduced_motion(false));
        assert!(!parsed.smooth_cursor_breathing);

        let normalized = parsed.clamped();
        assert_eq!(
            normalized.reduced_motion_mode,
            ReducedMotionMode::AlwaysReduce
        );
        assert!(normalized.reduce_motion.is_none());

        let reencoded = toml::to_string(&normalized).unwrap();
        assert!(!reencoded.contains("reduce_motion ="));
        assert!(reencoded.contains("reduced_motion_mode = \"always_reduce\""));
        let roundtrip: MotionSettings = toml::from_str(&reencoded).unwrap();
        assert_eq!(roundtrip, normalized);
    }

    #[test]
    fn clamping_bounds_duration_scale_and_max_fps() {
        let mut s = MotionSettings::from_preset(MotionPreset::Balanced);
        s.duration_scale = 9.0;
        s.max_fps = Some(5);
        let c = s.clamped();
        assert_eq!(c.duration_scale, MAX_DURATION_SCALE);
        assert_eq!(c.max_fps, Some(MIN_MAX_FPS));

        s.duration_scale = 0.05;
        s.max_fps = Some(500);
        let c2 = s.clamped();
        assert_eq!(c2.duration_scale, MIN_DURATION_SCALE);
        assert_eq!(c2.max_fps, Some(MAX_MAX_FPS));
    }

    #[test]
    fn preset_slug_parsing_handles_aliases() {
        assert_eq!(MotionPreset::from_slug("ultra"), Some(MotionPreset::Ultra));
        assert_eq!(MotionPreset::from_slug("full"), Some(MotionPreset::Ultra));
        assert_eq!(
            MotionPreset::from_slug("low-end"),
            Some(MotionPreset::LowEnd)
        );
        assert_eq!(
            MotionPreset::from_slug("LOW_END"),
            Some(MotionPreset::LowEnd)
        );
        assert_eq!(MotionPreset::from_slug("off"), Some(MotionPreset::Off));
        assert_eq!(MotionPreset::from_slug("unknown"), None);
    }

    #[test]
    fn legacy_low_end_toml_without_smooth_scrolling_keeps_preset_match() {
        let legacy_low_end = r#"
preset = "low_end"
duration_scale = 0.65
max_fps = 30
springs_enabled = false
control_transitions = false
page_transitions = true
page_slide_motion = false
stagger_enabled = false
panel_animations = false
overlay_animations = true
oobe_simplified = true
animated_shadows = false
smooth_cursor_breathing = false
"#;
        let parsed: MotionSettings = toml::from_str(legacy_low_end).unwrap();
        assert!(!parsed.smooth_scrolling);
        assert_eq!(parsed.matched_preset(), Some(MotionPreset::LowEnd));

        let explicit_on = format!("{legacy_low_end}smooth_scrolling = true\n");
        let parsed_on: MotionSettings = toml::from_str(&explicit_on).unwrap();
        assert!(parsed_on.smooth_scrolling);
        assert_eq!(parsed_on.matched_preset(), None);
    }
}
