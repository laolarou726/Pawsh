//! Cross-platform window modes (`P2.6`) and OS shell integration helpers (`P0.3`):
//! - **Always on Top** (`HWND_TOPMOST` / `HWND_NOTOPMOST` on Windows; AppKit `NSWindow`
//!   `NSFloatingWindowLevel` / `NSNormalWindowLevel` on macOS; EWMH `_NET_WM_STATE_ABOVE` on
//!   Linux X11; safe fallback on Wayland)
//! - **Audio Bell** (`AudioBellMode::{Off, System, Custom}` with non-blocking OS playback)
//! - **Taskbar Progress** (Windows COM `ITaskbarList3` for `OSC 9;4`; safe fallback elsewhere)
//! - **Quake / Drop-Down Visor Window** (deferred OS geometry & Z-order mutation across Windows,
//!   macOS, Linux X11, and Wayland with monitor targeting, work-area clamping, blur grace, and
//!   clean restoration of normal window bounds)
//! - **System Tray / Minimize-to-Tray** (Win32 `Shell_NotifyIconW`; safe fallback elsewhere)
//!
//! Pure-Rust supply chain: zero external C dependencies or extra crate dependencies.

#[cfg(target_os = "macos")]
mod macos_native;
mod platform_chrome;
mod quake;
#[cfg(target_os = "windows")]
mod win32_native;
#[cfg(all(unix, not(target_os = "macos")))]
mod x11_native;

#[cfg(test)]
mod tests;

pub use platform_chrome::{SystemTrayController, apply_taskbar_progress, play_audio_bell};
#[cfg(any(target_os = "macos", test))]
pub use quake::compute_macos_quake_nsrect;
#[cfg(any(target_os = "windows", all(unix, not(target_os = "macos")), test))]
pub use quake::compute_physical_quake_rect;
pub use quake::{
    MACOS_COLLECTION_BEHAVIOR_UNSET, QUAKE_SHOW_BLUR_GRACE, QUAKE_TOGGLE_DEBOUNCE, QuakeBlurReason,
    QuakeWindowController, compute_quake_bounds, resolve_quake_display,
};

#[cfg(target_os = "macos")]
pub use macos_native::MacosQuakeBlurMonitor;

#[cfg(target_os = "macos")]
static MACOS_DOCK_ICON_HIDDEN: AtomicBool = AtomicBool::new(false);

/// Records the initial macOS `NSApplicationActivationPolicy` applied before `application.run`
/// (`WindowingRequest::Headless` -> `ActivationPolicy::Accessory`) so subsequent workbench syncs
/// avoid redundant policy flips.
pub fn mark_macos_dock_icon_hidden_initial(hidden: bool) {
    #[cfg(target_os = "macos")]
    {
        MACOS_DOCK_ICON_HIDDEN.store(hidden, Ordering::Release);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = hidden;
    }
}

/// Applies the macOS Dock icon visibility policy (`ActivationPolicy::Accessory` when `hidden`,
/// `ActivationPolicy::Regular` otherwise) only when it differs from the currently active policy.
///
/// Returns `true` when the activation policy actually transitioned (so callers can refresh the
/// Quake blur grace window across macOS's brief `Regular -> Accessory` deactivation bounce).
pub fn apply_macos_dock_icon_hidden(
    hidden: bool,
    window: &Window,
    window_alive: &Arc<AtomicBool>,
    cx: &mut App,
) -> bool {
    #[cfg(target_os = "macos")]
    {
        let prev = MACOS_DOCK_ICON_HIDDEN.swap(hidden, Ordering::AcqRel);
        if prev == hidden {
            return false;
        }
        let policy = if hidden {
            gpui_kit::ActivationPolicy::Accessory
        } else {
            gpui_kit::ActivationPolicy::Regular
        };
        cx.set_activation_policy(policy);
        if let Some(ns_view_addr) = macos_native::resolve_ns_view_addr(window) {
            let alive = Arc::clone(window_alive);
            cx.spawn(async move |cx| {
                // Allow WindowServer to complete the activation-policy transition before restoring
                // key/active status on the visible window (fixes both Regular -> Accessory blur
                // bounce and Accessory -> Regular menu bar reactivation).
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(50))
                    .await;
                if !alive.load(Ordering::Acquire) {
                    return;
                }
                cx.foreground_executor()
                    .spawn(async move {
                        if !alive.load(Ordering::Acquire) {
                            return;
                        }
                        macos_native::reactivate_window_if_visible(ns_view_addr);
                    })
                    .detach();
            })
            .detach();
        }
        tracing::info!(
            hide_dock_icon = hidden,
            "updated macOS Quake Dock icon activation policy"
        );
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (hidden, window, window_alive, cx);
        false
    }
}

