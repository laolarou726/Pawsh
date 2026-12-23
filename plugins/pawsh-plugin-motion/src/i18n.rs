//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.motion`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation keys for the `motion.*` namespace.
    pub catalog MotionKey (namespace = "motion") {
        PluginName => "plugin.name" {
            en: "Smooth Motion",
            zh_cn: "平滑动效",
        },
        PluginDesc => "plugin.desc" {
            en: "Frame-paced animations and performance presets.",
            zh_cn: "帧率同步动画与性能预设。",
        },
        TabTitle => "tab.title" {
            en: "Motion",
            zh_cn: "动效",
        },
        SectionPresets => "section.presets" {
            en: "Performance Preset",
            zh_cn: "性能预设",
        },
        SectionSandbox => "section.sandbox" {
            en: "Live Preview Sandbox",
            zh_cn: "实时交互预览",
        },
        SectionSystem => "section.system" {
            en: "System & Frame Pacing",
            zh_cn: "系统与帧率控制",
        },
        SectionEffects => "section.effects" {
            en: "Animation Effects",
            zh_cn: "动效开关",
        },
        SectionEffectsCore => "section.effects.core" {
            en: "Core Physics & Controls",
            zh_cn: "核心物理与控件",
        },
        SectionEffectsTransitions => "section.effects.transitions" {
            en: "Transitions & Layout",
            zh_cn: "过渡与面板展开",
        },
        SectionEffectsRendering => "section.effects.rendering" {
            en: "Rendering & Efficiency",
            zh_cn: "渲染与能效",
        },
        BadgeCustom => "badge.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        BadgeRequiresPages => "badge.requires_pages" {
            en: "Needs Page Transitions",
            zh_cn: "需开启页面过渡",
        },
        BadgeOsReduced => "badge.os_reduced" {
            en: "OS: Reduced",
            zh_cn: "系统：减弱动效",
        },
        BadgeOsNormal => "badge.os_normal" {
            en: "OS: Normal",
            zh_cn: "系统：正常",
        },
        BadgeNativeHz => "badge.native_hz" {
            en: "Native Hz",
            zh_cn: "原生刷新率",
        },
        BadgeFpsCap => "badge.fps_cap" (fn badge_fps_cap(fps)) {
            en: "{fps} FPS",
            zh_cn: "{fps} FPS",
        },
        BadgeSprings => "badge.springs" {
            en: "Springs",
            zh_cn: "物理弹簧",
        },
        BadgeEased => "badge.eased" {
            en: "Ease-Out",
            zh_cn: "轻缓动",
        },
        BadgeInstant => "badge.instant" {
            en: "Instant",
            zh_cn: "零延迟",
        },
        BadgeSlide => "badge.slide" {
            en: "Slide",
            zh_cn: "方向滑动",
        },
        BadgeFadeOnly => "badge.fade_only" {
            en: "Fade-Only",
            zh_cn: "仅淡入淡出",
        },
        ActionReset => "action.reset" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },
        ActionReplay => "action.replay" {
            en: "Replay",
            zh_cn: "重播预览",
        },
        ActionIgnoreOs => "action.ignore_os" {
            en: "Ignore OS",
            zh_cn: "忽略系统",
        },
        ActionOpenAcrylic => "action.open_acrylic" {
            en: "Acrylic Settings →",
            zh_cn: "前往亚克力设置 →",
        },
        TooltipResetDefaults => "tooltip.reset_defaults" {
            en: "Reset to Balanced",
            zh_cn: "恢复为均衡预设",
        },
        TooltipDecrease => "tooltip.decrease" {
            en: "Decrease",
            zh_cn: "减小",
        },
        TooltipIncrease => "tooltip.increase" {
            en: "Increase",
            zh_cn: "增大",
        },
        PresetUltraName => "preset.ultra.name" {
            en: "Ultra",
            zh_cn: "极致",
        },
        PresetUltraTag => "preset.ultra.tag" {
            en: "Native Hz",
            zh_cn: "原生高刷",
        },
        PresetUltraDesc => "preset.ultra.desc" {
            en: "Full animations",
            zh_cn: "完整动画",
        },
        PresetBalancedName => "preset.balanced.name" {
            en: "Balanced",
            zh_cn: "均衡",
        },
        PresetBalancedTag => "preset.balanced.tag" {
            en: "Recommended",
            zh_cn: "推荐",
        },
        PresetBalancedDesc => "preset.balanced.desc" {
            en: "Smooth transitions with springs",
            zh_cn: "流畅过渡与弹簧动效",
        },
        PresetLowEndName => "preset.low_end.name" {
            en: "Low-End PC",
            zh_cn: "低配优化",
        },
        PresetLowEndTag => "preset.low_end.tag" {
            en: "30 FPS",
            zh_cn: "30 FPS",
        },
        PresetLowEndDesc => "preset.low_end.desc" {
            en: "Fades only",
            zh_cn: "仅淡入淡出",
        },
        PresetMinimalName => "preset.minimal.name" {
            en: "Minimal",
            zh_cn: "极简",
        },
        PresetMinimalTag => "preset.minimal.tag" {
            en: "Fast Fade",
            zh_cn: "快速淡变",
        },
        PresetMinimalDesc => "preset.minimal.desc" {
            en: "Quick fades at 30 FPS",
            zh_cn: "30 FPS 快速淡变",
        },
        PresetOffName => "preset.off.name" {
            en: "Off",
            zh_cn: "关闭",
        },
        PresetOffTag => "preset.off.tag" {
            en: "0 ms",
            zh_cn: "0 ms",
        },
        PresetOffDesc => "preset.off.desc" {
            en: "No animations",
            zh_cn: "无动画",
        },
        SandboxSwitchLabel => "sandbox.switch_label" {
            en: "Control Spring",
            zh_cn: "控件弹簧",
        },
        SandboxSegA => "sandbox.seg_a" {
            en: "Overview",
            zh_cn: "概览",
        },
        SandboxSegB => "sandbox.seg_b" {
            en: "Terminal",
            zh_cn: "终端",
        },
        SandboxSegC => "sandbox.seg_c" {
            en: "Remote",
            zh_cn: "远程",
        },
        SandboxCardTitle => "sandbox.card_title" {
            en: "Page & Stagger Transition",
            zh_cn: "页面与交错过渡预览",
        },
        SandboxChip1 => "sandbox.chip_1" {
            en: "Header",
            zh_cn: "标题",
        },
        SandboxChip2 => "sandbox.chip_2" {
            en: "Content",
            zh_cn: "内容",
        },
        SandboxChip3 => "sandbox.chip_3" {
            en: "Actions",
            zh_cn: "操作",
        },
        ReducedLabel => "reduced.label" {
            en: "Reduced Motion",
            zh_cn: "减弱动态效果",
        },
        ReducedFollowSystem => "reduced.follow_system" {
            en: "Follow OS",
            zh_cn: "跟随系统",
        },
        ReducedAlwaysReduce => "reduced.always_reduce" {
            en: "Always Reduce",
            zh_cn: "始终减弱",
        },
        ReducedIgnoreSystem => "reduced.ignore_system" {
            en: "Ignore OS",
            zh_cn: "忽略系统",
        },
        ReducedOverrideTitle => "reduced.override_title" {
            en: "Reduced Motion Active",
            zh_cn: "已启用减弱动态效果",
        },
        ReducedOverrideDesc => "reduced.override_desc" {
            en: "System reduced motion is active.",
            zh_cn: "系统已开启减弱动态效果。",
        },
        ReducedPausedDesc => "reduced.paused_desc" {
            en: "Animations are paused by the current preset or reduced motion setting.",
            zh_cn: "当前预设或减弱动态效果已暂停动画。",
        },
        SpeedLabel => "speed.label" {
            en: "Animation Speed",
            zh_cn: "动画速度倍率",
        },
        SpeedHint => "speed.hint" {
            en: "0.25× to 2.0×",
            zh_cn: "0.25× 至 2.0×",
        },
        FpsLabel => "fps.label" {
            en: "Frame Rate Cap",
            zh_cn: "动画帧率上限",
        },
        FpsNative => "fps.native" {
            en: "Native",
            zh_cn: "原生",
        },
        Fps60 => "fps.60" {
            en: "60 FPS",
            zh_cn: "60 FPS",
        },
        Fps30 => "fps.30" {
            en: "30 FPS",
            zh_cn: "30 FPS",
        },
        Fps20 => "fps.20" {
            en: "20 FPS",
            zh_cn: "20 FPS",
        },
        ToggleSpringsTitle => "toggle.springs.title" {
            en: "Spring Motion",
            zh_cn: "弹簧动效",
        },
        ToggleSmoothScrollTitle => "toggle.smooth_scroll.title" {
            en: "Smooth Scrolling",
            zh_cn: "平滑滚动",
        },
        ToggleControlsTitle => "toggle.controls.title" {
            en: "Control Animations",
            zh_cn: "控件动效",
        },
        TogglePagesTitle => "toggle.pages.title" {
            en: "Page & Tab Transitions",
            zh_cn: "页面与标签切换过渡",
        },
        ToggleSlidesTitle => "toggle.slides.title" {
            en: "Slide Transitions",
            zh_cn: "滑动过渡",
        },
        ToggleStaggerTitle => "toggle.stagger.title" {
            en: "Staggered Entrances",
            zh_cn: "交错入场",
        },
        TogglePanelsTitle => "toggle.panels.title" {
            en: "Sidebar & Drawer Glide",
            zh_cn: "侧边栏与抽屉平滑展开",
        },
        ToggleOverlaysTitle => "toggle.overlays.title" {
            en: "Overlay Transitions",
            zh_cn: "弹窗与浮层动效",
        },
        ToggleOobeTitle => "toggle.oobe.title" {
            en: "Simplified Setup Animations",
            zh_cn: "简化向导动效",
        },
        ToggleShadowsTitle => "toggle.shadows.title" {
            en: "Animated Elevation Shadows",
            zh_cn: "动态层级阴影",
        },
        ToggleCursorTitle => "toggle.cursor.title" {
            en: "Breathing Terminal Cursor",
            zh_cn: "光标呼吸动效",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command palette localization keys for `pawsh.motion` under the `cmd.*` namespace.
    pub catalog MotionCmdKey (namespace = "cmd") {
        CyclePresetTitle => "pawsh.motion.cycle_preset.title" {
            en: "Cycle Motion Preset",
            zh_cn: "切换动效性能预设",
        },
        CyclePresetDesc => "pawsh.motion.cycle_preset.desc" {
            en: "Cycle animation preset",
            zh_cn: "循环切换动效预设",
        },
        ToggleLowEndTitle => "pawsh.motion.toggle_low_end.title" {
            en: "Toggle Low-End PC Motion Mode",
            zh_cn: "切换低配电脑动效模式",
        },
        ToggleLowEndDesc => "pawsh.motion.toggle_low_end.desc" {
            en: "Toggle low-end PC motion preset",
            zh_cn: "切换低配优化动效预设",
        },
        ToggleSmoothScrollingTitle => "pawsh.motion.toggle_smooth_scrolling.title" {
            en: "Toggle Smooth Scrolling",
            zh_cn: "切换平滑滚动",
        },
        ToggleSmoothScrollingDesc => "pawsh.motion.toggle_smooth_scrolling.desc" {
            en: "Toggle smooth or instant scrolling",
            zh_cn: "切换平滑滚动与即时滚动",
        },
        ToggleReduceMotionTitle => "pawsh.motion.toggle_reduce_motion.title" {
            en: "Toggle Reduce Motion",
            zh_cn: "切换减弱动态效果",
        },
        ToggleReduceMotionDesc => "pawsh.motion.toggle_reduce_motion.desc" {
            en: "Toggle animations on or off",
            zh_cn: "开启或关闭动画效果",
        },
        ToggleCursorBreathingTitle => "pawsh.motion.toggle_cursor_breathing.title" {
            en: "Toggle Breathing Cursor",
            zh_cn: "切换光标呼吸动效",
        },
        ToggleCursorBreathingDesc => "pawsh.motion.toggle_cursor_breathing.desc" {
            en: "Toggle smooth fade or standard cursor blink",
            zh_cn: "切换渐变呼吸或普通闪烁光标",
        },
        OpenSettingsTitle => "pawsh.motion.open_settings.title" {
            en: "Open Motion Settings",
            zh_cn: "打开动效设置",
        },
        OpenSettingsDesc => "pawsh.motion.open_settings.desc" {
            en: "Configure animation presets and effects",
            zh_cn: "配置动效预设与开关",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = MotionKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = MotionKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = MotionCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = MotionCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(MotionKey);
        pawsh_core::assert_catalog_valid!(MotionCmdKey);
    }
}
