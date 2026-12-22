//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.window_effects`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.window_effects` (`window_effects.*`).
    pub catalog WindowEffectsKey (namespace = "window_effects") {
        TabAcrylic => "tab.acrylic" {
            en: "Acrylic",
            zh_cn: "亚克力",
        },
        SectionBackdrop => "section.backdrop" {
            en: "BACKDROP",
            zh_cn: "背景材质",
        },
        SectionWindowOpacity => "section.window_opacity" {
            en: "WINDOW OPACITY",
            zh_cn: "窗口不透明度",
        },
        SectionChromeOpacity => "section.chrome_opacity" {
            en: "CHROME OPACITY",
            zh_cn: "界面不透明度",
        },
        SectionBlurRadius => "section.blur_radius" {
            en: "IN-APP BLUR RADIUS",
            zh_cn: "应用内模糊半径",
        },
        SectionTerminalPadding => "section.terminal_padding" {
            en: "TERMINAL PADDING",
            zh_cn: "终端内边距",
        },
        SectionPaneEffects => "section.pane_effects" {
            en: "PANE EFFECTS",
            zh_cn: "窗格视觉效果",
        },
        SectionWallpaper => "section.wallpaper" {
            en: "BACKGROUND IMAGE / WALLPAPER",
            zh_cn: "自定义背景图片 / 壁纸",
        },
        SectionShaders => "section.shaders" {
            en: "VISUAL SHADER PRESETS",
            zh_cn: "视觉后处理 / 着色器预设",
        },
        ModeAcrylic => "mode.acrylic" {
            en: "Acrylic",
            zh_cn: "亚克力",
        },
        ModeTransparent => "mode.transparent" {
            en: "Transparent",
            zh_cn: "透明玻璃",
        },
        ModeGlass => "mode.glass" {
            en: "Glass",
            zh_cn: "玻璃",
        },
        ModeOpaque => "mode.opaque" {
            en: "Opaque",
            zh_cn: "纯色不透明",
        },
        HintLowLegibility => "hint.low_legibility" {
            en: "Low opacity may reduce legibility over bright wallpapers.",
            zh_cn: "较低的不透明度可能在浅色壁纸上降低文字可读性。",
        },
        ToggleFocusGlowTitle => "toggle.focus_glow.title" {
            en: "Focus Glow",
            zh_cn: "焦点辉光",
        },
        ToggleDimUnfocusedTitle => "toggle.dim_unfocused.title" {
            en: "Dim Unfocused Panes",
            zh_cn: "弱化非聚焦窗格",
        },
        WallpaperPathTitle => "wallpaper.path.title" {
            en: "Image Path",
            zh_cn: "壁纸图片路径",
        },
        WallpaperPathPlaceholder => "wallpaper.path.placeholder" {
            en: "Path to PNG, JPG, or WebP wallpaper…",
            zh_cn: "输入 PNG、JPG 或 WebP 图片路径…",
        },
        WallpaperStatusNone => "wallpaper.status.none" {
            en: "None",
            zh_cn: "未设置",
        },
        WallpaperStatusReady => "wallpaper.status.ready" {
            en: "Active",
            zh_cn: "已生效",
        },
        WallpaperStatusMissing => "wallpaper.status.missing" {
            en: "File Not Found",
            zh_cn: "文件不存在",
        },
        WallpaperFitTitle => "wallpaper.fit.title" {
            en: "Image Fit Mode",
            zh_cn: "填充方式",
        },
        WallpaperFitCover => "wallpaper.fit.cover" {
            en: "Cover",
            zh_cn: "覆盖",
        },
        WallpaperFitContain => "wallpaper.fit.contain" {
            en: "Contain",
            zh_cn: "包含",
        },
        WallpaperFitFill => "wallpaper.fit.fill" {
            en: "Fill",
            zh_cn: "拉伸",
        },
        WallpaperFitTile => "wallpaper.fit.tile" {
            en: "Tile",
            zh_cn: "平铺",
        },
        WallpaperFitCenter => "wallpaper.fit.center" {
            en: "Center",
            zh_cn: "居中",
        },
        WallpaperOpacityTitle => "wallpaper.opacity.title" {
            en: "Wallpaper Opacity",
            zh_cn: "壁纸不透明度",
        },
        WallpaperBlurTitle => "wallpaper.blur.title" {
            en: "Wallpaper Blur",
            zh_cn: "壁纸模糊半径",
        },
        WallpaperTintTitle => "wallpaper.tint.title" {
            en: "Color Tint",
            zh_cn: "色调叠加",
        },
        WallpaperTintPlaceholder => "wallpaper.tint.placeholder" {
            en: "#0B0E14 (optional)",
            zh_cn: "#0B0E14（可选）",
        },
        WallpaperTintNone => "wallpaper.tint.none" {
            en: "None",
            zh_cn: "无",
        },
        WallpaperTintInvalid => "wallpaper.tint.invalid" {
            en: "Invalid Hex",
            zh_cn: "色值无效",
        },
        WallpaperTintOpacityTitle => "wallpaper.tint_opacity.title" {
            en: "Tint Strength",
            zh_cn: "叠加强度",
        },
        WallpaperPreviewSummary => "wallpaper.preview.summary" (fn wallpaper_preview_summary(fit, opacity, blur)) {
            en: "Fit: {fit} · Opacity {opacity}% · Blur {blur} px",
            zh_cn: "模式：{fit} · 不透明度 {opacity}% · 模糊 {blur} px",
        },
        ShaderPresetNone => "shader.preset.none" {
            en: "None",
            zh_cn: "关闭",
        },
        ShaderPresetSubtleCrt => "shader.preset.subtle_crt" {
            en: "Subtle CRT",
            zh_cn: "柔和 CRT",
        },
        ShaderPresetSoftBloom => "shader.preset.soft_bloom" {
            en: "Soft Bloom",
            zh_cn: "柔光辉映",
        },
        ShaderPresetCursorTrail => "shader.preset.cursor_trail" {
            en: "Cursor Trail",
            zh_cn: "光标拖尾",
        },
        ShaderDescNone => "shader.desc.none" {
            en: "Post-processing disabled for maximum clarity and lowest GPU overhead.",
            zh_cn: "关闭所有视觉后处理效果，保持最锐利文字与最低 GPU 占用。",
        },
        ShaderDescSubtleCrt => "shader.desc.subtle_crt" {
            en: "Gentle scanline texture and soft corner vignette inspired by classic phosphor displays.",
            zh_cn: "轻微扫描线纹理与柔和暗角效果，致敬经典荧光屏质感。",
        },
        ShaderDescSoftBloom => "shader.desc.soft_bloom" {
            en: "Subtle luminous halo around bright ANSI foreground text and accents.",
            zh_cn: "为高亮 ANSI 终端文字与强调元素添加柔和辉光晕染。",
        },
        ShaderDescCursorTrail => "shader.desc.cursor_trail" {
            en: "Smooth kinetic motion trail following rapid cursor jumps across the terminal grid.",
            zh_cn: "光标在终端网格间快速跳转时呈现流畅的动态残影拖尾。",
        },
        ShaderIntensityTitle => "shader.intensity.title" {
            en: "Effect Intensity",
            zh_cn: "效果强度",
        },
        ShaderPreviewActive => "shader.preview.active" (fn shader_preview_active(preset, intensity)) {
            en: "Preview · {preset} ({intensity}%)",
            zh_cn: "预览 · {preset}（{intensity}%）",
        },
        ShaderPreviewScanlines => "shader.preview.scanlines" (fn shader_preview_scanlines(pct)) {
            en: "Scanlines {pct}%",
            zh_cn: "扫描线 {pct}%",
        },
        ShaderPreviewBloom => "shader.preview.bloom" (fn shader_preview_bloom(radius)) {
            en: "Bloom {radius} px",
            zh_cn: "辉光半径 {radius} px",
        },
        ShaderPreviewTrail => "shader.preview.trail" (fn shader_preview_trail(ms)) {
            en: "Decay {ms} ms",
            zh_cn: "衰减 {ms} ms",
        },
        PopoverTitle => "popover.title" {
            en: "BACKDROP & OPACITY",
            zh_cn: "背景与透明度",
        },
        PopoverOpenSettings => "popover.open_settings" {
            en: "Appearance Settings…",
            zh_cn: "外观与特效设置…",
        },
        StatusbarTooltip => "statusbar.tooltip" {
            en: "Backdrop & Opacity",
            zh_cn: "背景材质与不透明度",
        },
        BadgeGlass => "badge.glass" (fn badge_glass(pct)) {
            en: "Glass {pct}%",
            zh_cn: "玻璃 {pct}%",
        },
        BadgeOpaque => "badge.opaque" {
            en: "Opaque",
            zh_cn: "纯色",
        },
        TooltipClose => "tooltip.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        TooltipResetDefault => "tooltip.reset_default" {
            en: "Reset to theme default",
            zh_cn: "恢复主题默认值",
        },
        TooltipDecrease => "tooltip.decrease" {
            en: "Decrease",
            zh_cn: "减小",
        },
        TooltipIncrease => "tooltip.increase" {
            en: "Increase",
            zh_cn: "增大",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.window_effects` (`cmd.*`).
    pub catalog WindowEffectsCmdKey (namespace = "cmd") {
        CycleBackdropTitle => "pawsh.window_effects.cycle_backdrop.title" {
            en: "Cycle Backdrop Mode",
            zh_cn: "切换背景材质模式",
        },
        CycleBackdropDesc => "pawsh.window_effects.cycle_backdrop.desc" {
            en: "Cycle window surface between Acrylic, Transparent, and Opaque",
            zh_cn: "在亚克力、透明玻璃与纯色不透明之间循环切换",
        },
        TogglePopoverTitle => "pawsh.window_effects.toggle_popover.title" {
            en: "Toggle Backdrop & Opacity Popover",
            zh_cn: "切换背景与透明度浮窗",
        },
        TogglePopoverDesc => "pawsh.window_effects.toggle_popover.desc" {
            en: "Open quick backdrop mode and window opacity controls",
            zh_cn: "打开快速背景材质与窗口不透明度调节面板",
        },
        OpenSettingsTitle => "pawsh.window_effects.open_settings.title" {
            en: "Open Acrylic & Surface Settings",
            zh_cn: "打开亚克力与特效设置",
        },
        OpenSettingsDesc => "pawsh.window_effects.open_settings.desc" {
            en: "Open Preferences to the Acrylic, Wallpaper & Visual Shaders tab",
            zh_cn: "打开偏好设置中的亚克力、壁纸与视觉着色器标签页",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = WindowEffectsKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = WindowEffectsKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = WindowEffectsCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = WindowEffectsCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_effects_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(WindowEffectsKey);
        pawsh_core::assert_catalog_valid!(WindowEffectsCmdKey);
    }
}