/// Returns `true` when `window` currently resides on the active macOS Space (always `true` on
/// non-macOS targets or headless test windows).
pub fn is_native_window_on_active_space(window: &Window) -> bool {
    #[cfg(target_os = "macos")]
    {
        macos_native::is_window_on_active_space(window)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        true
    }
}

#[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
use quake::f64_to_i32;
#[cfg(any(target_os = "macos", test))]
use quake::{QUAKE_MIN_LOGICAL_HEIGHT, QUAKE_MIN_LOGICAL_WIDTH};

use gpui_kit::{App, Bounds, Window, point, px, size};
use pawsh_config::{QuakeMonitor, QuakeSettings, WindowBoundsState};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Returns `true` when `window` is backed by a live Linux X11 window handle (used to gate
/// X11 `XGrabKey` global hotkey registration away from pure Wayland and headless tests).
pub fn is_window_x11(window: &Window) -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        HasWindowHandle::window_handle(window).is_ok_and(|h| {
            matches!(
                h.as_raw(),
                RawWindowHandle::Xcb(_) | RawWindowHandle::Xlib(_)
            )
        })
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = window;
        false
    }
}

/// Queries the native OS to detect whether `window` is currently hidden or minimized, so toggling
/// Quake mode after an external minimize/hide always summons instead of re-hiding.
pub fn is_native_window_hidden_or_minimized(window: &Window) -> bool {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn IsWindow(hwnd: isize) -> i32;
            fn IsWindowVisible(hwnd: isize) -> i32;
            fn IsIconic(hwnd: isize) -> i32;
        }
        if let Some(hwnd) = crate::workbench::window_drag::resolve_window_native_hwnd(window) {
            // SAFETY: `hwnd` is the live Win32 handle of `window`.
            return unsafe {
                IsWindow(hwnd) != 0 && (IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0)
            };
        }
        false
    }

    #[cfg(target_os = "macos")]
    {
        macos_native::is_window_hidden_or_minimized(window)
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = window;
        false
    }
}

/// Returns `true` when OS focus genuinely moved away from Pawsh to an external application
/// (filtering out transient own-process focus transfers such as IME candidate popups, native
/// dialogs, secondary Pawsh windows, or `SetWindowPos` activation bounces).
pub fn is_native_window_blurred_to_external_app(window: &Window) -> bool {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetForegroundWindow() -> isize;
            fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcessId() -> u32;
        }
        let Some(hwnd) = crate::workbench::window_drag::resolve_window_native_hwnd(window) else {
            return true;
        };
        // SAFETY: Win32 foreground queries take scalar/stack-local arguments only.
        unsafe {
            let fg = GetForegroundWindow();
            if fg == 0 || fg == hwnd {
                return false;
            }
            let mut fg_pid = 0u32;
            let _ = GetWindowThreadProcessId(fg, &raw mut fg_pid);
            fg_pid != GetCurrentProcessId()
        }
    }

    #[cfg(target_os = "macos")]
    {
        macos_native::is_window_blurred_away(window)
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = window;
        true
    }
}

/// Resolves the live Win32 `HWND` for `window`, falling back to the active Pawsh window in
/// non-test builds when GPUI's raw handle isn't directly available.
#[cfg(target_os = "windows")]
fn resolve_target_hwnd(window: &Window) -> Option<isize> {
    if let Some(hwnd) = crate::workbench::window_drag::resolve_window_native_hwnd(window) {
        return Some(hwnd);
    }
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        active_pawsh_hwnd()
    }
}

/// Resolves the live Win32 `HWND` for the current UI thread's active Pawsh window.
#[cfg(target_os = "windows")]
pub(super) fn active_pawsh_hwnd() -> Option<isize> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetActiveWindow() -> isize;
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    // SAFETY: Win32 window queries take scalar/stack-local arguments and perform no aliasing writes.
    unsafe {
        let active = GetActiveWindow();
        if active != 0 {
            return Some(active);
        }
        let fg = GetForegroundWindow();
        if fg != 0 {
            let mut pid = 0u32;
            let _ = GetWindowThreadProcessId(fg, &raw mut pid);
            if pid == GetCurrentProcessId() {
                return Some(fg);
            }
        }
        None
    }
}

