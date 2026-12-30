//! Core window chrome geometry constants, GPUI 0.3 window options (preserving
//! `app_id: Some("pawsh")`), cross-platform titlebar dragging, 8-edge CSD resize handles,
//! and backdrop surface helpers.

#[cfg(not(target_os = "macos"))]
use crate::icons::{ICON_SM, IconName, render_icon};
use crate::motion::MotionPolicy;
#[cfg(not(target_os = "macos"))]
use crate::motion::{lerp_hsla, with_hover_motion};
use crate::theme_runtime::ResolvedTheme;
#[cfg(any(not(target_os = "macos"), test))]
use gpui_kit::ParentElement;
use gpui_kit::{
    AnyElement, App, Bounds, CursorStyle, Decorations, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, Pixels, RenderOnce, ResizeEdge, SharedString, Styled,
    TitlebarOptions, Window, WindowAppearance, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowId, WindowOptions, div, point, px, size,
};
#[cfg(not(target_os = "macos"))]
use gpui_kit::{StatefulInteractiveElement, WindowControlArea, rgba};
#[cfg(any(not(target_os = "macos"), test))]
use pawsh_components::ui_rem;
use pawsh_components::{BackdropQualityTier, ClickHandler, ComponentTheme};
#[cfg(not(target_os = "macos"))]
use pawsh_components::{TooltipView, WhenExt};
use pawsh_core::{BackdropMode, SurfaceStyle, ThemeTone};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

/// Unified custom titlebar height across all platforms (logical pixels).
pub const TITLEBAR_HEIGHT: f32 = 38.0;

/// Compact bottom status bar height across all platforms (logical pixels).
pub const STATUSBAR_HEIGHT: f32 = 26.0;

/// Compact Quake-mode titlebar / tab bar height (logical pixels).
pub const QUAKE_COMPACT_TITLEBAR_HEIGHT: f32 = 30.0;

/// Compact Quake-mode status bar height (logical pixels).
pub const QUAKE_COMPACT_STATUSBAR_HEIGHT: f32 = 22.0;

/// Compact UI titlebar height (logical pixels).
pub const COMPACT_TITLEBAR_HEIGHT: f32 = QUAKE_COMPACT_TITLEBAR_HEIGHT;

/// Compact UI bottom status bar height (logical pixels).
pub const COMPACT_STATUSBAR_HEIGHT: f32 = QUAKE_COMPACT_STATUSBAR_HEIGHT;

/// Compact UI split-pane header height (logical pixels).
pub const COMPACT_PANE_HEADER_HEIGHT: f32 = 20.0;

/// Compact UI default sidebar width (logical pixels).
pub const COMPACT_SIDEBAR_DEFAULT_WIDTH: f32 = 224.0;

/// Precomputed chrome-bar geometry tokens (`100%`-scale design units for [`pawsh_components::ui_rem`]) resolved from
/// [`ChromeLayoutState::compact_bars`] (`ui_density.is_compact() || quake.compact_bars`).
///
/// Kept distinct from [`pawsh_components::DensityMetrics`] so Quake visor compact bars compact
/// titlebars, tabs, status bars, and pane headers without mutating modal/settings density when
/// global [`pawsh_config::UiDensity`] is `Comfortable`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChromeMetrics {
    pub titlebar_h: f32,
    pub status_bar_h: f32,
    pub pane_header_h: f32,
    pub pane_micro_btn_box: f32,
    pub titlebar_btn_box: f32,
    pub titlebar_pill_h: f32,
    pub titlebar_new_tab_w: f32,
    pub titlebar_chevron_w: f32,
    pub tab_strip_py: f32,
    pub tab_pill_h: f32,
    pub tab_group_chip_h: f32,
    pub tab_pinned_w: f32,
    pub tab_default_pitch: f32,
    pub tab_pinned_pitch: f32,
    pub tab_group_chip_pitch: f32,
    pub status_btn_box: f32,
    pub status_segment_h: f32,
    pub linux_win_ctrl_box: f32,
    pub windows_win_ctrl_w: f32,
    pub sidebar_default_w: f32,
}

impl ChromeMetrics {
    /// Precomputed chrome-bar metrics for Comfortable (non-compact) chrome bars.
    pub const COMFORTABLE: Self = Self {
        titlebar_h: TITLEBAR_HEIGHT,
        status_bar_h: STATUSBAR_HEIGHT,
        pane_header_h: PANE_HEADER_HEIGHT,
        pane_micro_btn_box: 19.0,
        titlebar_btn_box: 26.0,
        titlebar_pill_h: 26.0,
        titlebar_new_tab_w: 26.0,
        titlebar_chevron_w: 20.0,
        tab_strip_py: 5.0,
        tab_pill_h: 26.0,
        tab_group_chip_h: 24.0,
        tab_pinned_w: 36.0,
        tab_default_pitch: 148.0,
        tab_pinned_pitch: 42.0,
        tab_group_chip_pitch: 76.0,
        status_btn_box: 20.0,
        status_segment_h: 22.0,
        linux_win_ctrl_box: 28.0,
        windows_win_ctrl_w: 46.0,
        sidebar_default_w: SIDEBAR_DEFAULT_WIDTH,
    };

    /// Precomputed chrome-bar metrics for Compact chrome bars (`UiDensity::Compact` or Quake compact bars).
    pub const COMPACT: Self = Self {
        titlebar_h: COMPACT_TITLEBAR_HEIGHT,
        status_bar_h: COMPACT_STATUSBAR_HEIGHT,
        pane_header_h: COMPACT_PANE_HEADER_HEIGHT,
        pane_micro_btn_box: 16.0,
        titlebar_btn_box: 22.0,
        titlebar_pill_h: 22.0,
        titlebar_new_tab_w: 22.0,
        titlebar_chevron_w: 18.0,
        tab_strip_py: 3.0,
        tab_pill_h: 22.0,
        tab_group_chip_h: 21.0,
        tab_pinned_w: 32.0,
        tab_default_pitch: 140.0,
        tab_pinned_pitch: 38.0,
        tab_group_chip_pitch: 72.0,
        status_btn_box: 18.0,
        status_segment_h: 18.0,
        linux_win_ctrl_box: 24.0,
        windows_win_ctrl_w: 46.0,
        sidebar_default_w: COMPACT_SIDEBAR_DEFAULT_WIDTH,
    };

    /// Returns the static precomputed [`ChromeMetrics`] preset for `compact`.
    #[inline]
    #[must_use]
    pub const fn for_compact(compact: bool) -> &'static Self {
        if compact {
            &Self::COMPACT
        } else {
            &Self::COMFORTABLE
        }
    }
}

/// Resolved chrome layout overrides for a single workbench window frame.
///
/// Normal windows always use [`ChromeLayoutState::default`]. Active Quake visor windows
/// resolve this from [`pawsh_config::QuakeSettings`] and current tab count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChromeLayoutState {
    pub quake_active: bool,
    pub swap_bars: bool,
    pub compact_bars: bool,
    pub show_tab_bar: bool,
    pub show_status_bar: bool,
    pub hide_window_controls: bool,
    pub hide_toolbar_actions: bool,
    pub hide_status_dimensions: bool,
    pub hide_status_detail: bool,
    pub hide_status_plugins: bool,
    pub hide_sidebars: bool,
    pub hide_accessory_bars: bool,
    pub keep_open_pinned: bool,
    pub hide_on_blur: bool,
}

