//! Core window chrome geometry constants, GPUI 0.3 window options (preserving
//! `app_id: Some("pawsh")`), cross-platform titlebar dragging, 8-edge CSD resize handles,
//! and backdrop surface helpers.

use gpui_kit::{
    AnyElement, Bounds, CursorStyle, Decorations, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, Pixels, ResizeEdge, Styled, TitlebarOptions, Window, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowOptions, div, point, px,
    size,
};
use pawsh_core::{BackdropMode, SurfaceStyle, ThemeTone};

/// Unified custom titlebar height across all platforms (logical pixels).
pub const TITLEBAR_HEIGHT: f32 = 38.0;

/// Compact bottom status bar height across all platforms (logical pixels).
pub const STATUSBAR_HEIGHT: f32 = 26.0;

/// Compact Quake-mode titlebar / tab bar height (logical pixels).
pub const QUAKE_COMPACT_TITLEBAR_HEIGHT: f32 = 30.0;

/// Compact Quake-mode status bar height (logical pixels).
pub const QUAKE_COMPACT_STATUSBAR_HEIGHT: f32 = 22.0;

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
        if !quake_active {
            return Self::default();
        }
        let layout = &quake.layout;
        let is_minimal = layout.status_bar_mode.is_minimal();
        Self {
            quake_active: true,
            swap_bars: layout.swap_bars,
            compact_bars: layout.compact_bars,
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

    /// Logical height of the tab bar / titlebar (`0.0` when hidden).
    #[inline]
    pub const fn titlebar_height(self) -> f32 {
        if !self.show_tab_bar {
            0.0
        } else if self.compact_bars {
            QUAKE_COMPACT_TITLEBAR_HEIGHT
        } else {
            TITLEBAR_HEIGHT
        }
    }

    /// Logical height of the status bar (`0.0` when hidden).
    #[inline]
    pub const fn status_bar_height(self) -> f32 {
        if !self.show_status_bar {
            0.0
        } else if self.compact_bars {
            QUAKE_COMPACT_STATUSBAR_HEIGHT
        } else {
            STATUSBAR_HEIGHT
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
        app_owns_titlebar_drag: false,
        app_id: Some("pawsh".to_string()),
        focus: true,
        show: true,
        ..Default::default()
    }
}

/// Resets the GPUI window surface back to solid [`WindowBackgroundAppearance::Opaque`].
///
/// Invoked by Core whenever `pawsh.window_effects` is disabled or absent.
pub fn apply_opaque_surface(window: &mut Window) {
    window.set_background_appearance(WindowBackgroundAppearance::Opaque);
}

/// Applies [`SurfaceStyle`] backdrop appearance and logs platform backdrop synchronization.
pub fn apply_surface_backdrop(window: &mut Window, style: &SurfaceStyle, is_light: bool) {
    let clamped = style.clamped();
    let appearance = gpui_background_appearance(clamped.backdrop_mode);
    window.set_background_appearance(appearance);
    tracing::debug!(
        backdrop = ?clamped.backdrop_mode,
        window_opacity = clamped.window_opacity,
        chrome_opacity = clamped.chrome_opacity,
        blur_radius = clamped.blur_radius,
        is_light,
        "applied window surface backdrop"
    );
}

/// Handles left mouse-down on non-interactive titlebar drag regions across platforms.
///
/// Callers must NOT call `cx.stop_propagation()` on titlebar drag regions: on Windows,
/// native dragging and double-click maximize are performed by `DefWindowProcW` handling
/// `WM_NCLBUTTONDOWN` / `WM_NCLBUTTONDBLCLK` on `HTCAPTION`, which `gpui_platform_windows`
/// skips whenever a GPUI mouse-down listener stops propagation.
pub fn handle_titlebar_drag_mouse_down(event: &MouseDownEvent, window: &mut Window) {
    if event.button != MouseButton::Left {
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
        assert!(!opts.app_owns_titlebar_drag);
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
    }
}
