//! Core window chrome geometry constants, GPUI 0.3 window options (preserving
//! `app_id: Some("pawsh")`), cross-platform titlebar dragging, 8-edge CSD resize handles,
//! and backdrop surface helpers.

use gpui::{
    AnyElement, Bounds, CursorStyle, Decorations, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, Pixels, ResizeEdge, Styled, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowOptions, div, point, px,
    size,
};
use pawsh_core::{BackdropMode, SurfaceStyle};

/// Unified custom titlebar height across all platforms (logical pixels).
pub const TITLEBAR_HEIGHT: f32 = 38.0;

/// Compact bottom status bar height across all platforms (logical pixels).
pub const STATUSBAR_HEIGHT: f32 = 26.0;

/// Height of the conditional split-pane header bar.
pub const PANE_HEADER_HEIGHT: f32 = 24.0;

/// Default collapsible sidebar width (logical pixels).
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 264.0;

/// Left padding reserved on macOS for native AppKit traffic-light window controls.
pub const MACOS_TRAFFIC_LIGHT_INSET: f32 = 78.0;

/// Left padding on Windows & Linux for the Pawsh app icon.
pub const NON_MACOS_LEFT_BRAND_INSET: f32 = 36.0;

/// Right window control cluster width on Windows (3 × 46px Fluent buttons).
pub const WINDOWS_RIGHT_CONTROLS_WIDTH: f32 = 138.0;

/// Right window control cluster width on Linux CSD (3 × 28px rounded buttons + gaps).
pub const LINUX_RIGHT_CONTROLS_WIDTH: f32 = 100.0;

/// Right window control cluster width on macOS (controls sit on the left).
pub const MACOS_RIGHT_CONTROLS_WIDTH: f32 = 0.0;

/// Minimum supported window dimensions (logical pixels).
pub const MIN_WINDOW_WIDTH: f32 = 720.0;
pub const MIN_WINDOW_HEIGHT: f32 = 480.0;

const CLIENT_RESIZE_EDGE_PX: f32 = 6.0;
const CLIENT_RESIZE_CORNER_PX: f32 = 10.0;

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

/// Builds verified GPUI 0.3 [`WindowOptions`] guaranteeing smooth window dragging,
/// edge/corner resizing, native macOS traffic lights, and `app_id: Some("pawsh")`.
///
/// Defaults to [`WindowBackgroundAppearance::Opaque`] in Core; `pawsh.window_effects`
/// updates backdrop appearance live when enabled.
pub fn pawsh_window_options(
    bounds: Bounds<Pixels>,
    window_background: WindowBackgroundAppearance,
) -> WindowOptions {
    #[cfg(target_os = "macos")]
    let window_decorations = Some(WindowDecorations::Server);
    #[cfg(not(target_os = "macos"))]
    let window_decorations = Some(WindowDecorations::Client);

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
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

/// Handles left mouse-down on non-interactive titlebar drag regions across all platforms.
pub fn handle_titlebar_drag_mouse_down(event: &MouseDownEvent, window: &mut Window) {
    if event.button != MouseButton::Left {
        return;
    }
    if event.click_count >= 2 {
        window.titlebar_double_click();
    } else {
        window.start_window_move();
    }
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
    let corner = px(CLIENT_RESIZE_CORNER_PX);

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
                .right(corner)
                .h(edge)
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
                .top(corner)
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
                .w(corner)
                .h(corner)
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
        assert!(tb.traffic_light_position.is_some());
    }
}