/// macOS `NSWindowLevel` constants matching Apple's `CGWindowLevel.h` / `NSWindow.h`
/// (`kCGNormalWindowLevel = 0`, `kCGFloatingWindowLevel = 3`).
#[cfg(any(target_os = "macos", test))]
const MACOS_NORMAL_WINDOW_LEVEL: isize = 0;
#[cfg(any(target_os = "macos", test))]
const MACOS_FLOATING_WINDOW_LEVEL: isize = 3;

#[cfg(any(target_os = "macos", test))]
#[inline]
const fn macos_window_level(enabled: bool) -> isize {
    if enabled {
        MACOS_FLOATING_WINDOW_LEVEL
    } else {
        MACOS_NORMAL_WINDOW_LEVEL
    }
}

/// Applies the native OS Always-on-Top (topmost Z-order) flag to `window`, deferred onto
/// `cx.foreground_executor()` so synchronous OS messages never re-enter GPUI's `App` borrow.
///
/// Returns `true` when the OS flag was scheduled natively, or `false` on platforms using
/// graceful fallback (e.g. Wayland or headless tests).
pub fn apply_always_on_top(
    window: &Window,
    enabled: bool,
    window_alive: &Arc<AtomicBool>,
    cx: &App,
) -> bool {
    #[cfg(target_os = "windows")]
    {
        if let Some(hwnd) = resolve_target_hwnd(window) {
            let alive = Arc::clone(window_alive);
            let insert_after = if enabled {
                win32_native::HWND_TOPMOST
            } else {
                win32_native::HWND_NOTOPMOST
            };
            cx.foreground_executor()
                .spawn(async move {
                    if !alive.load(Ordering::Acquire) {
                        return;
                    }
                    // SAFETY: Runs outside GPUI's `App` borrow; checks `IsWindow(hwnd)` first.
                    unsafe {
                        if win32_native::IsWindow(hwnd) != 0 {
                            let _ = win32_native::SetWindowPos(
                                hwnd,
                                insert_after,
                                0,
                                0,
                                0,
                                0,
                                win32_native::SWP_NOMOVE
                                    | win32_native::SWP_NOSIZE
                                    | win32_native::SWP_NOACTIVATE,
                            );
                        }
                    }
                })
                .detach();
            return true;
        }
        false
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(ns_view_addr) = macos_native::resolve_ns_view_addr(window) {
            let alive = Arc::clone(window_alive);
            cx.foreground_executor()
                .spawn(async move {
                    if !alive.load(Ordering::Acquire) {
                        return;
                    }
                    macos_native::set_window_level_deferred(ns_view_addr, enabled);
                })
                .detach();
            return true;
        }
        false
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some((conn_addr, x_window)) = x11_native::resolve_xcb_handles(window) {
            let alive = Arc::clone(window_alive);
            cx.foreground_executor()
                .spawn(async move {
                    if !alive.load(Ordering::Acquire) {
                        return;
                    }
                    let _ = x11_native::set_always_on_top_deferred(conn_addr, x_window, enabled);
                })
                .detach();
            return true;
        }
        let _ = (window_alive, cx);
        tracing::debug!(
            enabled,
            "always-on-top native toggle requested (graceful platform fallback)"
        );
        false
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        let _ = (window, enabled, window_alive, cx);
        false
    }
}

/// Moves/resizes and shows/hides a Quake visor window cleanly across Windows, macOS, Linux X11,
/// and Wayland.
///
/// All native OS mutations that synchronously fire platform callbacks (`WM_MOVE`, `WM_SIZE`,
/// `WM_SHOWWINDOW`, `windowDidMove:`, `windowDidResize:`) are strictly deferred onto
/// `cx.foreground_executor()` so they NEVER execute while GPUI holds a mutable borrow of `App`.
///
/// When `visible == false` and `can_hide_completely == false` (no OS global hotkey is registered
/// on Windows/X11), the window minimizes instead of vanishing off the taskbar so the user can
/// always recover it.
#[allow(
    clippy::too_many_arguments,
    reason = "Quake geometry application threads window, config, visibility, hotkey flag, macOS restore slot, liveness flag, and App"
)]
pub fn apply_quake_window_geometry(
    window: &mut Window,
    quake_cfg: &QuakeSettings,
    visible: bool,
    can_hide_completely: bool,
    saved_macos_behavior: Option<&Arc<AtomicUsize>>,
    window_alive: &Arc<AtomicBool>,
    cx: &App,
) {
    apply_quake_window_geometry_with_focus(
        window,
        quake_cfg,
        visible,
        can_hide_completely,
        true,
        saved_macos_behavior,
        window_alive,
        cx,
    );
}

