//! Shared GPUI 0.3 UI foundation & extension registry for Pawsh (Layer 2c).
//!
//! Re-exports the standalone [`pawsh_motion`] (`motion`) and [`pawsh_components`] (`components`)
//! libraries alongside Pawsh's theme runtime, embedded icon catalog, window chrome, and
//! active-only UI plugin extension registry.
//! Has zero compile-time coupling to `pawsh-ssh` or any plugin crate.

pub mod a11y;
pub mod assets;
pub mod extension;
pub mod i18n;
pub mod icons;
pub mod motion;
pub mod system_accent;
pub mod theme_runtime;
pub mod ui_font;
pub mod widgets;
pub mod window_chrome;

pub use pawsh_components as components;

pub use a11y::{
    A11Y_BUNDLE_EN, A11Y_BUNDLE_ZH_CN, A11Y_BUNDLES, A11yAnnouncement, A11yBounds, A11yController,
    A11yIdGenerator, A11yKey, A11yLivePoliteness, A11yNode, A11yNodeId, A11yRole, A11yState,
    A11yTree, A11yTreeError, A11yTreeUpdate, AnnouncementQueueConfig, FocusDirection, FocusEntry,
    FocusKeyEvent, FocusMoveOutcome, FocusScopeId, FocusTrapManager, NativeWindowHandle,
    NoopA11yBridge, PlatformA11yBackend, PlatformA11yBridge, PlatformA11yEvent, RovingKey,
    TerminalA11yAdapter, TerminalA11yModeState, TerminalCursorA11ySummary, TerminalTextIndex,
    TestA11yBridge, a11y_format, a11y_text, create_platform_bridge,
};
pub use assets::PawshAssets;
pub use extension::{
    ActiveCursorContext, ActiveSessionSummary, DispatchPluginCommand, HostActionSink,
    ModifierCancelReason, PaneOverlayContext, SessionSummary, SidebarRenderOutput, TabSummary,
    UiExtensionRegistry, UiPlugin, WorkspaceRenderView, host_action_sink,
    spawn_notify_refresh_task, spawn_notify_window_refresh,
};
pub use i18n::{I18nUiExt, LocalizedTextExt, looks_like_i18n_key};
pub use icons::{
    ICON_EMPTY, ICON_INLINE, ICON_SECTION, ICON_SM, ICON_TOOLBAR, ICON_TOOLBAR_LG, IconName,
    render_icon, render_icon_path,
};
pub use motion::{
    AnimatedPresence, MotionExt, MotionPolicy, MotionPreset, MotionSettings,
    PageTransitionController, PopoverEdge, PresenceController, PresencePhase, PresenceSlot,
    SmoothScrollAxis, SmoothScrollElement, SmoothScrollExt, SpringPreset, TransitionDirection,
    TransitionPreset,
};
pub use pawsh_components::{
    A11yProps, AcrylicBackdrop, AcrylicSurfaceKind, BackdropBlurLayer, CardRow, ComponentA11yRole,
    ComponentTheme, ControlSize, Elevation, FocusRingStyle, FocusableControl, IconSource,
    MIN_FOCUS_RING_CONTRAST, RovingDirection, RovingKeyHandler, RovingOrientation, SettingRow,
    SettingsGroup, TextEditOutcome, TextEditState, TextSelectionHandler, Tone,
    WindowBackdropBlurMap, acrylic_noise_image, apply_focus_ring, apply_focus_ring_on_surface,
    build_blurred_backdrop_image, build_blurred_backdrop_image_padded,
    build_vibrant_backdrop_image_padded, contrast_fg_for, focus_ring_style, hsla_contrast_ratio,
    hsla_relative_luminance, is_activation_key, is_escape_key, resolve_focus_ring_color,
    roving_direction_for_key, step_roving_index,
};
pub use system_accent::{
    MACOS_DEFAULT_ACCENT, SystemAccentWatcher, cached_system_accent, detect_system_accent,
    detect_system_accent_cached, parse_gnome_accent_name, parse_kde_globals_accent,
    parse_macos_accent_id, parse_windows_abgr_accent, parse_windows_accent_palette,
    parse_windows_argb_colorization, parse_xdg_portal_accent, refresh_system_accent_cache,
    spawn_system_accent_watcher,
};
pub use theme_runtime::{
    GlassTokens, ResolvedTheme, accent_foreground_rgb, resolve_color_tag, rgb_to_gpui, rgb_to_hsla,
    status_dot_color, status_label, status_label_i18n, status_label_shared,
};
pub use ui_font::{
    CjkRegion, linux_variable_only_families, parse_cjk_region_from_locale_str,
    parse_fc_list_variable_only_families, resolve_ui_font, select_linux_ui_font_plan,
};
pub use widgets::{
    SliderPickHandler, WhenExt, continuous_fill_slider, continuous_gradient_slider,
    icon_action_button, overlay_shadow, quiet_chip, quiet_icon_button, section_divider,
    section_header, segmented_option, thumb_shadow, toggle_row,
};
pub use window_chrome::{
    LINUX_RIGHT_CONTROLS_WIDTH, MACOS_RIGHT_CONTROLS_WIDTH, MACOS_TRAFFIC_LIGHT_INSET,
    MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, NON_MACOS_LEFT_BRAND_INSET, PANE_HEADER_HEIGHT,
    SIDEBAR_DEFAULT_WIDTH, STATUSBAR_HEIGHT, TITLEBAR_HEIGHT, WINDOWS_RIGHT_CONTROLS_WIDTH,
    appearance_is_light, appearance_tone, apply_opaque_surface, apply_surface_backdrop,
    gpui_background_appearance, handle_titlebar_drag_mouse_down, pawsh_window_options,
    platform_blur_backend_label, platform_left_titlebar_inset, platform_right_controls_width,
    render_client_resize_handles, supports_os_blur,
};
