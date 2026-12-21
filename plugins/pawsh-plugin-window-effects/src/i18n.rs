//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.window_effects`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "window_effects",
    Locale::En,
    &[
        ("tab.acrylic", "Acrylic"),
        ("section.backdrop", "BACKDROP"),
        ("section.window_opacity", "WINDOW OPACITY"),
        ("section.chrome_opacity", "CHROME OPACITY"),
        ("section.blur_radius", "IN-APP BLUR RADIUS"),
        ("section.terminal_padding", "TERMINAL PADDING"),
        ("section.pane_effects", "PANE EFFECTS"),
        ("mode.acrylic", "Acrylic"),
        ("mode.transparent", "Transparent"),
        ("mode.glass", "Glass"),
        ("mode.opaque", "Opaque"),
        (
            "hint.opaque_disabled",
            "Opacity controls apply in Acrylic or Transparent mode.",
        ),
        (
            "hint.blur_acrylic_only",
            "In-app blur radius applies in Acrylic mode.",
        ),
        (
            "hint.low_legibility",
            "Low opacity may reduce legibility over bright wallpapers.",
        ),
        ("toggle.focus_glow.title", "Focus Glow"),
        (
            "toggle.focus_glow.desc",
            "Subtle accent edge on the active split pane",
        ),
        ("toggle.dim_unfocused.title", "Dim Unfocused Panes"),
        (
            "toggle.dim_unfocused.desc",
            "Gentle veil over inactive panes in split view",
        ),
        ("popover.title", "BACKDROP & OPACITY"),
        ("popover.open_settings", "Appearance Settings…"),
        ("statusbar.tooltip", "Backdrop & Opacity"),
        ("badge.glass", "Glass {pct}%"),
        ("badge.opaque", "Opaque"),
        ("tooltip.close", "Close"),
        ("tooltip.reset_default", "Reset to theme default"),
        ("tooltip.decrease", "Decrease"),
        ("tooltip.increase", "Increase"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "window_effects",
    Locale::ZhCn,
    &[
        ("tab.acrylic", "亚克力"),
        ("section.backdrop", "背景材质"),
        ("section.window_opacity", "窗口不透明度"),
        ("section.chrome_opacity", "界面不透明度"),
        ("section.blur_radius", "应用内模糊半径"),
        ("section.terminal_padding", "终端内边距"),
        ("section.pane_effects", "窗格视觉效果"),
        ("mode.acrylic", "亚克力"),
        ("mode.transparent", "透明玻璃"),
        ("mode.glass", "玻璃"),
        ("mode.opaque", "纯色不透明"),
        (
            "hint.opaque_disabled",
            "不透明度选项仅在亚克力或透明玻璃模式下生效。",
        ),
        (
            "hint.blur_acrylic_only",
            "应用内模糊半径仅在亚克力模式下生效。",
        ),
        (
            "hint.low_legibility",
            "较低的不透明度可能在浅色壁纸上降低文字可读性。",
        ),
        ("toggle.focus_glow.title", "焦点辉光"),
        (
            "toggle.focus_glow.desc",
            "在当前聚焦分屏窗格边缘显示柔和强调边框",
        ),
        ("toggle.dim_unfocused.title", "弱化非聚焦窗格"),
        (
            "toggle.dim_unfocused.desc",
            "在分屏视图中对非活动窗格叠加轻微遮罩",
        ),
        ("popover.title", "背景与透明度"),
        ("popover.open_settings", "外观与特效设置…"),
        ("statusbar.tooltip", "背景材质与不透明度"),
        ("badge.glass", "玻璃 {pct}%"),
        ("badge.opaque", "纯色"),
        ("tooltip.close", "关闭"),
        ("tooltip.reset_default", "恢复主题默认值"),
        ("tooltip.decrease", "减小"),
        ("tooltip.increase", "增大"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        (
            "pawsh.window_effects.cycle_backdrop.title",
            "Cycle Backdrop Mode",
        ),
        (
            "pawsh.window_effects.cycle_backdrop.desc",
            "Cycle window surface between Acrylic, Transparent, and Opaque",
        ),
        (
            "pawsh.window_effects.toggle_popover.title",
            "Toggle Backdrop & Opacity Popover",
        ),
        (
            "pawsh.window_effects.toggle_popover.desc",
            "Open quick backdrop mode and window opacity controls",
        ),
        (
            "pawsh.window_effects.open_settings.title",
            "Open Acrylic & Surface Settings",
        ),
        (
            "pawsh.window_effects.open_settings.desc",
            "Open Preferences to the Acrylic & Window Effects tab",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        (
            "pawsh.window_effects.cycle_backdrop.title",
            "切换背景材质模式",
        ),
        (
            "pawsh.window_effects.cycle_backdrop.desc",
            "在亚克力、透明玻璃与纯色不透明之间循环切换",
        ),
        (
            "pawsh.window_effects.toggle_popover.title",
            "切换背景与透明度浮窗",
        ),
        (
            "pawsh.window_effects.toggle_popover.desc",
            "打开快速背景材质与窗口不透明度调节面板",
        ),
        (
            "pawsh.window_effects.open_settings.title",
            "打开亚克力与特效设置",
        ),
        (
            "pawsh.window_effects.open_settings.desc",
            "打开偏好设置中的亚克力与窗口特效标签页",
        ),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