/// Variant of [`apply_quake_window_geometry`] controlling whether hiding on macOS should also
/// call `[NSApp hide:]` to return focus to the previously active application (`true` for manual
/// toggle-hide; `false` for blur-hide where focus already moved to the user's target surface).
#[allow(
    clippy::too_many_arguments,
    reason = "Quake geometry application threads window, config, visibility, hotkey flag, focus-return flag, macOS restore slot, liveness flag, and App"
)]
pub fn apply_quake_window_geometry_with_focus(
    window: &mut Window,
    quake_cfg: &QuakeSettings,
    visible: bool,
    can_hide_completely: bool,
    return_focus_to_prev_app: bool,
    saved_macos_behavior: Option<&Arc<AtomicUsize>>,
    window_alive: &Arc<AtomicBool>,
    cx: &App,
) {
    let clamped = quake_cfg.clamped();
    let _ = (
        &clamped,
        can_hide_completely,
        return_focus_to_prev_app,
        saved_macos_behavior,
        window_alive,
    );

    #[cfg(target_os = "windows")]
    {
        if let Some(hwnd) = resolve_target_hwnd(window) {
            let alive = Arc::clone(window_alive);
            cx.foreground_executor()
                .spawn(async move {
                    if !alive.load(Ordering::Acquire) {
                        return;
                    }
                    win32_native::apply_quake_deferred(
                        hwnd,
                        &clamped,
                        visible,
                        can_hide_completely,
                    );
                })
                .detach();
            return;
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(ns_view_addr) = macos_native::resolve_ns_view_addr(window) {
            let alive = Arc::clone(window_alive);
            let behavior_slot = saved_macos_behavior.cloned();
            cx.foreground_executor()
                .spawn(async move {
                    if !alive.load(Ordering::Acquire) {
                        return;
                    }
                    macos_native::apply_quake_deferred(
                        ns_view_addr,
                        &clamped,
                        visible,
                        return_focus_to_prev_app,
                        behavior_slot.as_ref(),
                    );
                })
                .detach();
            return;
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let work_area = resolve_quake_display(window, &clamped.monitor, cx).map_or_else(
            || Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0))),
            |d| d.visible_bounds(),
        );
        let quake_bounds = compute_quake_bounds(work_area, &clamped);

        if let Some((conn_addr, x_window)) = x11_native::resolve_xcb_handles(window) {
            if !visible && !can_hide_completely {
                window.minimize_window();
                return;
            }
            let alive = Arc::clone(window_alive);
            let scale = window.scale_factor();
            cx.foreground_executor()
                .spawn(async move {
                    if !alive.load(Ordering::Acquire) {
                        return;
                    }
                    x11_native::apply_quake_deferred(
                        conn_addr,
                        x_window,
                        quake_bounds,
                        scale,
                        visible,
                    );
                })
                .detach();
            return;
        }

        // Wayland (or headless test fallback): resize to Quake visor dimensions and activate/minimize.
        if visible {
            window.resize(quake_bounds.size);
            window.activate_window();
        } else if raw_window_handle::HasWindowHandle::window_handle(window).is_ok() {
            window.minimize_window();
        }
    }

    // Headless TestWindow / generic fallback (never reached on live Windows/macOS handles above).
    #[cfg(any(target_os = "windows", target_os = "macos", not(unix)))]
    {
        let work_area = resolve_quake_display(window, &clamped.monitor, cx).map_or_else(
            || Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0))),
            |d| d.visible_bounds(),
        );
        let quake_bounds = compute_quake_bounds(work_area, &clamped);
        if visible {
            window.resize(quake_bounds.size);
            window.activate_window();
        } else if raw_window_handle::HasWindowHandle::window_handle(window).is_ok() {
            window.minimize_window();
        }
    }
}