impl Default for ChromeLayoutState {
    fn default() -> Self {
        Self {
            quake_active: false,
            swap_bars: false,
            compact_bars: false,
            show_tab_bar: true,
            show_status_bar: true,
            hide_window_controls: false,
            hide_toolbar_actions: false,
            hide_status_dimensions: false,
            hide_status_detail: false,
            hide_status_plugins: false,
            hide_sidebars: false,
            hide_accessory_bars: false,
            keep_open_pinned: false,
            hide_on_blur: false,
        }
    }
}

impl ChromeLayoutState {
    /// Resolves effective window chrome layout for the given Quake visor state and tab count.
    #[must_use]
    pub fn resolve(
        quake_active: bool,
        tab_count: usize,
        keep_open_pinned: bool,
        quake: &pawsh_config::QuakeSettings,
    ) -> Self {
        Self::resolve_with_density(
            quake_active,
            tab_count,
            keep_open_pinned,
            quake,
            pawsh_config::UiDensity::Comfortable,
        )
    }

    /// Resolves effective window chrome layout combining Quake visor overrides and [`pawsh_config::UiDensity`].
    #[must_use]
    pub fn resolve_with_density(
        quake_active: bool,
        tab_count: usize,
        keep_open_pinned: bool,
        quake: &pawsh_config::QuakeSettings,
        ui_density: pawsh_config::UiDensity,
    ) -> Self {
        if !quake_active {
            return Self {
                compact_bars: ui_density.is_compact(),
                ..Self::default()
            };
        }
        let layout = &quake.layout;
        let is_minimal = layout.status_bar_mode.is_minimal();
        Self {
            quake_active: true,
            swap_bars: layout.swap_bars,
            compact_bars: layout.compact_bars || ui_density.is_compact(),
            show_tab_bar: layout.tab_bar_mode.shows_for_tab_count(tab_count),
            show_status_bar: layout.status_bar_mode.is_visible(),
            hide_window_controls: layout.hide_window_controls,
            hide_toolbar_actions: layout.hide_toolbar_actions,
            hide_status_dimensions: is_minimal,
            hide_status_detail: is_minimal,
            hide_status_plugins: is_minimal,
            hide_sidebars: layout.hide_sidebars,
            hide_accessory_bars: layout.hide_accessory_bars,
            keep_open_pinned,
            hide_on_blur: quake.hide_on_blur,
        }
    }

    /// Precomputed chrome-bar geometry tokens resolved from [`Self::compact_bars`].
    #[inline]
    #[must_use]
    pub const fn metrics(self) -> &'static ChromeMetrics {
        ChromeMetrics::for_compact(self.compact_bars)
    }

    /// Logical height of the tab bar / titlebar (`0.0` when hidden).
    #[inline]
    pub const fn titlebar_height(self) -> f32 {
        if self.show_tab_bar {
            self.metrics().titlebar_h
        } else {
            0.0
        }
    }

    /// Logical height of the status bar (`0.0` when hidden).
    #[inline]
    pub const fn status_bar_height(self) -> f32 {
        if self.show_status_bar {
            self.metrics().status_bar_h
        } else {
            0.0
        }
    }

    /// Returns `true` when the tab bar / titlebar is currently visible and docked at the bottom.
    #[inline]
    pub const fn titlebar_at_bottom(self) -> bool {
        self.swap_bars && self.show_tab_bar
    }

    /// Returns `true` when the status bar is currently visible and docked at the top.
    #[inline]
    pub const fn status_bar_at_top(self) -> bool {
        self.swap_bars && self.show_status_bar
    }

    /// Height occupied by the top chrome bar (titlebar normally, status bar when swapped).
    #[inline]
    pub const fn top_chrome_height(self, has_status_bar: bool) -> f32 {
        if self.swap_bars {
            if has_status_bar {
                self.status_bar_height()
            } else {
                0.0
            }
        } else {
            self.titlebar_height()
        }
    }

    /// Height occupied by the bottom chrome bar (status bar normally, titlebar when swapped).
    #[inline]
    pub const fn bottom_chrome_height(self, has_status_bar: bool) -> f32 {
        if self.swap_bars {
            self.titlebar_height()
        } else if has_status_bar {
            self.status_bar_height()
        } else {
            0.0
        }
    }
}

/// Height of the conditional split-pane header bar.
pub const PANE_HEADER_HEIGHT: f32 = 24.0;

/// Default collapsible sidebar width (logical pixels).
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 264.0;

/// Left padding reserved on macOS for native AppKit traffic-light window controls.
///
/// Sized for macOS 26+/27+ Liquid Glass traffic-light buttons (14 pt diameter, 23 pt pitch,
/// 60 pt cluster width starting at `x = 14 pt` → `74 pt` right edge + `12 pt` breathing room),
/// while remaining balanced for pre-Liquid Glass macOS 14/15 buttons.
pub const MACOS_TRAFFIC_LIGHT_INSET: f32 = 86.0;

/// Left padding on Windows & Linux for the Pawsh app icon.
pub const NON_MACOS_LEFT_BRAND_INSET: f32 = 36.0;

/// Right window control cluster width on Windows (9px leading divider + 3 × 46px Fluent buttons).
pub const WINDOWS_RIGHT_CONTROLS_WIDTH: f32 = 147.0;

/// Right window control cluster width on Linux CSD (9px divider + 3 × 28px rounded buttons + gaps + right pad).
pub const LINUX_RIGHT_CONTROLS_WIDTH: f32 = 109.0;

/// Right window control cluster width on macOS (controls sit on the left).
pub const MACOS_RIGHT_CONTROLS_WIDTH: f32 = 0.0;

/// Minimum supported window dimensions (logical pixels).
pub const MIN_WINDOW_WIDTH: f32 = 720.0;
pub const MIN_WINDOW_HEIGHT: f32 = 480.0;

const CLIENT_RESIZE_EDGE_PX: f32 = 4.0;
const CLIENT_RESIZE_TOP_EDGE_PX: f32 = 3.0;
const CLIENT_RESIZE_CORNER_PX: f32 = 8.0;
const CLIENT_RESIZE_TOP_RIGHT_CORNER_PX: f32 = 4.0;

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

#[inline]
pub const fn supports_os_blur() -> bool {
    cfg!(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux"
    ))
}

/// Converts [`BackdropMode`] into GPUI's native [`WindowBackgroundAppearance`].
pub fn gpui_background_appearance(mode: BackdropMode) -> WindowBackgroundAppearance {
    match mode {
        BackdropMode::Acrylic => WindowBackgroundAppearance::Blurred,
        BackdropMode::Transparent => WindowBackgroundAppearance::Transparent,
        BackdropMode::Opaque => WindowBackgroundAppearance::Opaque,
    }
}

/// Returns `true` when GPUI's OS [`WindowAppearance`] represents a light desktop appearance.
#[inline]
pub const fn appearance_is_light(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Light | WindowAppearance::VibrantLight
    )
}

/// Maps GPUI's OS [`WindowAppearance`] to Pawsh's platform-agnostic [`ThemeTone`].
#[inline]
pub const fn appearance_tone(appearance: WindowAppearance) -> ThemeTone {
    if appearance_is_light(appearance) {
        ThemeTone::Light
    } else {
        ThemeTone::Dark
    }
}

/// Builds verified GPUI 0.3 [`WindowOptions`] guaranteeing smooth window dragging,
/// edge/corner resizing, native macOS traffic lights, and `app_id: Some("pawsh")`.
///
/// Defaults to [`WindowBackgroundAppearance::Opaque`] in Core; `pawsh.window_effects`
/// updates backdrop appearance live when enabled.
pub fn pawsh_window_options(
    bounds: Bounds<Pixels>,
    window_background: WindowBackgroundAppearance,
) -> WindowOptions {
    pawsh_window_options_on_display(bounds, None, window_background)
}

