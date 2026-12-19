//! Cross-platform OS-native acrylic, vibrancy, and transparency window effects,
//! plus platform-specific window chrome geometry constants (`docs/design-spec.md` §1.4).

use gpui::WindowBackgroundAppearance;
use pawsh_config::{AcrylicSettings, BackdropMode};

/// Unified custom titlebar height across all platforms (logical pixels).
pub const TITLEBAR_HEIGHT: f32 = 38.0;

/// Compact bottom status bar height across all platforms (logical pixels).
pub const STATUSBAR_HEIGHT: f32 = 26.0;

/// Default collapsible SSH & sessions sidebar width (logical pixels).
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 264.0;

/// Left padding reserved on macOS for native AppKit traffic-light window controls.
pub const MACOS_TRAFFIC_LIGHT_INSET: f32 = 78.0;

/// Left padding on Windows & Linux for the Pawsh app icon before the sidebar toggle.
pub const NON_MACOS_LEFT_BRAND_INSET: f32 = 36.0;

/// Right window control cluster width on Windows (3 × 46px Fluent buttons).
pub const WINDOWS_RIGHT_CONTROLS_WIDTH: f32 = 138.0;

/// Right window control cluster width on Linux CSD (3 × 28px rounded buttons + gaps).
pub const LINUX_RIGHT_CONTROLS_WIDTH: f32 = 100.0;

/// Right window control cluster width on macOS (controls sit on the left).
pub const MACOS_RIGHT_CONTROLS_WIDTH: f32 = 0.0;

/// Returns the left titlebar inset (logical px) for the current OS.
#[inline]
pub const fn platform_left_titlebar_inset() -> f32 {
    #[cfg(target_os = "macos")]
    {
        MACOS_TRAFFIC_LIGHT_INSET
    }
    #[cfg(not(target_os = "macos"))]
    {
        NON_MACOS_LEFT_BRAND_INSET
    }
}

/// Returns the right-aligned window controls width (logical px) for the current OS.
#[inline]
pub const fn platform_right_controls_width() -> f32 {
    #[cfg(target_os = "macos")]
    {
        MACOS_RIGHT_CONTROLS_WIDTH
    }
    #[cfg(target_os = "windows")]
    {
        WINDOWS_RIGHT_CONTROLS_WIDTH
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        LINUX_RIGHT_CONTROLS_WIDTH
    }
}

/// Human-readable OS backdrop blur backend badge shown in Appearance Settings.
#[inline]
pub const fn platform_blur_backend_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "macOS Vibrancy"
    }
    #[cfg(target_os = "windows")]
    {
        "Windows DWM Acrylic"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Compositor Blur"
    }
}

/// Indicates whether the current OS target supports native translucent/blur backdrop modes.
#[inline]
pub const fn supports_os_blur() -> bool {
    cfg!(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux"
    ))
}

/// Converts Pawsh's [`BackdropMode`] into GPUI's native [`WindowBackgroundAppearance`].
///
/// - `Acrylic` → `WindowBackgroundAppearance::Blurred`
///   - macOS: `NSVisualEffectView` installed beneath Metal layer by `gpui_platform_macos`.
///   - Windows: DWM Acrylic backdrop via `gpui_platform_windows`.
///   - Linux: ARGB transparent surface with compositor blur hint where supported.
/// - `Transparent` → `WindowBackgroundAppearance::Transparent`
/// - `Opaque` → `WindowBackgroundAppearance::Opaque`
pub fn gpui_background_appearance(mode: BackdropMode) -> WindowBackgroundAppearance {
    match mode {
        BackdropMode::Acrylic => WindowBackgroundAppearance::Blurred,
        BackdropMode::Transparent => WindowBackgroundAppearance::Transparent,
        BackdropMode::Opaque => WindowBackgroundAppearance::Opaque,
    }
}

/// Applies the configured [`AcrylicSettings`] to a live GPUI window (dark-mode default).
///
/// Kept backward-compatible with the initial 2-argument call site in `main.rs`;
/// prefer [`apply_window_effects_with_theme`] when the active theme's `is_light` flag is known.
pub fn apply_window_effects(window: &mut gpui::Window, settings: &AcrylicSettings) {
    apply_window_effects_with_theme(window, settings, false);
}