/// Restores a Quake visor window back to normal floating/windowed geometry, clearing visor
/// topmost/Spaces overrides (while preserving explicit `always_on_top`).
pub fn restore_normal_window_geometry(
    window: &mut Window,
    saved_bounds: Option<WindowBoundsState>,
    always_on_top: bool,
    saved_macos_behavior: Option<&Arc<AtomicUsize>>,
    window_alive: &Arc<AtomicBool>,
    cx: &App,
) {
    let _ = (saved_macos_behavior, window_alive, always_on_top);

    #[cfg(target_os = "windows")]
    {
        if let Some(hwnd) = resolve_target_hwnd(window) {
            let alive = Arc::clone(window_alive);
            cx.foreground_executor()
                .spawn(async move {
                    if !alive.load(Ordering::Acquire) {
                        return;
                    }
                    win32_native::restore_normal_deferred(
                        hwnd,
                        saved_bounds.as_ref(),
                        always_on_top,
                    );
                })
                .detach();
            return;
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(ns_view_addr) = macos_native::resolve_ns_view_addr(window) {
            let alive = Arc::clone(window_alive);
            let behavior_slot = saved_macos_behavior.cloned();
            cx.foreground_executor()
                .spawn(async move {
                    if !alive.load(Ordering::Acquire) {
                        return;
                    }
                    macos_native::restore_normal_deferred(
                        ns_view_addr,
                        saved_bounds.as_ref(),
                        behavior_slot.as_ref(),
                        always_on_top,
                    );
                })
                .detach();
            return;
        }
    }

    let work_area = resolve_quake_display(window, &QuakeMonitor::Primary, cx).map_or_else(
        || Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0))),
        |d| d.visible_bounds(),
    );
    let restored_bounds = saved_bounds.as_ref().map_or_else(
        || {
            let w = 1240.0_f32.min(f32::from(work_area.size.width));
            let h = 780.0_f32.min(f32::from(work_area.size.height));
            Bounds::new(
                point(
                    px(f32::from(work_area.origin.x) + (f32::from(work_area.size.width) - w) * 0.5),
                    px(f32::from(work_area.origin.y)
                        + (f32::from(work_area.size.height) - h) * 0.5),
                ),
                size(px(w), px(h)),
            )
        },
        crate::workbench::workspace_persistence::gpui_bounds_from_persisted,
    );

    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some((conn_addr, x_window)) = x11_native::resolve_xcb_handles(window) {
        let alive = Arc::clone(window_alive);
        let scale = window.scale_factor();
        cx.foreground_executor()
            .spawn(async move {
                if !alive.load(Ordering::Acquire) {
                    return;
                }
                x11_native::restore_normal_deferred(
                    conn_addr,
                    x_window,
                    restored_bounds,
                    scale,
                    always_on_top,
                );
            })
            .detach();
        return;
    }

    window.resize(restored_bounds.size);
    window.activate_window();
}

/// Nudges Win32 `WM_SETCURSOR` when a hovered GPUI window changes its overlay state without
/// pointer movement (working around `gpui_platform_windows::handle_cursor_changed` only invoking
/// `SetCursor` on cursor visibility toggles rather than transitions between two visible cursors).
pub fn refresh_native_cursor_if_hovered(native_hwnd: Option<isize>, window: &Window) {
    #[cfg(target_os = "windows")]
    {
        const WM_SETCURSOR: u32 = 0x0020;
        const WM_MOUSEMOVE: isize = 0x0200;
        const HTCLIENT: isize = 1;
        #[link(name = "user32")]
        unsafe extern "system" {
            fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
        }
        if !window.is_window_hovered() {
            return;
        }
        let Some(hwnd) = native_hwnd.filter(|&h| h != 0) else {
            return;
        };
        // SAFETY: `hwnd` is the live native handle for this GPUI window; posting `WM_SETCURSOR`
        // with `(hwnd, MAKELPARAM(HTCLIENT, WM_MOUSEMOVE))` queues a standard cursor refresh
        // behind GPUI's `WM_GPUI_CURSOR_STYLE_CHANGED` message in FIFO order.
        unsafe {
            let lparam = HTCLIENT | (WM_MOUSEMOVE << 16);
            let _ = PostMessageW(hwnd, WM_SETCURSOR, hwnd.cast_unsigned(), lparam);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (native_hwnd, window);
    }
}