/// Builds verified GPUI 0.3 [`WindowOptions`] targeting an optional OS `display_id` so torn-off
/// and cascaded windows open on the monitor containing the cursor or source window.
pub fn pawsh_window_options_on_display(
    bounds: Bounds<Pixels>,
    display_id: Option<gpui_kit::DisplayId>,
    window_background: WindowBackgroundAppearance,
) -> WindowOptions {
    pawsh_window_options_with_bounds(
        WindowBounds::Windowed(bounds),
        display_id,
        window_background,
    )
}

/// Builds verified GPUI 0.3 [`WindowOptions`] honoring an explicit [`WindowBounds`] state
/// (`Windowed`, `Maximized`, or `Fullscreen`) and optional target `display_id`.
pub fn pawsh_window_options_with_bounds(
    window_bounds: WindowBounds,
    display_id: Option<gpui_kit::DisplayId>,
    window_background: WindowBackgroundAppearance,
) -> WindowOptions {
    #[cfg(target_os = "macos")]
    let window_decorations = Some(WindowDecorations::Server);
    #[cfg(not(target_os = "macos"))]
    let window_decorations = Some(WindowDecorations::Client);

    WindowOptions {
        window_bounds: Some(window_bounds),
        display_id,
        titlebar: Some(TitlebarOptions {
            title: Some("Pawsh".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.0), px(12.0))),
        }),
        window_background,
        window_decorations,
        window_min_size: Some(size(px(MIN_WINDOW_WIDTH), px(MIN_WINDOW_HEIGHT))),
        is_resizable: true,
        is_movable: true,
        is_minimizable: true,
        // All Pawsh windows render custom transparent titlebars and explicitly initiate drags
        // via `handle_titlebar_drag_mouse_down` (`Window::start_window_move()`). Keep this `true`
        // so AppKit does not claim the native top titlebar band overlapping tabs as a system
        // window-move region (while `is_movable: true` keeps `performWindowDragWithEvent:` and
        // Window-menu tiling items enabled).
        app_owns_titlebar_drag: true,
        app_id: Some("pawsh".to_string()),
        focus: true,
        show: true,
        ..Default::default()
    }
}

/// Minimum Windows 11 build (`22H2`) supporting documented `DWMWA_SYSTEMBACKDROP_TYPE`.
pub const WIN11_SYSTEMBACKDROP_MIN_BUILD: u32 = 22_621;
/// Win32 DWM attribute enabling dark-mode system backdrop tinting (`DWMWA_USE_IMMERSIVE_DARK_MODE`).
pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
/// Win32 DWM attribute selecting system backdrop material (`DWMWA_SYSTEMBACKDROP_TYPE`).
pub const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
/// Explicitly disables Win11 system backdrop material (`DWMSBT_NONE`).
pub const DWMSBT_NONE: u32 = 1;
/// Win11 native Mica material (`DWMSBT_MAINWINDOW`) — lightweight on integrated GPUs.
pub const DWMSBT_MAINWINDOW: u32 = 2;
/// Win11 native System Acrylic material (`DWMSBT_TRANSIENTWINDOW`) — compositor-driven blur.
pub const DWMSBT_TRANSIENTWINDOW: u32 = 3;

/// Cached OS build number on Windows (`RtlGetVersion` via `ntdll`, `0` on non-Windows).
#[must_use]
pub fn windows_build_number() -> u32 {
    #[cfg(target_os = "windows")]
    {
        static BUILD: OnceLock<u32> = OnceLock::new();
        *BUILD.get_or_init(|| {
            #[repr(C)]
            struct RtlOsVersionInfoW {
                dw_os_version_info_size: u32,
                dw_major_version: u32,
                dw_minor_version: u32,
                dw_build_number: u32,
                dw_platform_id: u32,
                sz_csd_version: [u16; 128],
            }
            #[link(name = "ntdll")]
            unsafe extern "system" {
                fn RtlGetVersion(lp_version_information: *mut RtlOsVersionInfoW) -> i32;
            }
            let mut info = RtlOsVersionInfoW {
                dw_os_version_info_size: u32::try_from(size_of::<RtlOsVersionInfoW>()).unwrap_or(0),
                dw_major_version: 0,
                dw_minor_version: 0,
                dw_build_number: 0,
                dw_platform_id: 0,
                sz_csd_version: [0u16; 128],
            };
            // SAFETY: `info` is stack-allocated with exact `dw_os_version_info_size` initialized.
            let status = unsafe { RtlGetVersion(&raw mut info) };
            if status == 0 { info.dw_build_number } else { 0 }
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

/// Deduplication key capturing every OS-visible window backdrop parameter.
///
/// Opacity/blur-radius/padding slider ticks leave this key identical so DWM / window-surface
/// IPC executes **0** redundant OS calls during interactive drags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BackdropSurfaceKey {
    pub mode: BackdropMode,
    pub is_light: bool,
    pub tier: BackdropQualityTier,
}

/// Resolved Windows DWM + GPUI window surface plan for a given OS build, mode, tier, and tone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowsBackdropPlan {
    pub gpui_appearance: WindowBackgroundAppearance,
    /// When `true`, clears any prior Win10 SWCA state (`Opaque`) synchronously before installing
    /// the Win11 `DWMWA_SYSTEMBACKDROP_TYPE` material.
    pub clear_swca_first: bool,
    /// `DWMWA_SYSTEMBACKDROP_TYPE` value (`DWMSBT_NONE`, `DWMSBT_MAINWINDOW`, or
    /// `DWMSBT_TRANSIENTWINDOW`) to apply on Windows 11 (`>= 22621`); `None` on Windows 10.
    pub dwm_system_backdrop: Option<u32>,
    pub dark_mode: bool,
}

/// Pure, cross-platform testable resolution of the Windows GPUI + DWM backdrop plan.
///
/// - **Win11 (`build >= 22621`)**:
///   - `Acrylic` + `Full` => native System Acrylic (`DWMSBT_TRANSIENTWINDOW = 3`) without legacy
///     SWCA `state=4` drag stalls.
///   - `Acrylic` + `BalancedLite` => native Mica (`DWMSBT_MAINWINDOW = 2`) for low iGPU overhead.
///   - `Opaque` / `Transparent` / `Flat` => explicitly resets `DWMWA_SYSTEMBACKDROP_TYPE = 1`
///     (`DWMSBT_NONE`) so DWM never leaks stale backdrop material.
/// - **Win10 (`build < 22621`)**: degrades `Acrylic` to `Transparent` tint (avoiding legacy SWCA
///   `state=4` 5–15 FPS drag/resize stalls on low-end PCs).
#[inline]
#[must_use]
pub const fn resolve_windows_backdrop_plan(
    build_number: u32,
    mode: BackdropMode,
    tier: BackdropQualityTier,
    is_light: bool,
) -> WindowsBackdropPlan {
    let is_win11 = build_number >= WIN11_SYSTEMBACKDROP_MIN_BUILD;
    let dark_mode = !is_light;
    match (mode, tier) {
        (BackdropMode::Opaque, _) => WindowsBackdropPlan {
            gpui_appearance: WindowBackgroundAppearance::Opaque,
            clear_swca_first: false,
            dwm_system_backdrop: if is_win11 { Some(DWMSBT_NONE) } else { None },
            dark_mode,
        },
        (BackdropMode::Transparent, _) | (BackdropMode::Acrylic, BackdropQualityTier::Flat) => {
            WindowsBackdropPlan {
                gpui_appearance: WindowBackgroundAppearance::Transparent,
                clear_swca_first: false,
                dwm_system_backdrop: if is_win11 { Some(DWMSBT_NONE) } else { None },
                dark_mode,
            }
        }
        (BackdropMode::Acrylic, BackdropQualityTier::Full) if is_win11 => WindowsBackdropPlan {
            gpui_appearance: WindowBackgroundAppearance::MicaBackdrop,
            clear_swca_first: true,
            dwm_system_backdrop: Some(DWMSBT_TRANSIENTWINDOW),
            dark_mode,
        },
        (BackdropMode::Acrylic, BackdropQualityTier::BalancedLite) if is_win11 => {
            WindowsBackdropPlan {
                gpui_appearance: WindowBackgroundAppearance::MicaBackdrop,
                clear_swca_first: true,
                dwm_system_backdrop: Some(DWMSBT_MAINWINDOW),
                dark_mode,
            }
        }
        (BackdropMode::Acrylic, BackdropQualityTier::Full | BackdropQualityTier::BalancedLite) => {
            WindowsBackdropPlan {
                gpui_appearance: WindowBackgroundAppearance::Transparent,
                clear_swca_first: false,
                dwm_system_backdrop: None,
                dark_mode,
            }
        }
    }
}

fn backdrop_surface_cache() -> &'static Mutex<HashMap<WindowId, BackdropSurfaceKey>> {
    static CACHE: OnceLock<Mutex<HashMap<WindowId, BackdropSurfaceKey>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Removes any cached backdrop surface deduplication state for a closed window.
pub fn clear_window_backdrop_surface_state(window_id: WindowId) {
    if let Ok(mut guard) = backdrop_surface_cache().lock() {
        guard.remove(&window_id);
    }
}

#[cfg(target_os = "windows")]
fn apply_windows_dwm_attributes(window: &Window, backdrop_type: Option<u32>, dark_mode: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *const std::ffi::c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get();
    let dark_val: u32 = u32::from(dark_mode);
    // SAFETY: `hwnd` is a live Win32 HWND owned by `window`, and `dark_val` is a valid 4-byte `BOOL`.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark_val).cast(),
            4,
        );
    }
    if let Some(backdrop) = backdrop_type {
        // SAFETY: `hwnd` is a live Win32 HWND and `backdrop` is a valid 4-byte `DWM_SYSTEMBACKDROP_TYPE`.
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&raw const backdrop).cast(),
                4,
            );
        }
    }
}

