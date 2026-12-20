//! Out-of-Box Experience (OOBE) First-Run Setup Wizard for Pawsh.
//!
//! Provides a dedicated, zero-plugin-coupled 4-step GPUI 0.3 window (`880 × 620`):
//! 1. **Language** — Live EN / 简体中文 / Follow System switching via [`pawsh_core::global_i18n`].
//! 2. **Theme & Colors** — Live Follow System / Dark / Light preview, palette grid, accent/bg/cursor
//!    customization strip, cursor blink style, and live mini terminal preview.
//! 3. **Plugins** — One-click presets (`Recommended`, `Full DevOps Suite`, `Minimal`, `All On`) and
//!    categorized 2-column plugin toggles with feature & dependency badges.
//! 4. **Ready** — Concise review summary and primary `"Launch Pawsh"` CTA.

pub mod i18n;
pub mod state;
pub mod view;

pub use i18n::{OOBE_BUNDLES, OOBE_EN, OOBE_I18N_OWNER, OOBE_ZH_CN, ensure_oobe_i18n_registered};
pub use state::{
    OOBE_ACCENT_SWATCHES, OOBE_BG_PRESETS, OOBE_CURSOR_PRESETS, OOBE_EXIT_BASE_MS,
    OOBE_MOTION_PRESETS, OobeAppearanceMode, OobeColorSwatch, OobeExitGuard, OobeLaunchConfig,
    OobePluginCategory, OobePluginOption, OobePresetBundle, OobeResult, OobeState, OobeStep,
    OobeThemeOption, apply_color_overrides, compiled_plugin_options, default_theme_options,
    full_catalog_plugin_options, next_oobe_quick_motion_preset, oobe_exit_duration,
    oobe_motion_preset_hint_key, oobe_motion_preset_label_key, resolve_oobe_motion_policy,
};
pub use view::{
    OOBE_MIN_HEIGHT, OOBE_MIN_WIDTH, OOBE_WINDOW_HEIGHT, OOBE_WINDOW_WIDTH, OobeFinishCallback,
    OobeWindowView, oobe_window_options, open_oobe_window, open_oobe_window_async,
};
