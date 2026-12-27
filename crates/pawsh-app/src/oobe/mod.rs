//! Out-of-Box Experience (OOBE) First-Run Setup Wizard for Pawsh.
//!
//! Provides a dedicated, zero-plugin-coupled 4-step GPUI 0.3 window (`880 × 620`):
//! 1. **Language** — Live EN / 简体中文 / Follow System switching via [`pawsh_core::global_i18n`].
//! 2. **Appearance** — Side-by-side live preview with Follow System / Dark / Light mode, 2-column
//!    palette gallery, and collapsible color & motion customization.
//! 3. **Workspace Setup** — Three profile cards (`Recommended`, `Minimal`, `Full Suite`) and a
//!    collapsible categorized plugin list with dependency warnings only when missing.
//! 4. **Ready** — Understated review summary table and primary `"Launch Pawsh"` action.

pub mod i18n;
pub mod state;
pub mod view;

pub use i18n::{
    OOBE_BUNDLES, OOBE_EN, OOBE_I18N_OWNER, OOBE_ZH_CN, OobeKey, ensure_oobe_i18n_registered,
};
pub use state::{
    OOBE_ACCENT_SWATCHES, OOBE_AUTO_SYNC_DEFAULT_SECS, OOBE_AUTO_SYNC_INTERVAL_PRESETS,
    OOBE_AUTO_SYNC_MAX_SECS, OOBE_AUTO_SYNC_MIN_SECS, OOBE_BG_PRESETS, OOBE_CLOUD_SYNC_PLUGIN_ID,
    OOBE_CURSOR_PRESETS, OOBE_EXIT_BASE_MS, OOBE_MOTION_PRESETS, OobeAppearanceMode,
    OobeColorSwatch, OobeExitGuard, OobeLaunchConfig, OobePluginCategory, OobePluginOption,
    OobePresetBundle, OobeResult, OobeState, OobeStep, OobeThemeOption, apply_color_overrides,
    compiled_plugin_options, default_theme_options, full_catalog_plugin_options,
    next_oobe_quick_motion_preset, oobe_exit_duration, oobe_motion_preset_hint_key,
    oobe_motion_preset_label_key, resolve_oobe_motion_policy,
};
pub use view::{
    OOBE_MIN_HEIGHT, OOBE_MIN_WIDTH, OOBE_WINDOW_HEIGHT, OOBE_WINDOW_WIDTH, OobeBoundsProbeMap,
    OobeFinishCallback, OobeWindowView, oobe_window_options, open_oobe_window,
    open_oobe_window_async,
};
