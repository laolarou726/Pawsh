//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.motion`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation keys for the `motion.*` namespace.
    pub catalog MotionKey (namespace = "motion", catalog = "motion") {
        PluginName => "plugin.name",
        PluginDesc => "plugin.desc",
        TabTitle => "tab.title",
        SubPresetsTitle => "sub.presets.title",
        SubPresetsDesc => "sub.presets.desc",
        SubPacingTitle => "sub.pacing.title",
        SubPacingDesc => "sub.pacing.desc",
        SubEffectsTitle => "sub.effects.title",
        SubEffectsDesc => "sub.effects.desc",
        BadgeEffectsCount => "badge.effects_count" (fn badge_effects_count(active, total)),
        SectionPresets => "section.presets",
        SectionSandbox => "section.sandbox",
        SectionSystem => "section.system",
        SectionEffects => "section.effects",
        SectionEffectsCore => "section.effects.core",
        SectionEffectsTransitions => "section.effects.transitions",
        SectionEffectsRendering => "section.effects.rendering",
        BadgeCustom => "badge.custom",
        BadgeRequiresPages => "badge.requires_pages",
        BadgeOsReduced => "badge.os_reduced",
        BadgeOsNormal => "badge.os_normal",
        BadgeNativeHz => "badge.native_hz",
        BadgeFpsCap => "badge.fps_cap" (fn badge_fps_cap(fps)),
        BadgeSprings => "badge.springs",
        BadgeEased => "badge.eased",
        BadgeInstant => "badge.instant",
        BadgeSlide => "badge.slide",
        BadgeFadeOnly => "badge.fade_only",
        ActionReset => "action.reset",
        ActionReplay => "action.replay",
        ActionIgnoreOs => "action.ignore_os",
        ActionOpenAcrylic => "action.open_acrylic",
        TooltipResetDefaults => "tooltip.reset_defaults",
        TooltipDecrease => "tooltip.decrease",
        TooltipIncrease => "tooltip.increase",
        PresetUltraName => "preset.ultra.name",
        PresetUltraTag => "preset.ultra.tag",
        PresetUltraDesc => "preset.ultra.desc",
        PresetBalancedName => "preset.balanced.name",
        PresetBalancedTag => "preset.balanced.tag",
        PresetBalancedDesc => "preset.balanced.desc",
        PresetLowEndName => "preset.low_end.name",
        PresetLowEndTag => "preset.low_end.tag",
        PresetLowEndDesc => "preset.low_end.desc",
        PresetMinimalName => "preset.minimal.name",
        PresetMinimalTag => "preset.minimal.tag",
        PresetMinimalDesc => "preset.minimal.desc",
        PresetOffName => "preset.off.name",
        PresetOffTag => "preset.off.tag",
        PresetOffDesc => "preset.off.desc",
        SandboxSwitchLabel => "sandbox.switch_label",
        SandboxSegA => "sandbox.seg_a",
        SandboxSegB => "sandbox.seg_b",
        SandboxSegC => "sandbox.seg_c",
        SandboxCardTitle => "sandbox.card_title",
        SandboxChip1 => "sandbox.chip_1",
        SandboxChip2 => "sandbox.chip_2",
        SandboxChip3 => "sandbox.chip_3",
        ReducedLabel => "reduced.label",
        ReducedFollowSystem => "reduced.follow_system",
        ReducedAlwaysReduce => "reduced.always_reduce",
        ReducedIgnoreSystem => "reduced.ignore_system",
        ReducedOverrideTitle => "reduced.override_title",
        ReducedOverrideDesc => "reduced.override_desc",
        ReducedPausedDesc => "reduced.paused_desc",
        SpeedLabel => "speed.label",
        SpeedHint => "speed.hint",
        FpsLabel => "fps.label",
        FpsNative => "fps.native",
        Fps60 => "fps.60",
        Fps30 => "fps.30",
        Fps20 => "fps.20",
        ToggleSpringsTitle => "toggle.springs.title",
        ToggleSmoothScrollTitle => "toggle.smooth_scroll.title",
        ToggleControlsTitle => "toggle.controls.title",
        TogglePagesTitle => "toggle.pages.title",
        ToggleSlidesTitle => "toggle.slides.title",
        ToggleStaggerTitle => "toggle.stagger.title",
        TogglePanelsTitle => "toggle.panels.title",
        ToggleOverlaysTitle => "toggle.overlays.title",
        ToggleOobeTitle => "toggle.oobe.title",
        ToggleShadowsTitle => "toggle.shadows.title",
        ToggleCursorTitle => "toggle.cursor.title",
    }
}

pawsh_core::define_catalog! {
    /// Command palette localization keys for `pawsh.motion` under the `cmd.*` namespace.
    pub catalog MotionCmdKey (namespace = "cmd", catalog = "cmd") {
        CyclePresetTitle => "pawsh.motion.cycle_preset.title",
        CyclePresetDesc => "pawsh.motion.cycle_preset.desc",
        ToggleLowEndTitle => "pawsh.motion.toggle_low_end.title",
        ToggleLowEndDesc => "pawsh.motion.toggle_low_end.desc",
        ToggleSmoothScrollingTitle => "pawsh.motion.toggle_smooth_scrolling.title",
        ToggleSmoothScrollingDesc => "pawsh.motion.toggle_smooth_scrolling.desc",
        ToggleReduceMotionTitle => "pawsh.motion.toggle_reduce_motion.title",
        ToggleReduceMotionDesc => "pawsh.motion.toggle_reduce_motion.desc",
        ToggleCursorBreathingTitle => "pawsh.motion.toggle_cursor_breathing.title",
        ToggleCursorBreathingDesc => "pawsh.motion.toggle_cursor_breathing.desc",
        OpenSettingsTitle => "pawsh.motion.open_settings.title",
        OpenSettingsDesc => "pawsh.motion.open_settings.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = MotionKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = MotionKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = MotionCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = MotionCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(MotionKey::BUNDLES, MotionCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(MotionKey);
        pawsh_core::assert_catalog_valid!(MotionCmdKey);
    }
}
