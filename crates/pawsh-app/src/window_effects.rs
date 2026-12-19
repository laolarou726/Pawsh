//! Cross-platform OS-native acrylic, vibrancy, and transparency window effects.
//!
//! Maps [`pawsh_config::BackdropMode`] onto GPUI's `WindowBackgroundAppearance` and
//! provides platform-specific hooks for macOS (`NSVisualEffectView`), Windows
//! (DWM Acrylic / Mica), and Linux (compositor transparency / KDE/Hyprland blur).

use gpui::WindowBackgroundAppearance;
use pawsh_config::{AcrylicSettings, BackdropMode};

/// Converts Pawsh's [`BackdropMode`] into GPUI's native [`WindowBackgroundAppearance`].
pub fn gpui_background_appearance(mode: BackdropMode) -> WindowBackgroundAppearance {
    match mode {
        BackdropMode::Acrylic => WindowBackgroundAppearance::Blurred,
        BackdropMode::Transparent => WindowBackgroundAppearance::Transparent,
        BackdropMode::Opaque => WindowBackgroundAppearance::Opaque,
    }
}

/// Applies the configured [`AcrylicSettings`] to a live GPUI window.
pub fn apply_window_effects(window: &mut gpui::Window, settings: &AcrylicSettings) {
    let appearance = gpui_background_appearance(settings.backdrop_mode);
    window.set_background_appearance(appearance);
}
