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
        ("section.wallpaper", "BACKGROUND IMAGE / WALLPAPER"),
        ("section.shaders", "VISUAL SHADER PRESETS"),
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
        ("wallpaper.path.title", "Image Path"),
        (
            "wallpaper.path.placeholder",
            "Path to PNG, JPG, or WebP wallpaper…",
        ),
        ("wallpaper.status.none", "None"),
        ("wallpaper.status.ready", "Active"),
        ("wallpaper.status.missing", "File Not Found"),
        ("wallpaper.fit.title", "Image Fit Mode"),
        ("wallpaper.fit.cover", "Cover"),
        ("wallpaper.fit.contain", "Contain"),
        ("wallpaper.fit.fill", "Fill"),
        ("wallpaper.fit.tile", "Tile"),
        ("wallpaper.fit.center", "Center"),
        ("wallpaper.opacity.title", "Wallpaper Opacity"),
        ("wallpaper.blur.title", "Wallpaper Blur"),
        ("wallpaper.tint.title", "Color Tint"),
        ("wallpaper.tint.placeholder", "#0B0E14 (optional)"),
        ("wallpaper.tint.none", "None"),
        ("wallpaper.tint.invalid", "Invalid Hex"),
        ("wallpaper.tint_opacity.title", "Tint Strength"),
        (
            "wallpaper.preview.summary",
            "Fit: {fit} · Opacity {opacity}% · Blur {blur} px",
        ),
        (
            "wallpaper.preview.empty",
            "Set a local image path to render a custom terminal backdrop with optional blur and color tint.",
        ),
        ("shader.preset.none", "None"),
        ("shader.preset.subtle_crt", "Subtle CRT"),
        ("shader.preset.soft_bloom", "Soft Bloom"),
        ("shader.preset.cursor_trail", "Cursor Trail"),
        (
            "shader.desc.none",
            "Post-processing disabled for maximum clarity and lowest GPU overhead.",
        ),
        (
            "shader.desc.subtle_crt",
            "Gentle scanline texture and soft corner vignette inspired by classic phosphor displays.",
        ),
        (
            "shader.desc.soft_bloom",
            "Subtle luminous halo around bright ANSI foreground text and accents.",
        ),
        (
            "shader.desc.cursor_trail",
            "Smooth kinetic motion trail following rapid cursor jumps across the terminal grid.",
        ),
        ("shader.intensity.title", "Effect Intensity"),
        ("shader.preview.active", "Preview · {preset} ({intensity}%)"),
        ("shader.preview.scanlines", "Scanlines {pct}%"),
        ("shader.preview.bloom", "Bloom {radius} px"),
        ("shader.preview.trail", "Decay {ms} ms"),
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
        ("section.wallpaper", "自定义背景图片 / 壁纸"),
        ("section.shaders", "视觉后处理 / 着色器预设"),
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
        ("wallpaper.path.title", "壁纸图片路径"),
        (
            "wallpaper.path.placeholder",
            "输入 PNG、JPG 或 WebP 图片路径…",
        ),
        ("wallpaper.status.none", "未设置"),
        ("wallpaper.status.ready", "已生效"),
        ("wallpaper.status.missing", "文件不存在"),
        ("wallpaper.fit.title", "填充方式"),
        ("wallpaper.fit.cover", "覆盖"),
        ("wallpaper.fit.contain", "包含"),
        ("wallpaper.fit.fill", "拉伸"),
        ("wallpaper.fit.tile", "平铺"),
        ("wallpaper.fit.center", "居中"),
        ("wallpaper.opacity.title", "壁纸不透明度"),
        ("wallpaper.blur.title", "壁纸模糊半径"),
        ("wallpaper.tint.title", "色调叠加"),
        ("wallpaper.tint.placeholder", "#0B0E14（可选）"),
        ("wallpaper.tint.none", "无"),
        ("wallpaper.tint.invalid", "色值无效"),
        ("wallpaper.tint_opacity.title", "叠加强度"),
        (
            "wallpaper.preview.summary",
            "模式：{fit} · 不透明度 {opacity}% · 模糊 {blur} px",
        ),
        (
            "wallpaper.preview.empty",
            "设置本地图片路径即可为终端渲染自定义壁纸，并支持高斯模糊与色调叠加。",
        ),
        ("shader.preset.none", "关闭"),
        ("shader.preset.subtle_crt", "柔和 CRT"),
        ("shader.preset.soft_bloom", "柔光辉映"),
        ("shader.preset.cursor_trail", "光标拖尾"),
        (
            "shader.desc.none",
            "关闭所有视觉后处理效果，保持最锐利文字与最低 GPU 占用。",
        ),
        (
            "shader.desc.subtle_crt",
            "轻微扫描线纹理与柔和暗角效果，致敬经典荧光屏质感。",
        ),
        (
            "shader.desc.soft_bloom",
            "为高亮 ANSI 终端文字与强调元素添加柔和辉光晕染。",
        ),
        (
            "shader.desc.cursor_trail",
            "光标在终端网格间快速跳转时呈现流畅的动态残影拖尾。",
        ),
        ("shader.intensity.title", "效果强度"),
        ("shader.preview.active", "预览 · {preset}（{intensity}%）"),
        ("shader.preview.scanlines", "扫描线 {pct}%"),
        ("shader.preview.bloom", "辉光半径 {radius} px"),
        ("shader.preview.trail", "衰减 {ms} ms"),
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
            "Open Preferences to the Acrylic, Wallpaper & Visual Shaders tab",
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
            "打开偏好设置中的亚克力、壁纸与视觉着色器标签页",
        ),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
