//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.window_effects`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.window_effects` (`window_effects.*`).
    pub catalog WindowEffectsKey (namespace = "window_effects", catalog = "window_effects") {
        TabAcrylic => "tab.acrylic",
        TabDescription => "tab.description",
        SubBackdropTitle => "submenu.backdrop.title",
        SubBackdropDesc => "submenu.backdrop.desc",
        SubPanesTitle => "submenu.panes.title",
        SubPanesDesc => "submenu.panes.desc",
        SubWallpaperTitle => "submenu.wallpaper.title",
        SubWallpaperDesc => "submenu.wallpaper.desc",
        SubShadersTitle => "submenu.shaders.title",
        SubShadersDesc => "submenu.shaders.desc",
        OverviewOpacityBadge => "overview.opacity_badge" (fn overview_opacity_badge(win, chrome)),
        OverviewBlurBadge => "overview.blur_badge" (fn overview_blur_badge(blur)),
        OverviewPaddingBadge => "overview.padding_badge" (fn overview_padding_badge(pad)),
        OverviewWallpaperBadge => "overview.wallpaper_badge" (fn overview_wallpaper_badge(status)),
        OverviewShaderBadge => "overview.shader_badge" (fn overview_shader_badge(preset)),
        SectionBackdrop => "section.backdrop",
        SectionWindowOpacity => "section.window_opacity",
        SectionChromeOpacity => "section.chrome_opacity",
        SectionBlurRadius => "section.blur_radius",
        SectionTerminalPadding => "section.terminal_padding",
        SectionPaneEffects => "section.pane_effects",
        SectionWallpaper => "section.wallpaper",
        SectionShaders => "section.shaders",
        ModeAcrylic => "mode.acrylic",
        ModeTransparent => "mode.transparent",
        ModeGlass => "mode.glass",
        ModeOpaque => "mode.opaque",
        HintLowLegibility => "hint.low_legibility",
        ToggleFocusGlowTitle => "toggle.focus_glow.title",
        ToggleDimUnfocusedTitle => "toggle.dim_unfocused.title",
        WallpaperPathTitle => "wallpaper.path.title",
        WallpaperPathPlaceholder => "wallpaper.path.placeholder",
        WallpaperStatusNone => "wallpaper.status.none",
        WallpaperStatusReady => "wallpaper.status.ready",
        WallpaperStatusMissing => "wallpaper.status.missing",
        WallpaperFitTitle => "wallpaper.fit.title",
        WallpaperFitCover => "wallpaper.fit.cover",
        WallpaperFitContain => "wallpaper.fit.contain",
        WallpaperFitFill => "wallpaper.fit.fill",
        WallpaperFitTile => "wallpaper.fit.tile",
        WallpaperFitCenter => "wallpaper.fit.center",
        WallpaperOpacityTitle => "wallpaper.opacity.title",
        WallpaperBlurTitle => "wallpaper.blur.title",
        WallpaperTintTitle => "wallpaper.tint.title",
        WallpaperTintPlaceholder => "wallpaper.tint.placeholder",
        WallpaperTintNone => "wallpaper.tint.none",
        WallpaperTintInvalid => "wallpaper.tint.invalid",
        WallpaperTintOpacityTitle => "wallpaper.tint_opacity.title",
        WallpaperPreviewSummary => "wallpaper.preview.summary" (fn wallpaper_preview_summary(fit, opacity, blur)),
        ShaderPresetNone => "shader.preset.none",
        ShaderPresetSubtleCrt => "shader.preset.subtle_crt",
        ShaderPresetSoftBloom => "shader.preset.soft_bloom",
        ShaderPresetCursorTrail => "shader.preset.cursor_trail",
        ShaderDescNone => "shader.desc.none",
        ShaderDescSubtleCrt => "shader.desc.subtle_crt",
        ShaderDescSoftBloom => "shader.desc.soft_bloom",
        ShaderDescCursorTrail => "shader.desc.cursor_trail",
        ShaderIntensityTitle => "shader.intensity.title",
        ShaderPreviewActive => "shader.preview.active" (fn shader_preview_active(preset, intensity)),
        ShaderPreviewScanlines => "shader.preview.scanlines" (fn shader_preview_scanlines(pct)),
        ShaderPreviewBloom => "shader.preview.bloom" (fn shader_preview_bloom(radius)),
        ShaderPreviewTrail => "shader.preview.trail" (fn shader_preview_trail(ms)),
        PopoverTitle => "popover.title",
        PopoverOpenSettings => "popover.open_settings",
        StatusbarTooltip => "statusbar.tooltip",
        BadgeGlass => "badge.glass" (fn badge_glass(pct)),
        BadgeOpaque => "badge.opaque",
        TooltipClose => "tooltip.close",
        TooltipResetDefault => "tooltip.reset_default",
        TooltipDecrease => "tooltip.decrease",
        TooltipIncrease => "tooltip.increase",
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.window_effects` (`cmd.*`).
    pub catalog WindowEffectsCmdKey (namespace = "cmd", catalog = "cmd") {
        CycleBackdropTitle => "pawsh.window_effects.cycle_backdrop.title",
        CycleBackdropDesc => "pawsh.window_effects.cycle_backdrop.desc",
        TogglePopoverTitle => "pawsh.window_effects.toggle_popover.title",
        TogglePopoverDesc => "pawsh.window_effects.toggle_popover.desc",
        OpenSettingsTitle => "pawsh.window_effects.open_settings.title",
        OpenSettingsDesc => "pawsh.window_effects.open_settings.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = WindowEffectsKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = WindowEffectsKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = WindowEffectsCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = WindowEffectsCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(WindowEffectsKey::BUNDLES, WindowEffectsCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_effects_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(WindowEffectsKey);
        pawsh_core::assert_catalog_valid!(WindowEffectsCmdKey);
    }
}