/// Resets the GPUI window surface back to solid [`WindowBackgroundAppearance::Opaque`] and
/// explicitly clears Win11 `DWMWA_SYSTEMBACKDROP_TYPE` back to `DWMSBT_NONE`.
///
/// Deduplicated per window so redundant resets execute zero OS IPC calls.
pub fn apply_opaque_surface(window: &mut Window) {
    let _ = apply_surface_backdrop_with_tier(
        window,
        &SurfaceStyle::core_opaque(),
        false,
        BackdropQualityTier::Flat,
    );
}

/// Applies [`SurfaceStyle`] backdrop appearance at [`BackdropQualityTier::Full`].
pub fn apply_surface_backdrop(window: &mut Window, style: &SurfaceStyle, is_light: bool) {
    let _ = apply_surface_backdrop_with_tier(window, style, is_light, BackdropQualityTier::Full);
}

/// Applies hardware-tier-aware OS backdrop appearance with per-window deduplication.
///
/// Returns `true` if the OS surface state actually changed and was applied, or `false` if the
/// `(mode, is_light, tier)` tuple was already active on `window` (0 OS/DWM IPC calls).
pub fn apply_surface_backdrop_with_tier(
    window: &mut Window,
    style: &SurfaceStyle,
    is_light: bool,
    tier: BackdropQualityTier,
) -> bool {
    let clamped = style.clamped();
    let key = BackdropSurfaceKey {
        mode: clamped.backdrop_mode,
        is_light,
        tier,
    };
    let window_id = window.window_handle().window_id();
    if let Ok(guard) = backdrop_surface_cache().lock()
        && guard.get(&window_id).copied() == Some(key)
    {
        return false;
    }

    #[cfg(target_os = "windows")]
    {
        let plan =
            resolve_windows_backdrop_plan(windows_build_number(), key.mode, key.tier, key.is_light);
        if plan.dwm_system_backdrop == Some(DWMSBT_NONE) {
            // Explicitly clear Win11 system backdrop before/alongside GPUI surface update so DWM
            // never retains stale Acrylic/Mica state when transitioning to Opaque/Transparent/Flat.
            apply_windows_dwm_attributes(window, Some(DWMSBT_NONE), plan.dark_mode);
            window.set_background_appearance(plan.gpui_appearance);
        } else {
            if plan.clear_swca_first {
                // Synchronously clear any legacy SWCA state (`state=2` from Transparent) before
                // installing Win11 `DWMWA_SYSTEMBACKDROP_TYPE` material.
                window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            }
            window.set_background_appearance(plan.gpui_appearance);
            apply_windows_dwm_attributes(window, plan.dwm_system_backdrop, plan.dark_mode);
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let appearance = match (key.mode, key.tier) {
            (BackdropMode::Opaque, _) => WindowBackgroundAppearance::Opaque,
            (BackdropMode::Transparent, _) | (BackdropMode::Acrylic, BackdropQualityTier::Flat) => {
                WindowBackgroundAppearance::Transparent
            }
            (
                BackdropMode::Acrylic,
                BackdropQualityTier::Full | BackdropQualityTier::BalancedLite,
            ) => gpui_background_appearance(key.mode),
        };
        window.set_background_appearance(appearance);
    }

    if let Ok(mut guard) = backdrop_surface_cache().lock() {
        guard.insert(window_id, key);
    }

    tracing::debug!(
        backdrop = ?clamped.backdrop_mode,
        tier = ?tier,
        window_opacity = clamped.window_opacity,
        chrome_opacity = clamped.chrome_opacity,
        blur_radius = clamped.blur_radius,
        is_light,
        "applied window surface backdrop"
    );
    true
}

/// Handles left mouse-down on non-interactive titlebar drag regions across platforms.
///
/// Child controls that call `window.prevent_default()` will not initiate a window move or
/// double-click action even if they do not stop propagation.
///
/// Callers must NOT call `cx.stop_propagation()` on titlebar drag regions: on Windows,
/// native dragging and double-click maximize are performed by `DefWindowProcW` handling
/// `WM_NCLBUTTONDOWN` / `WM_NCLBUTTONDBLCLK` on `HTCAPTION`, which `gpui_platform_windows`
/// skips whenever a GPUI mouse-down listener stops propagation.
pub fn handle_titlebar_drag_mouse_down(event: &MouseDownEvent, window: &mut Window) {
    if event.button != MouseButton::Left || window.default_prevented() {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let _ = window;
    }
    #[cfg(not(target_os = "windows"))]
    {
        if event.click_count >= 2 {
            window.titlebar_double_click();
        } else {
            window.start_window_move();
        }
    }
}

/// Toggles window maximized/restored state reliably across all platforms.
///
/// On Windows, `gpui_platform_windows 0.3.0`'s `Window::zoom_window()` unconditionally
/// invokes `ShowWindowAsync(hwnd, SW_MAXIMIZE)` and never restores an already-maximized
/// window. Calling Win32 `ShowWindowAsync` with `SW_SHOWNORMAL` vs `SW_SHOWMAXIMIZED`
/// based on `window.is_maximized()` matches GPUI's native `HTMAXBUTTON` behavior while
/// preserving Windows 11 Snap Layouts and avoiding double-toggles.
pub fn toggle_window_maximize(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        const SW_SHOWNORMAL: i32 = 1;
        const SW_SHOWMAXIMIZED: i32 = 3;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn ShowWindowAsync(hwnd: isize, n_cmd_show: i32) -> i32;
        }

        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            let cmd = if window.is_maximized() {
                SW_SHOWNORMAL
            } else {
                SW_SHOWMAXIMIZED
            };
            // SAFETY: `win32.hwnd` is the live Win32 HWND owned by `window`, and
            // `ShowWindowAsync` accepts scalar arguments without borrowing Rust memory.
            unsafe {
                let _ = ShowWindowAsync(win32.hwnd.get(), cmd);
            }
            return;
        }
    }

    window.zoom_window();
}