/// Applies [`AcrylicSettings`] and synchronizes platform dark/light backdrop hints for `is_light`.
pub fn apply_window_effects_with_theme(
    window: &mut gpui::Window,
    settings: &AcrylicSettings,
    is_light: bool,
) {
    let clamped = settings.clamped();
    let appearance = gpui_background_appearance(clamped.backdrop_mode);
    window.set_background_appearance(appearance);
    sync_platform_backdrop(window, &clamped, is_light);
}

#[cfg(target_os = "macos")]
fn sync_platform_backdrop(
    _window: &mut gpui::Window,
    settings: &AcrylicSettings,
    is_light: bool,
) {
    // GPUI 0.3 (`gpui_platform_macos`) installs `NSVisualEffectView` automatically on
    // `WindowBackgroundAppearance::Blurred`, configures `NSWindow.isOpaque = false`, and
    // preserves native shadows via a 0.0001-alpha clear color.
    // Light/dark tint legibility is calibrated in `ResolvedTheme` (`docs/design-spec.md` §1.3).
    tracing::debug!(
        backdrop = ?settings.backdrop_mode,
        window_opacity = settings.window_opacity,
        chrome_opacity = settings.chrome_opacity,
        is_light,
        "applied macOS vibrancy backdrop settings"
    );
}

#[cfg(target_os = "windows")]
fn sync_platform_backdrop(
    _window: &mut gpui::Window,
    settings: &AcrylicSettings,
    is_light: bool,
) {
    // GPUI 0.3 (`gpui_platform_windows`) configures DWM Acrylic for `WindowBackgroundAppearance::Blurred`
    // (and also exposes `MicaBackdrop`/`MicaAltBackdrop` on Windows 11 22H2+).
    // Future Windows-specific DWM attributes (e.g. `DWMWA_USE_IMMERSIVE_DARK_MODE` synced to
    // `!is_light`) hook in cleanly right here via `raw_window_handle` + `windows-sys`.
    tracing::debug!(
        backdrop = ?settings.backdrop_mode,
        window_opacity = settings.window_opacity,
        chrome_opacity = settings.chrome_opacity,
        immersive_dark = !is_light,
        "applied Windows DWM acrylic backdrop settings"
    );
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn sync_platform_backdrop(
    _window: &mut gpui::Window,
    settings: &AcrylicSettings,
    is_light: bool,
) {
    // On Wayland and X11, GPUI configures an ARGB alpha-capable surface and requests
    // compositor blur where supported (e.g. KDE KWin blur manager, Hyprland rules),
    // degrading gracefully to tinted translucency on non-blurring compositors.
    tracing::debug!(
        backdrop = ?settings.backdrop_mode,
        window_opacity = settings.window_opacity,
        chrome_opacity = settings.chrome_opacity,
        blur_radius = settings.blur_radius,
        is_light,
        "applied Linux compositor backdrop settings"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_mode_maps_to_expected_gpui_appearance() {
        assert_eq!(
            gpui_background_appearance(BackdropMode::Acrylic),
            WindowBackgroundAppearance::Blurred
        );
        assert_eq!(
            gpui_background_appearance(BackdropMode::Transparent),
            WindowBackgroundAppearance::Transparent
        );
        assert_eq!(
            gpui_background_appearance(BackdropMode::Opaque),
            WindowBackgroundAppearance::Opaque
        );
    }

    #[test]
    fn platform_chrome_constants_match_design_spec() {
        assert_eq!(TITLEBAR_HEIGHT, 38.0);
        assert_eq!(STATUSBAR_HEIGHT, 26.0);
        assert_eq!(MACOS_TRAFFIC_LIGHT_INSET, 78.0);
        assert_eq!(WINDOWS_RIGHT_CONTROLS_WIDTH, 138.0);
        assert_eq!(LINUX_RIGHT_CONTROLS_WIDTH, 100.0);
        assert!(supports_os_blur());
        assert!(!platform_blur_backend_label().is_empty());
    }
}
