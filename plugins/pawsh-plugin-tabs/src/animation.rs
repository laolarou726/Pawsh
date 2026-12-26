//! Zero-relayout FLIP spring controllers for tab reorder/pin/group transitions and left tree
//! sidebar drawer choreography.
//!
//! Strictly respects [`MotionPolicy`] and `TabsConfig::animate_tabs`: when animations are
//! disabled or reduced motion is active, all offsets snap instantaneously to `0.0` with **zero**
//! `window.request_animation_frame()` calls.

use gpui_kit::Window;
use pawsh_core::TabId;
use pawsh_ui::motion::{MotionPolicy, PresenceController, SpringPreset, SpringValue};
use pawsh_ui::{ChromeMetrics, UiScale};
use std::collections::HashMap;
use std::time::Instant;

const MAX_FLIP_DELTA_DESIGN_PX: f32 = 420.0;

/// Computes scale- and density-aware estimated logical x-positions (in viewport pixels) for
/// visible tab slots using [`ChromeMetrics`] pitches and [`UiScale`].
pub(crate) fn compute_tab_slot_positions(
    ordered_slots: &[(TabId, bool, bool)],
    chrome: &ChromeMetrics,
    scale: UiScale,
) -> HashMap<TabId, f32> {
    let group_chip_pitch = scale.to_px_f32(chrome.tab_group_chip_pitch);
    let pinned_pitch = scale.to_px_f32(chrome.tab_pinned_pitch);
    let default_pitch = scale.to_px_f32(chrome.tab_default_pitch);

    let mut current_x = 0.0_f32;
    let mut next_positions: HashMap<TabId, f32> = HashMap::with_capacity(ordered_slots.len());

    for &(tab_id, is_pinned, starts_group) in ordered_slots {
        if starts_group {
            current_x += group_chip_pitch;
        }
        next_positions.insert(tab_id, current_x);
        current_x += if is_pinned {
            pinned_pitch
        } else {
            default_pitch
        };
    }

    next_positions
}

/// Per-window motion controller driving FLIP tab slide springs, group expand springs, and
/// left tab-tree sidebar drawer transitions.
pub struct TabMotionState {
    last_slot_x: HashMap<TabId, f32>,
    last_pitch_key: Option<(f32, f32)>,
    slide_offsets: HashMap<TabId, SpringValue>,
    group_expand: HashMap<u64, SpringValue>,
    pub sidebar_presence: PresenceController,
}

impl Default for TabMotionState {
    fn default() -> Self {
        Self::new()
    }
}

impl TabMotionState {
    pub fn new() -> Self {
        Self {
            last_slot_x: HashMap::new(),
            last_pitch_key: None,
            slide_offsets: HashMap::new(),
            group_expand: HashMap::new(),
            sidebar_presence: PresenceController::new(false, &MotionPolicy::instant()),
        }
    }

    /// Resets all spring state cleanly on plugin deactivation.
    pub fn reset(&mut self) {
        self.last_slot_x.clear();
        self.last_pitch_key = None;
        self.slide_offsets.clear();
        self.group_expand.clear();
        self.sidebar_presence.set_immediate(false);
    }