/// Renders invisible 8-edge / corner resize hit strips on CSD platforms (Linux/Windows).
pub fn render_client_resize_handles(window: &Window) -> Vec<AnyElement> {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return Vec::new();
    };
    if window.is_maximized() {
        return Vec::new();
    }

    let edge = px(CLIENT_RESIZE_EDGE_PX);
    let top_edge = px(CLIENT_RESIZE_TOP_EDGE_PX);
    let corner = px(CLIENT_RESIZE_CORNER_PX);
    let top_right_corner = px(CLIENT_RESIZE_TOP_RIGHT_CORNER_PX);

    let make_edge = |edge_kind: ResizeEdge, cursor: CursorStyle| {
        div()
            .absolute()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge_kind);
            })
    };

    let mut handles = Vec::with_capacity(8);

    if !tiling.top {
        handles.push(
            make_edge(ResizeEdge::Top, CursorStyle::ResizeUpDown)
                .top_0()
                .left(corner)
                .right(top_right_corner)
                .h(top_edge)
                .into_any_element(),
        );
    }
    if !tiling.bottom {
        handles.push(
            make_edge(ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
                .bottom_0()
                .left(corner)
                .right(corner)
                .h(edge)
                .into_any_element(),
        );
    }
    if !tiling.left {
        handles.push(
            make_edge(ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                .left_0()
                .top(corner)
                .bottom(corner)
                .w(edge)
                .into_any_element(),
        );
    }
    if !tiling.right {
        handles.push(
            make_edge(ResizeEdge::Right, CursorStyle::ResizeLeftRight)
                .right_0()
                .top(top_right_corner)
                .bottom(corner)
                .w(edge)
                .into_any_element(),
        );
    }

    if !tiling.top && !tiling.left {
        handles.push(
            make_edge(ResizeEdge::TopLeft, CursorStyle::ResizeUpLeftDownRight)
                .top_0()
                .left_0()
                .w(corner)
                .h(corner)
                .into_any_element(),
        );
    }
    if !tiling.top && !tiling.right {
        handles.push(
            make_edge(ResizeEdge::TopRight, CursorStyle::ResizeUpRightDownLeft)
                .top_0()
                .right_0()
                .w(top_right_corner)
                .h(top_right_corner)
                .into_any_element(),
        );
    }
    if !tiling.bottom && !tiling.left {
        handles.push(
            make_edge(ResizeEdge::BottomLeft, CursorStyle::ResizeUpRightDownLeft)
                .bottom_0()
                .left_0()
                .w(corner)
                .h(corner)
                .into_any_element(),
        );
    }
    if !tiling.bottom && !tiling.right {
        handles.push(
            make_edge(ResizeEdge::BottomRight, CursorStyle::ResizeUpLeftDownRight)
                .bottom_0()
                .right_0()
                .w(corner)
                .h(corner)
                .into_any_element(),
        );
    }

    handles
}

/// Shared cross-platform right-side titlebar window control cluster (`Minimize`, `Maximize/Restore`,
/// `Close`) respecting `compact` density, `ui_rem` scaling, `MotionPolicy`, and platform conventions:
/// - **macOS**: renders an empty placeholder (native AppKit traffic lights occupy the left side).
/// - **Windows**: full-height Fluent `ui_rem(46.0)` hit targets with `#E81123` close hover and
///   native `WindowControlArea::{Min, Max, Close}` regions for Windows 11 Snap Layouts.
/// - **Linux CSD**: rounded `ui_rem(28.0)` (`ui_rem(24.0)` when `compact`) buttons with danger-tinted
///   close hover.
#[derive(IntoElement)]
#[cfg_attr(
    target_os = "macos",
    allow(
        dead_code,
        reason = "WindowControls renders an empty placeholder on macOS where native AppKit traffic lights are used"
    )
)]
pub struct WindowControls {
    id_prefix: SharedString,
    components: ComponentTheme,
    divider_color: gpui_kit::Hsla,
    window_focused: bool,
    window_maximized: bool,
    compact: bool,
    show_minimize: bool,
    show_maximize: bool,
    show_divider: bool,
    motion: Option<MotionPolicy>,
    minimize_tooltip: Option<SharedString>,
    maximize_tooltip: Option<SharedString>,
    close_tooltip: Option<SharedString>,
    on_minimize: Option<ClickHandler>,
    on_maximize: Option<ClickHandler>,
    on_close: Option<ClickHandler>,
}

impl WindowControls {
    /// Creates a new platform-aware window control cluster styled from `theme`.
    #[must_use]
    pub fn new(id_prefix: impl Into<SharedString>, theme: &ResolvedTheme) -> Self {
        Self {
            id_prefix: id_prefix.into(),
            components: theme.components,
            divider_color: theme.divider_hairline,
            window_focused: true,
            window_maximized: false,
            compact: theme.components.compact,
            show_minimize: true,
            show_maximize: true,
            show_divider: true,
            motion: None,
            minimize_tooltip: None,
            maximize_tooltip: None,
            close_tooltip: None,
            on_minimize: None,
            on_maximize: None,
            on_close: None,
        }
    }

    /// Creates a platform-aware window control cluster synchronized with `chrome`'s compact bar
    /// state (honoring Quake `compact_bars` even when global `UiDensity` is `Comfortable`).
    #[must_use]
    pub fn for_chrome(
        id_prefix: impl Into<SharedString>,
        theme: &ResolvedTheme,
        chrome: ChromeLayoutState,
    ) -> Self {
        Self::new(id_prefix, theme).compact(chrome.compact_bars)
    }

    /// Sets whether the host window currently has OS focus (dims control glyphs when unfocused).
    #[must_use]
    pub fn window_focused(mut self, focused: bool) -> Self {
        self.window_focused = focused;
        self
    }

    /// Sets whether the host window is currently maximized (switches Maximize <-> Restore icon).
    #[must_use]
    pub fn window_maximized(mut self, maximized: bool) -> Self {
        self.window_maximized = maximized;
        self
    }

    /// Enables compact titlebar sizing (e.g. `UiDensity::Compact` or Quake compact bars).
    #[must_use]
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// Controls visibility of the minimize button (default `true`).
    #[must_use]
    pub fn show_minimize(mut self, show: bool) -> Self {
        self.show_minimize = show;
        self
    }

    /// Controls visibility of the maximize/restore button (default `true`).
    #[must_use]
    pub fn show_maximize(mut self, show: bool) -> Self {
        self.show_maximize = show;
        self
    }

    /// Controls visibility of the leading 1px vertical separator (default `true`).
    #[must_use]
    pub fn show_divider(mut self, show: bool) -> Self {
        self.show_divider = show;
        self
    }

    /// Overrides the active [`MotionPolicy`] (defaults to [`MotionPolicy::from_cx`]).
    #[must_use]
    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    /// Sets the tooltip shown when hovering the Minimize button.
    #[must_use]
    pub fn minimize_tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.minimize_tooltip = Some(tip.into());
        self
    }

    /// Sets the tooltip shown when hovering the Maximize/Restore button.
    #[must_use]
    pub fn maximize_tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.maximize_tooltip = Some(tip.into());
        self
    }

    /// Sets the tooltip shown when hovering the Close button.
    #[must_use]
    pub fn close_tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.close_tooltip = Some(tip.into());
        self
    }

    /// Overrides the Minimize button click action (defaults to `window.minimize_window()`).
    #[must_use]
    pub fn on_minimize(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_minimize = Some(Rc::new(handler));
        self
    }

    /// Overrides the Maximize/Restore button click action (defaults to [`toggle_window_maximize`]).
    #[must_use]
    pub fn on_maximize(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_maximize = Some(Rc::new(handler));
        self
    }

    /// Overrides the Close button click action (defaults to `window.remove_window()`).
    #[must_use]
    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for WindowControls {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        {
            let _ = (self, cx);
            div().into_any_element()
        }

        #[cfg(not(target_os = "macos"))]
        {
            let policy = self.motion.map_or_else(
                || MotionPolicy::from_cx(cx),
                |p| {
                    if cx.reduce_motion() {
                        MotionPolicy::instant()
                    } else {
                        p
                    }
                },
            );
            let ct = self.components;
            let hover_bg = ct.control_hover;
            let active_bg = ct.control_active;
            let icon_fg = if self.window_focused {
                if ct.high_contrast {
                    ct.text
                } else {
                    ct.text_muted
                }
            } else {
                ct.text_muted.alpha(0.55)
            };
            let icon_hover_fg = ct.text;
            let max_icon = if self.window_maximized {
                IconName::Restore
            } else {
                IconName::WindowMaximize
            };
            let is_windows = cfg!(target_os = "windows");
            let close_hover_bg: gpui_kit::Hsla = if is_windows {
                rgba(0xE811_23FF).into()
            } else {
                ct.danger.alpha(0.88)
            };
            let close_active_bg: gpui_kit::Hsla = if is_windows {
                rgba(0xC50F_1FFF).into()
            } else {
                ct.danger
            };
            let close_hover_fg = gpui_kit::white();
            let chrome_m = ChromeMetrics::for_compact(self.compact);
            let linux_btn = chrome_m.linux_win_ctrl_box;
            let win_btn_w = chrome_m.windows_win_ctrl_w;
            let linux_radius = ct.radius_sm;

            let prefix = self.id_prefix;
            let mut row = div()
                .flex()
                .flex_row()
                .items_center()
                .h_full()
                .flex_shrink_0()
                .when(!is_windows, |d| d.gap(ui_rem(4.0)).pr(ui_rem(8.0)));

            if self.show_divider {
                row = row.child(
                    div()
                        .h_full()
                        .px(ui_rem(4.0))
                        .flex()
                        .items_center()
                        .window_control_area(WindowControlArea::Drag)
                        .child(div().w(px(1.0)).h(ui_rem(14.0)).bg(self.divider_color)),
                );
            }

            if self.show_minimize {
                let min_id = SharedString::from(format!("{prefix}-min"));
                let min_hover_id = SharedString::from(format!("{prefix}-min-hover"));
                let min_tip = self.minimize_tooltip;
                let on_min = self.on_minimize;
                row = row.child(with_hover_motion(
                    min_hover_id,
                    true,
                    &policy,
                    move |hover_t| {
                        let bg = lerp_hsla(rgba(0x0000_0000).into(), hover_bg, hover_t);
                        let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                        div()
                            .id(min_id)
                            .when(is_windows, |d| d.w(ui_rem(win_btn_w)).h_full())
                            .when(!is_windows, |d| {
                                d.w(ui_rem(linux_btn))
                                    .h(ui_rem(linux_btn))
                                    .rounded(ui_rem(linux_radius))
                            })
                            .bg(bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .window_control_area(WindowControlArea::Min)
                            .when_some(min_tip, |d, tip| {
                                d.tooltip(TooltipView::for_text(tip, &ct, policy))
                            })
                            .active(move |s| s.bg(active_bg))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_min {
                                    cb(window, cx);
                                } else {
                                    window.minimize_window();
                                }
                            })
                            .child(render_icon(IconName::Minimize, ICON_SM, fg))
                    },
                ));
            }

            if self.show_maximize {
                let max_id = SharedString::from(format!("{prefix}-max"));
                let max_hover_id = SharedString::from(format!("{prefix}-max-hover"));
                let max_tip = self.maximize_tooltip;
                let on_max = self.on_maximize;
                row = row.child(with_hover_motion(
                    max_hover_id,
                    true,
                    &policy,
                    move |hover_t| {
                        let bg = lerp_hsla(rgba(0x0000_0000).into(), hover_bg, hover_t);
                        let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                        div()
                            .id(max_id)
                            .when(is_windows, |d| d.w(ui_rem(win_btn_w)).h_full())
                            .when(!is_windows, |d| {
                                d.w(ui_rem(linux_btn))
                                    .h(ui_rem(linux_btn))
                                    .rounded(ui_rem(linux_radius))
                            })
                            .bg(bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .window_control_area(WindowControlArea::Max)
                            .when_some(max_tip, |d, tip| {
                                d.tooltip(TooltipView::for_text(tip, &ct, policy))
                            })
                            .active(move |s| s.bg(active_bg))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_max {
                                    cb(window, cx);
                                } else {
                                    toggle_window_maximize(window);
                                }
                            })
                            .child(render_icon(max_icon, ICON_SM, fg))
                    },
                ));
            }

            let close_id = SharedString::from(format!("{prefix}-close"));
            let close_hover_id = SharedString::from(format!("{prefix}-close-hover"));
            let close_tip = self.close_tooltip;
            let on_close = self.on_close;
            row = row.child(with_hover_motion(
                close_hover_id,
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x0000_0000).into(), close_hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, close_hover_fg, hover_t);
                    div()
                        .id(close_id)
                        .when(is_windows, |d| d.w(ui_rem(win_btn_w)).h_full())
                        .when(!is_windows, |d| {
                            d.w(ui_rem(linux_btn))
                                .h(ui_rem(linux_btn))
                                .rounded(ui_rem(linux_radius))
                        })
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Close)
                        .when_some(close_tip, |d, tip| {
                            d.tooltip(TooltipView::for_text(tip, &ct, policy))
                        })
                        .active(move |s| s.bg(close_active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_close {
                                cb(window, cx);
                            } else {
                                window.remove_window();
                            }
                        })
                        .child(render_icon(IconName::Close, ICON_SM, fg))
                },
            ));

            row.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pawsh_window_options_preserves_app_id_and_chrome_invariants() {
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1240.0), px(780.0)));
        let opts = pawsh_window_options(bounds, WindowBackgroundAppearance::Opaque);
        assert_eq!(opts.app_id.as_deref(), Some("pawsh"));
        assert!(opts.is_resizable);
        assert!(opts.is_movable);
        assert!(opts.is_minimizable);
        assert!(opts.app_owns_titlebar_drag);
        let bounds_opts = pawsh_window_options_with_bounds(
            WindowBounds::Maximized(bounds),
            None,
            WindowBackgroundAppearance::Opaque,
        );
        assert!(bounds_opts.app_owns_titlebar_drag);
        let tb = opts.titlebar.expect("titlebar options must be present");
        assert!(tb.appears_transparent);
        let pos = tb
            .traffic_light_position
            .expect("traffic light position must be configured");
        // Liquid Glass traffic-light cluster spans ~60 pt (3 × 14 pt buttons + 2 × 9 pt gaps);
        // keep at least 12 pt breathing room before the first titlebar control.
        assert!(
            MACOS_TRAFFIC_LIGHT_INSET >= f32::from(pos.x) + 60.0 + 12.0,
            "MACOS_TRAFFIC_LIGHT_INSET ({MACOS_TRAFFIC_LIGHT_INSET}) must clear Liquid Glass traffic lights"
        );
    }

    #[test]
    fn appearance_helpers_map_all_gpui_window_appearances() {
        assert!(appearance_is_light(WindowAppearance::Light));
        assert!(appearance_is_light(WindowAppearance::VibrantLight));
        assert!(!appearance_is_light(WindowAppearance::Dark));
        assert!(!appearance_is_light(WindowAppearance::VibrantDark));

        assert_eq!(appearance_tone(WindowAppearance::Light), ThemeTone::Light);
        assert_eq!(
            appearance_tone(WindowAppearance::VibrantLight),
            ThemeTone::Light
        );
        assert_eq!(appearance_tone(WindowAppearance::Dark), ThemeTone::Dark);
        assert_eq!(
            appearance_tone(WindowAppearance::VibrantDark),
            ThemeTone::Dark
        );
    }

    #[test]
    fn chrome_layout_state_resolves_normal_and_quake_modes() {
        let def = ChromeLayoutState::default();
        assert!(!def.quake_active);
        assert!(def.show_tab_bar);
        assert!(def.show_status_bar);
        assert!(!def.titlebar_at_bottom());
        assert!(!def.status_bar_at_top());
        assert_eq!(def.titlebar_height(), TITLEBAR_HEIGHT);
        assert_eq!(def.status_bar_height(), STATUSBAR_HEIGHT);
        assert_eq!(def.top_chrome_height(true), TITLEBAR_HEIGHT);
        assert_eq!(def.bottom_chrome_height(true), STATUSBAR_HEIGHT);
        assert_eq!(def.bottom_chrome_height(false), 0.0);

        let mut quake = pawsh_config::QuakeSettings {
            layout: pawsh_config::QuakeLayoutSettings {
                swap_bars: true,
                compact_bars: true,
                tab_bar_mode: pawsh_config::QuakeTabBarMode::MultipleTabs,
                status_bar_mode: pawsh_config::QuakeStatusBarMode::Minimal,
                hide_window_controls: true,
                hide_toolbar_actions: true,
                hide_sidebars: true,
                hide_accessory_bars: true,
            },
            ..pawsh_config::QuakeSettings::default()
        };

        // Inactive visor always yields default normal-window chrome.
        assert_eq!(ChromeLayoutState::resolve(false, 1, true, &quake), def);

        // Active visor with 1 tab hides tab bar and keeps minimal status bar at top.
        let one_tab = ChromeLayoutState::resolve(true, 1, true, &quake);
        assert!(one_tab.quake_active);
        assert!(!one_tab.show_tab_bar);
        assert!(one_tab.show_status_bar);
        assert!(!one_tab.titlebar_at_bottom());
        assert!(one_tab.status_bar_at_top());
        assert!(one_tab.hide_status_dimensions);
        assert!(one_tab.hide_status_detail);
        assert!(one_tab.hide_status_plugins);
        assert!(one_tab.keep_open_pinned);
        assert!(one_tab.hide_on_blur);
        assert_eq!(one_tab.titlebar_height(), 0.0);
        assert_eq!(one_tab.status_bar_height(), QUAKE_COMPACT_STATUSBAR_HEIGHT);
        assert_eq!(
            one_tab.top_chrome_height(true),
            QUAKE_COMPACT_STATUSBAR_HEIGHT
        );
        assert_eq!(one_tab.bottom_chrome_height(true), 0.0);

        // Opening a second tab reveals the swapped compact tab bar at the bottom.
        let two_tabs = ChromeLayoutState::resolve(true, 2, false, &quake);
        assert!(two_tabs.show_tab_bar);
        assert!(two_tabs.titlebar_at_bottom());
        assert_eq!(two_tabs.titlebar_height(), QUAKE_COMPACT_TITLEBAR_HEIGHT);
        assert_eq!(
            two_tabs.top_chrome_height(true),
            QUAKE_COMPACT_STATUSBAR_HEIGHT
        );
        assert_eq!(
            two_tabs.bottom_chrome_height(true),
            QUAKE_COMPACT_TITLEBAR_HEIGHT
        );

        // Zen preset hides both bars completely.
        quake.layout = pawsh_config::QuakeLayoutPreset::Zen.layout();
        let zen = ChromeLayoutState::resolve(true, 3, false, &quake);
        assert!(!zen.show_tab_bar);
        assert!(!zen.show_status_bar);
        assert!(!zen.titlebar_at_bottom());
        assert!(!zen.status_bar_at_top());
        assert_eq!(zen.top_chrome_height(true), 0.0);
        assert_eq!(zen.bottom_chrome_height(true), 0.0);

        let compact_normal = ChromeLayoutState::resolve_with_density(
            false,
            1,
            false,
            &quake,
            pawsh_config::UiDensity::Compact,
        );
        assert!(compact_normal.compact_bars);
        assert_eq!(compact_normal.titlebar_height(), COMPACT_TITLEBAR_HEIGHT);
        assert_eq!(compact_normal.status_bar_height(), COMPACT_STATUSBAR_HEIGHT);
        assert_eq!(
            compact_normal.metrics().pane_header_h,
            COMPACT_PANE_HEADER_HEIGHT
        );
        let s15 = pawsh_components::UiScale::new(1.5);
        assert!((s15.to_px_f32(def.titlebar_height()) - TITLEBAR_HEIGHT * 1.5).abs() < 1e-3);
        assert!((s15.to_px_f32(def.status_bar_height()) - STATUSBAR_HEIGHT * 1.5).abs() < 1e-3);
        assert!(
            (s15.to_px_f32(compact_normal.titlebar_height()) - COMPACT_TITLEBAR_HEIGHT * 1.5).abs()
                < 1e-3
        );
        assert!(
            (s15.to_px_f32(two_tabs.top_chrome_height(true))
                - QUAKE_COMPACT_STATUSBAR_HEIGHT * 1.5)
                .abs()
                < 1e-3
        );
        assert!(
            (s15.to_px_f32(two_tabs.bottom_chrome_height(true))
                - QUAKE_COMPACT_TITLEBAR_HEIGHT * 1.5)
                .abs()
                < 1e-3
        );
    }

    #[gpui_kit::test]
    fn window_controls_renders_cleanly_across_modes(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{AppContext as _, Context, Render};

        struct ControlsHost {
            compact: bool,
            close_only: bool,
        }

        impl Render for ControlsHost {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = ResolvedTheme::core_default();
                let mut controls = WindowControls::new("test-win", &theme)
                    .compact(self.compact)
                    .window_focused(true)
                    .window_maximized(false)
                    .minimize_tooltip("Minimize")
                    .maximize_tooltip("Maximize")
                    .close_tooltip("Close")
                    .motion(MotionPolicy::instant());
                if self.close_only {
                    controls = controls
                        .show_minimize(false)
                        .show_maximize(false)
                        .show_divider(false);
                }
                div()
                    .w(px(300.0))
                    .h(ui_rem(TITLEBAR_HEIGHT))
                    .flex()
                    .justify_end()
                    .child(controls)
            }
        }

        for (compact, close_only) in [(false, false), (true, false), (false, true)] {
            let win = cx.open_window(size(px(320.0), px(64.0)), move |_, _| ControlsHost {
                compact,
                close_only,
            });
            cx.run_until_parked();
            cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                .expect("window controls draw should succeed");
        }
    }

    #[test]
    fn chrome_metrics_constants_clearance_and_quake_independence() {
        let comf = ChromeMetrics::COMFORTABLE;
        let comp = ChromeMetrics::COMPACT;

        // Exact parity with exported chrome constants.
        assert_eq!(comf.titlebar_h, TITLEBAR_HEIGHT);
        assert_eq!(comf.status_bar_h, STATUSBAR_HEIGHT);
        assert_eq!(comf.pane_header_h, PANE_HEADER_HEIGHT);
        assert_eq!(comf.sidebar_default_w, SIDEBAR_DEFAULT_WIDTH);
        assert_eq!(comp.titlebar_h, COMPACT_TITLEBAR_HEIGHT);
        assert_eq!(comp.status_bar_h, COMPACT_STATUSBAR_HEIGHT);
        assert_eq!(comp.pane_header_h, COMPACT_PANE_HEADER_HEIGHT);
        assert_eq!(comp.sidebar_default_w, COMPACT_SIDEBAR_DEFAULT_WIDTH);

        // Every interactive bar control fits strictly inside its parent bar with vertical clearance.
        for m in [comf, comp] {
            assert!(m.titlebar_btn_box < m.titlebar_h);
            assert!(m.titlebar_pill_h < m.titlebar_h);
            assert!(m.tab_pill_h + 2.0 * m.tab_strip_py <= m.titlebar_h);
            assert!(m.tab_group_chip_h < m.titlebar_h);
            assert!(m.linux_win_ctrl_box < m.titlebar_h);
            assert!(m.status_btn_box < m.status_bar_h);
            assert!(m.status_segment_h < m.status_bar_h);
            assert!(m.pane_micro_btn_box < m.pane_header_h);
        }

        // Quake compact_bars compacts ChromeMetrics even when global UiDensity is Comfortable.
        let quake = pawsh_config::QuakeSettings {
            layout: pawsh_config::QuakeLayoutSettings {
                compact_bars: true,
                ..pawsh_config::QuakeLayoutSettings::default()
            },
            ..pawsh_config::QuakeSettings::default()
        };
        let quake_chrome = ChromeLayoutState::resolve_with_density(
            true,
            2,
            false,
            &quake,
            pawsh_config::UiDensity::Comfortable,
        );
        let theme =
            ResolvedTheme::core_default().with_density(pawsh_config::UiDensity::Comfortable);
        assert_eq!(quake_chrome.metrics(), &ChromeMetrics::COMPACT);
        assert_eq!(
            theme.components.metrics,
            pawsh_components::DensityMetrics::COMFORTABLE
        );
        let controls = WindowControls::for_chrome("quake-win", &theme, quake_chrome);
        assert!(controls.compact);
    }

    #[test]
    fn windows_backdrop_plan_covers_win11_system_acrylic_mica_none_and_win10_degrade() {
        // Win11 22H2+ (build 22621): Full Acrylic -> DWMSBT_TRANSIENTWINDOW (3), no SWCA state=4.
        let win11_full = resolve_windows_backdrop_plan(
            WIN11_SYSTEMBACKDROP_MIN_BUILD,
            BackdropMode::Acrylic,
            BackdropQualityTier::Full,
            false,
        );
        assert_eq!(
            win11_full.gpui_appearance,
            WindowBackgroundAppearance::MicaBackdrop
        );
        assert!(win11_full.clear_swca_first);
        assert_eq!(win11_full.dwm_system_backdrop, Some(DWMSBT_TRANSIENTWINDOW));
        assert!(win11_full.dark_mode);

        // Win11 BalancedLite Acrylic -> DWMSBT_MAINWINDOW (2 = native Mica).
        let win11_lite = resolve_windows_backdrop_plan(
            26_100,
            BackdropMode::Acrylic,
            BackdropQualityTier::BalancedLite,
            true,
        );
        assert_eq!(
            win11_lite.gpui_appearance,
            WindowBackgroundAppearance::MicaBackdrop
        );
        assert_eq!(win11_lite.dwm_system_backdrop, Some(DWMSBT_MAINWINDOW));
        assert!(!win11_lite.dark_mode);

        // Win11 Opaque / Transparent / Flat -> explicit DWMSBT_NONE (1) reset!
        for (mode, tier, expected_bg) in [
            (
                BackdropMode::Opaque,
                BackdropQualityTier::Full,
                WindowBackgroundAppearance::Opaque,
            ),
            (
                BackdropMode::Transparent,
                BackdropQualityTier::Full,
                WindowBackgroundAppearance::Transparent,
            ),
            (
                BackdropMode::Acrylic,
                BackdropQualityTier::Flat,
                WindowBackgroundAppearance::Transparent,
            ),
        ] {
            let plan =
                resolve_windows_backdrop_plan(WIN11_SYSTEMBACKDROP_MIN_BUILD, mode, tier, false);
            assert_eq!(plan.gpui_appearance, expected_bg);
            assert_eq!(plan.dwm_system_backdrop, Some(DWMSBT_NONE));
        }

        // Win10 (< 22621): Acrylic degrades to Transparent (never legacy SWCA Blurred!).
        let win10_full = resolve_windows_backdrop_plan(
            19_045,
            BackdropMode::Acrylic,
            BackdropQualityTier::Full,
            false,
        );
        assert_eq!(
            win10_full.gpui_appearance,
            WindowBackgroundAppearance::Transparent
        );
        assert_eq!(win10_full.dwm_system_backdrop, None);
    }

    #[gpui_kit::test]
    fn backdrop_surface_dedup_suppresses_repeated_slider_ticks_and_resets_on_close(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext as _, Context, Render};

        struct EmptyWin;
        impl Render for EmptyWin {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div()
            }
        }

        let win = cx.open_window(size(px(320.0), px(200.0)), |_, _| EmptyWin);
        cx.update_window(win.into(), |_, window, _| {
            let wid = window.window_handle().window_id();
            clear_window_backdrop_surface_state(wid);

            let mut style = SurfaceStyle::acrylic_default();
            // First apply executes OS update.
            assert!(apply_surface_backdrop_with_tier(
                window,
                &style,
                false,
                BackdropQualityTier::Full,
            ));

            // 100 opacity/blur slider ticks execute 0 OS updates!
            let mut applied_during_drag = 0usize;
            for tick in 0..100u32 {
                style.window_opacity = 0.50 + (tick as f32) * 0.004;
                style.chrome_opacity = 0.60 + (tick as f32) * 0.003;
                style.blur_radius = 8.0 + (tick as f32) * 0.2;
                if apply_surface_backdrop_with_tier(
                    window,
                    &style,
                    false,
                    BackdropQualityTier::Full,
                ) {
                    applied_during_drag += 1;
                }
            }
            assert_eq!(applied_during_drag, 0);

            // Changing tier or tone or mode DOES trigger an OS update.
            assert!(apply_surface_backdrop_with_tier(
                window,
                &style,
                false,
                BackdropQualityTier::BalancedLite,
            ));
            assert!(!apply_surface_backdrop_with_tier(
                window,
                &style,
                false,
                BackdropQualityTier::BalancedLite,
            ));
            assert!(apply_surface_backdrop_with_tier(
                window,
                &style,
                true,
                BackdropQualityTier::BalancedLite,
            ));
            assert!(apply_surface_backdrop_with_tier(
                window,
                &SurfaceStyle::core_opaque(),
                true,
                BackdropQualityTier::Flat,
            ));

            clear_window_backdrop_surface_state(wid);
            // After clear (window close), applying again treats state as fresh.
            assert!(apply_surface_backdrop_with_tier(
                window,
                &SurfaceStyle::core_opaque(),
                true,
                BackdropQualityTier::Flat,
            ));
            clear_window_backdrop_surface_state(wid);
        })
        .expect("window update should succeed");
    }
}