    /// Updates estimated logical x-positions for visible tabs and ticks FLIP slide springs.
    ///
    /// Returns the map of active horizontal prepaint offsets (`TabId -> dx_px`) and requests
    /// an animation frame ONLY when at least one spring is actively settling.
    pub fn step_tab_layout(
        &mut self,
        ordered_slots: &[(TabId, bool, bool)],
        chrome: &ChromeMetrics,
        scale: UiScale,
        animate_tabs: bool,
        policy: &MotionPolicy,
        window: &Window,
    ) -> HashMap<TabId, f32> {
        let now = Instant::now();
        let active_motion = animate_tabs && policy.should_animate_control();
        let next_positions = compute_tab_slot_positions(ordered_slots, chrome, scale);
        let pitch_key = (chrome.tab_default_pitch, scale.factor());
        let pitch_changed = self
            .last_pitch_key
            .is_some_and(|prev| (prev.0 - pitch_key.0).abs() > 0.01 || (prev.1 - pitch_key.1).abs() > 0.001);
        self.last_pitch_key = Some(pitch_key);

        // Remove stale entries for closed/hidden tabs
        self.slide_offsets
            .retain(|id, _| next_positions.contains_key(id));

        if !active_motion || pitch_changed {
            for spring in self.slide_offsets.values_mut() {
                spring.snap(0.0);
            }
            self.last_slot_x = next_positions;
            return HashMap::new();
        }

        let max_flip_delta = scale.to_px_f32(MAX_FLIP_DELTA_DESIGN_PX);
        let mut any_animating = false;
        let mut offsets = HashMap::new();

        for (&tab_id, &new_x) in &next_positions {
            let prev_x = self.last_slot_x.get(&tab_id).copied();
            let spring = self
                .slide_offsets
                .entry(tab_id)
                .or_insert_with(|| SpringValue::new(0.0, SpringPreset::Snappy));

            if let Some(old_x) = prev_x {
                let delta = (old_x - new_x).clamp(-max_flip_delta, max_flip_delta);
                if delta.abs() > 1.5 {
                    let current_offset = spring.advance_to(now, policy);
                    spring.snap(
                        (current_offset + delta).clamp(-max_flip_delta, max_flip_delta),
                    );
                    spring.set_target(0.0, policy, now);
                }
            }

            let val = spring.advance_to(now, policy);
            if spring.is_animating() {
                any_animating = true;
            }
            if val.abs() > 0.25 {
                offsets.insert(tab_id, val);
            }
        }

        self.last_slot_x = next_positions;

        if any_animating {
            window.request_animation_frame();
        }

        offsets
    }

    /// Ticks spring expand/collapse progress (`0.0` collapsed -> `1.0` expanded) for `group_id`.
    pub fn step_group_expand(
        &mut self,
        group_id: u64,
        expanded: bool,
        animate_tabs: bool,
        policy: &MotionPolicy,
        window: &Window,
    ) -> f32 {
        let target = if expanded { 1.0 } else { 0.0 };
        let active_motion = animate_tabs && policy.should_animate_control();
        let spring = self
            .group_expand
            .entry(group_id)
            .or_insert_with(|| SpringValue::new(target, SpringPreset::Smooth));

        if !active_motion {
            spring.snap(target);
            return target;
        }

        let now = Instant::now();
        spring.set_target(target, policy, now);
        let value = spring.advance_to(now, policy);
        if spring.is_animating() {
            window.request_animation_frame();
        }
        value.clamp(0.0, 1.0)
    }

    /// Prunes springs for deleted tab groups.
    pub fn retain_groups(&mut self, live_group_ids: &[u64]) {
        self.group_expand
            .retain(|gid, _| live_group_ids.contains(gid));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_positions_scale_with_chrome_density_and_ui_scale() {
        let t_pinned = TabId::new();
        let t_grouped = TabId::new();
        let t_plain = TabId::new();
        let slots = [(t_pinned, true, false), (t_grouped, false, true), (t_plain, false, false)];

        let comfortable_1x =
            compute_tab_slot_positions(&slots, &ChromeMetrics::COMFORTABLE, UiScale::default());
        assert_eq!(comfortable_1x[&t_pinned], 0.0);
        assert_eq!(
            comfortable_1x[&t_grouped],
            ChromeMetrics::COMFORTABLE.tab_pinned_pitch
                + ChromeMetrics::COMFORTABLE.tab_group_chip_pitch
        );
        assert_eq!(
            comfortable_1x[&t_plain],
            comfortable_1x[&t_grouped] + ChromeMetrics::COMFORTABLE.tab_default_pitch
        );

        let compact_150 =
            compute_tab_slot_positions(&slots, &ChromeMetrics::COMPACT, UiScale::new(1.5));
        assert_eq!(compact_150[&t_pinned], 0.0);
        assert!(
            (compact_150[&t_grouped]
                - (ChromeMetrics::COMPACT.tab_pinned_pitch
                    + ChromeMetrics::COMPACT.tab_group_chip_pitch)
                    * 1.5)
                .abs()
                < 1e-3
        );
        assert!(
            (compact_150[&t_plain]
                - (compact_150[&t_grouped] + ChromeMetrics::COMPACT.tab_default_pitch * 1.5))
                .abs()
                < 1e-3
        );
    }
}
