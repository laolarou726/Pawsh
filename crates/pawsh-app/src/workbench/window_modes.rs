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

use gpui_kit::{App, Bounds, Pixels, PlatformDisplay, Window, point, px, size};
use pawsh_config::{AudioBellMode, QuakeEdge, QuakeMonitor, QuakeSettings, WindowBoundsState};
#[cfg(target_os = "windows")]
use pawsh_plugin_api::TerminalProgressState;
use pawsh_plugin_api::TerminalProgressUpdate;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Minimum logical visor width/height so titlebar and terminal viewport stay usable even at
/// small `height_percent` settings (e.g. 15–30% on compact laptop screens).
const QUAKE_MIN_LOGICAL_WIDTH: f32 = 320.0;
const QUAKE_MIN_LOGICAL_HEIGHT: f32 = 180.0;

/// Grace window immediately after summoning a Quake visor during which transient OS focus
/// flickers (`WM_ACTIVATE`, Space transitions, `makeKeyAndOrderFront:`) will not trigger
/// `hide_on_blur`.
pub const QUAKE_SHOW_BLUR_GRACE: Duration = Duration::from_millis(400);

/// Coalescing window preventing double-toggles when OS global hotkey and in-window keybinding
/// events race within the same keypress.
pub const QUAKE_TOGGLE_DEBOUNCE: Duration = Duration::from_millis(80);

/// Sentinel value indicating no original macOS `NSWindow.collectionBehavior` has been recorded yet.
pub const MACOS_COLLECTION_BEHAVIOR_UNSET: usize = usize::MAX;

/// Per-window Quake / drop-down visor state.
#[derive(Clone, Debug)]
pub struct QuakeWindowController {
    pub visor_active: bool,
    pub visible: bool,
    /// Temporary per-window toggle that pauses `hide_on_blur` without mutating `config.toml`.
    pub keep_open_pinned: bool,
    /// Layout snapshot saved when entering Zen mode via `core.quake_toggle_zen`.
    pub saved_pre_zen_layout: Option<pawsh_config::QuakeLayoutSettings>,
    pub saved_normal_bounds: Option<WindowBoundsState>,
    pub last_shown_at: Option<Instant>,
    pub last_toggle_at: Option<Instant>,
    pub saved_macos_collection_behavior: Arc<AtomicUsize>,
}

impl Default for QuakeWindowController {
    fn default() -> Self {
        Self::new(false)
    }
}

impl QuakeWindowController {
    pub fn new(enabled: bool) -> Self {
        Self {
            visor_active: enabled,
            visible: true,
            keep_open_pinned: false,
            saved_pre_zen_layout: None,
            saved_normal_bounds: None,
            last_shown_at: None,
            last_toggle_at: None,
            saved_macos_collection_behavior: Arc::new(AtomicUsize::new(
                MACOS_COLLECTION_BEHAVIOR_UNSET,
            )),
        }
    }

    /// Records that the Quake visor was just summoned/focused at `now`.
    pub fn mark_shown(&mut self, now: Instant) {
        self.visible = true;
        self.last_shown_at = Some(now);
    }

    /// Returns `true` when `now` falls inside [`QUAKE_SHOW_BLUR_GRACE`] after the last summon.
    #[must_use]
    pub fn is_within_show_grace(&self, now: Instant) -> bool {
        self.last_shown_at
            .is_some_and(|shown| now.saturating_duration_since(shown) < QUAKE_SHOW_BLUR_GRACE)
    }

    /// Returns `true` when a duplicate toggle arrived within [`QUAKE_TOGGLE_DEBOUNCE`], otherwise
    /// stamps `last_toggle_at` and returns `false`.
    pub fn should_debounce_toggle(&mut self, now: Instant) -> bool {
        if let Some(prev) = self.last_toggle_at
            && now.saturating_duration_since(prev) < QUAKE_TOGGLE_DEBOUNCE
        {
            return true;
        }
        self.last_toggle_at = Some(now);
        false
    }
}

/// Computes the exact GPUI logical window rectangle for a Quake visor docked to `config.edge`
/// covering `config.height_percent` of `display_bounds` along the drop-down axis and
/// `config.width_percent` centered along the cross-axis, inset by `config.edge_margin_px`.
#[must_use]
pub fn compute_quake_bounds(
    display_bounds: Bounds<Pixels>,
    config: &QuakeSettings,
) -> Bounds<Pixels> {
    let clamped = config.clamped();
    let frac = f32::from(clamped.height_percent) / 100.0;
    let cross_frac = f32::from(clamped.width_percent) / 100.0;
    let raw_dx = f32::from(display_bounds.origin.x);
    let raw_dy = f32::from(display_bounds.origin.y);
    let raw_dw = f32::from(display_bounds.size.width).max(QUAKE_MIN_LOGICAL_WIDTH);
    let raw_dh = f32::from(display_bounds.size.height).max(QUAKE_MIN_LOGICAL_HEIGHT);
    let margin = f32::from(clamped.edge_margin_px);
    let mx = margin.min(((raw_dw - QUAKE_MIN_LOGICAL_WIDTH) * 0.5).max(0.0));
    let my = margin.min(((raw_dh - QUAKE_MIN_LOGICAL_HEIGHT) * 0.5).max(0.0));
    let dx = raw_dx + mx;
    let dy = raw_dy + my;
    let dw = (raw_dw - mx * 2.0).max(QUAKE_MIN_LOGICAL_WIDTH.min(raw_dw));
    let dh = (raw_dh - my * 2.0).max(QUAKE_MIN_LOGICAL_HEIGHT.min(raw_dh));

    match clamped.edge {
        QuakeEdge::Top => {
            let w = (dw * cross_frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_WIDTH.min(dw), dw);
            let h = (dh * frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_HEIGHT.min(dh), dh);
            let x = dx + ((dw - w) * 0.5).round();
            Bounds::new(point(px(x), px(dy)), size(px(w), px(h)))
        }
        QuakeEdge::Bottom => {
            let w = (dw * cross_frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_WIDTH.min(dw), dw);
            let h = (dh * frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_HEIGHT.min(dh), dh);
            let x = dx + ((dw - w) * 0.5).round();
            Bounds::new(point(px(x), px(dy + dh - h)), size(px(w), px(h)))
        }
        QuakeEdge::Left => {
            let w = (dw * frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_WIDTH.min(dw), dw);
            let h = (dh * cross_frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_HEIGHT.min(dh), dh);
            let y = dy + ((dh - h) * 0.5).round();
            Bounds::new(point(px(dx), px(y)), size(px(w), px(h)))
        }
        QuakeEdge::Right => {
            let w = (dw * frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_WIDTH.min(dw), dw);
            let h = (dh * cross_frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_HEIGHT.min(dh), dh);
            let y = dy + ((dh - h) * 0.5).round();
            Bounds::new(point(px(dx + dw - w), px(y)), size(px(w), px(h)))
        }
    }
}

/// Computes exact physical `(x, y, width, height)` in top-left screen coordinates directly from
/// an OS monitor work-area rectangle (`left, top, right, bottom`), avoiding mixed-DPI rounding
/// errors on multi-monitor Windows and X11 setups.
#[cfg(any(target_os = "windows", all(unix, not(target_os = "macos")), test))]
#[allow(
    dead_code,
    reason = "pure physical-pixel Quake rect helper is compiled on all targets for unit tests"
)]
#[must_use]
pub fn compute_physical_quake_rect(
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    config: &QuakeSettings,
    scale_factor: f32,
) -> (i32, i32, i32, i32) {
    let clamped = config.clamped();
    let frac = f64::from(clamped.height_percent) / 100.0;
    let cross_frac = f64::from(clamped.width_percent) / 100.0;
    let scale = if scale_factor.is_finite() && scale_factor > 0.25 {
        f64::from(scale_factor)
    } else {
        1.0
    };
    let work_w = i64::from(work_right) - i64::from(work_left);
    let work_h = i64::from(work_bottom) - i64::from(work_top);
    let min_w = f64_to_i32((f64::from(QUAKE_MIN_LOGICAL_WIDTH) * scale).round());
    let min_h = f64_to_i32((f64::from(QUAKE_MIN_LOGICAL_HEIGHT) * scale).round());

    let raw_dw = i32::try_from(work_w.max(1)).unwrap_or(i32::MAX);
    let raw_dh = i32::try_from(work_h.max(1)).unwrap_or(i32::MAX);
    let margin_px = f64_to_i32((f64::from(clamped.edge_margin_px) * scale).round()).max(0);
    let mx = margin_px.min(raw_dw.saturating_sub(min_w).max(0) / 2);
    let my = margin_px.min(raw_dh.saturating_sub(min_h).max(0) / 2);
    let left = work_left.saturating_add(mx);
    let top = work_top.saturating_add(my);
    let right = work_right.saturating_sub(mx);
    let bottom = work_bottom.saturating_sub(my);
    let dw = raw_dw.saturating_sub(mx.saturating_mul(2)).max(1);
    let dh = raw_dh.saturating_sub(my.saturating_mul(2)).max(1);

    match clamped.edge {
        QuakeEdge::Top => {
            let w = f64_to_i32((f64::from(dw) * cross_frac).round()).clamp(min_w.min(dw), dw);
            let h = f64_to_i32((f64::from(dh) * frac).round()).clamp(min_h.min(dh), dh);
            let x = left.saturating_add(dw.saturating_sub(w) / 2);
            (x, top, w, h)
        }
        QuakeEdge::Bottom => {
            let w = f64_to_i32((f64::from(dw) * cross_frac).round()).clamp(min_w.min(dw), dw);
            let h = f64_to_i32((f64::from(dh) * frac).round()).clamp(min_h.min(dh), dh);
            let x = left.saturating_add(dw.saturating_sub(w) / 2);
            (x, bottom.saturating_sub(h), w, h)
        }
        QuakeEdge::Left => {
            let w = f64_to_i32((f64::from(dw) * frac).round()).clamp(min_w.min(dw), dw);
            let h = f64_to_i32((f64::from(dh) * cross_frac).round()).clamp(min_h.min(dh), dh);
            let y = top.saturating_add(dh.saturating_sub(h) / 2);
            (left, y, w, h)
        }
        QuakeEdge::Right => {
            let w = f64_to_i32((f64::from(dw) * frac).round()).clamp(min_w.min(dw), dw);
            let h = f64_to_i32((f64::from(dh) * cross_frac).round()).clamp(min_h.min(dh), dh);
            let y = top.saturating_add(dh.saturating_sub(h) / 2);
            (right.saturating_sub(w), y, w, h)
        }
    }
}

/// Computes exact AppKit bottom-left-origin `(x, y, width, height)` for a Quake visor inside a
/// macOS `NSScreen.visibleFrame`.
///
/// Remember: AppKit's vertical axis increases upward, so `QuakeEdge::Top` anchors at
/// `vf_y + vf_h - h` while `QuakeEdge::Bottom` anchors at `vf_y`.
#[cfg(any(target_os = "macos", test))]
#[allow(
    dead_code,
    reason = "pure AppKit bottom-left coordinate helper is compiled on all targets for unit tests"
)]
#[must_use]
pub fn compute_macos_quake_nsrect(
    vf_x: f64,
    vf_y: f64,
    vf_w: f64,
    vf_h: f64,
    config: &QuakeSettings,
) -> (f64, f64, f64, f64) {
    let clamped = config.clamped();
    let frac = f64::from(clamped.height_percent) / 100.0;
    let cross_frac = f64::from(clamped.width_percent) / 100.0;
    let raw_dw = vf_w.max(f64::from(QUAKE_MIN_LOGICAL_WIDTH));
    let raw_dh = vf_h.max(f64::from(QUAKE_MIN_LOGICAL_HEIGHT));
    let margin = f64::from(clamped.edge_margin_px);
    let mx = margin.min(((raw_dw - f64::from(QUAKE_MIN_LOGICAL_WIDTH)) * 0.5).max(0.0));
    let my = margin.min(((raw_dh - f64::from(QUAKE_MIN_LOGICAL_HEIGHT)) * 0.5).max(0.0));
    let x0 = vf_x + mx;
    let y0 = vf_y + my;
    let dw = (raw_dw - mx * 2.0).max(f64::from(QUAKE_MIN_LOGICAL_WIDTH).min(raw_dw));
    let dh = (raw_dh - my * 2.0).max(f64::from(QUAKE_MIN_LOGICAL_HEIGHT).min(raw_dh));
    let min_w = f64::from(QUAKE_MIN_LOGICAL_WIDTH).min(dw);
    let min_h = f64::from(QUAKE_MIN_LOGICAL_HEIGHT).min(dh);

    match clamped.edge {
        QuakeEdge::Top => {
            let w = (dw * cross_frac).round().clamp(min_w, dw);
            let h = (dh * frac).round().clamp(min_h, dh);
            let x = x0 + ((dw - w) * 0.5).round();
            (x, y0 + dh - h, w, h)
        }
        QuakeEdge::Bottom => {
            let w = (dw * cross_frac).round().clamp(min_w, dw);
            let h = (dh * frac).round().clamp(min_h, dh);
            let x = x0 + ((dw - w) * 0.5).round();
            (x, y0, w, h)
        }
        QuakeEdge::Left => {
            let w = (dw * frac).round().clamp(min_w, dw);
            let h = (dh * cross_frac).round().clamp(min_h, dh);
            let y = y0 + ((dh - h) * 0.5).round();
            (x0, y, w, h)
        }
        QuakeEdge::Right => {
            let w = (dw * frac).round().clamp(min_w, dw);
            let h = (dh * cross_frac).round().clamp(min_h, dh);
            let y = y0 + ((dh - h) * 0.5).round();
            (x0 + dw - w, y, w, h)
        }
    }
}

#[cfg(any(target_os = "windows", all(unix, not(target_os = "macos")), test))]
#[inline]
fn f64_to_i32(v: f64) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    let clamped = v.clamp(f64::from(i32::MIN), f64::from(i32::MAX));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "finite f64 value is clamped strictly within [i32::MIN, i32::MAX]"
    )]
    {
        clamped as i32
    }
}

/// Selects the GPUI display matching `monitor` for fallback/Wayland/test work-area calculation.
pub fn resolve_quake_display(
    window: &Window,
    monitor: &QuakeMonitor,
    cx: &App,
) -> Option<Rc<dyn PlatformDisplay>> {
    match monitor.sanitized() {
        QuakeMonitor::Primary => cx.primary_display().or_else(|| window.display(cx)),
        QuakeMonitor::Index(idx) => cx
            .displays()
            .into_iter()
            .nth(idx)
            .or_else(|| cx.primary_display())
            .or_else(|| window.display(cx)),
        QuakeMonitor::Active | QuakeMonitor::Named(_) => {
            window.display(cx).or_else(|| cx.primary_display())
        }
    }
}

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
        macos_native::is_app_inactive(window)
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
fn active_pawsh_hwnd() -> Option<isize> {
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

// =================================================================================================
// Windows Native Quake & Window Mode Helpers (ALWAYS deferred off GPUI's `AppCell` borrow!)
// =================================================================================================

#[cfg(target_os = "windows")]
mod win32_native {
    use super::{compute_physical_quake_rect, f64_to_i32};
    use pawsh_config::{QuakeMonitor, QuakeSettings, WindowBoundsState};
    use pawsh_ui::window_chrome::{MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH};
    use std::ffi::c_void;

    pub const HWND_TOPMOST: isize = -1;
    pub const HWND_NOTOPMOST: isize = -2;
    pub const SWP_NOSIZE: u32 = 0x0001;
    pub const SWP_NOMOVE: u32 = 0x0002;
    pub const SWP_NOACTIVATE: u32 = 0x0010;
    pub const SWP_FRAMECHANGED: u32 = 0x0020;
    pub const SWP_NOSENDCHANGING: u32 = 0x0400;

    const SW_HIDE: i32 = 0;
    const SW_MAXIMIZE: i32 = 3;
    const SW_SHOW: i32 = 5;
    const SW_MINIMIZE: i32 = 6;
    const SW_RESTORE: i32 = 9;
    const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const MDT_EFFECTIVE_DPI: i32 = 0;
    const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
    const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;

    /// Last measured `(dpi, pad_left, pad_top, pad_right, pad_bottom)` DWM invisible border
    /// margins so re-showing a hidden Quake visor positions pixel-perfectly BEFORE becoming
    /// visible (eliminating double-move / frame-invalidation flicker).
    static LAST_DWM_MARGINS: parking_lot::Mutex<Option<(u32, (i32, i32, i32, i32))>> =
        parking_lot::Mutex::new(None);

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct PointW {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RectW {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MonitorInfoExW {
        cb_size: u32,
        rc_monitor: RectW,
        rc_work: RectW,
        dw_flags: u32,
        sz_device: [u16; 32],
    }

    impl Default for MonitorInfoExW {
        fn default() -> Self {
            Self {
                cb_size: u32::try_from(size_of::<Self>()).unwrap_or(u32::MAX),
                rc_monitor: RectW::default(),
                rc_work: RectW::default(),
                dw_flags: 0,
                sz_device: [0; 32],
            }
        }
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn IsWindow(hwnd: isize) -> i32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn IsZoomed(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        pub fn SetWindowPos(
            hwnd: isize,
            hwnd_insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
        fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
        fn BringWindowToTop(hwnd: isize) -> i32;
        fn GetForegroundWindow() -> isize;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn SetActiveWindow(hwnd: isize) -> isize;
        fn SetFocus(hwnd: isize) -> isize;
        fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
        fn AttachThreadInput(id_attach: u32, id_attach_to: u32, f_attach: i32) -> i32;
        fn GetCursorPos(lp_point: *mut PointW) -> i32;
        fn MonitorFromPoint(pt: PointW, dw_flags: u32) -> isize;
        fn MonitorFromWindow(hwnd: isize, dw_flags: u32) -> isize;
        #[allow(
            clashing_extern_declarations,
            reason = "Win32 GetMonitorInfoW polymorphically accepts MONITORINFOEXW via cbSize while window_drag uses MONITORINFO"
        )]
        fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MonitorInfoExW) -> i32;
        fn EnumDisplayMonitors(
            hdc: isize,
            lprc_clip: *const RectW,
            lpfn_enum: unsafe extern "system" fn(isize, isize, *mut RectW, isize) -> i32,
            dw_data: isize,
        ) -> i32;
        fn GetWindowRect(hwnd: isize, lp_rect: *mut RectW) -> i32;
        fn GetDpiForWindow(hwnd: isize) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    #[link(name = "shcore")]
    unsafe extern "system" {
        fn GetDpiForMonitor(
            h_monitor: isize,
            dpi_type: i32,
            dpi_x: *mut u32,
            dpi_y: *mut u32,
        ) -> i32;
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *mut c_void,
            cb_attribute: u32,
        ) -> i32;
        fn DwmSetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    /// Suppresses or restores DWM's show/hide transition animations on `hwnd` so Quake visor
    /// toggles never flash a fading unfocused Acrylic ghost frame.
    fn set_dwm_transitions_disabled(hwnd: isize, disabled: bool) {
        let value: i32 = i32::from(disabled);
        let size = u32::try_from(size_of::<i32>()).unwrap_or(4);
        // SAFETY: `value` is a stack-local Win32 `BOOL` matching `DWMWA_TRANSITIONS_FORCEDISABLED`.
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&raw const value).cast::<c_void>(),
                size,
            );
        }
    }

    unsafe extern "system" fn enum_monitors_proc(
        hmon: isize,
        _hdc: isize,
        _rect: *mut RectW,
        lparam: isize,
    ) -> i32 {
        if lparam != 0 && hmon != 0 {
            // SAFETY: `lparam` points to the stack-local `Vec<isize>` inside `enumerate_monitors`.
            let list = unsafe { &mut *(lparam as *mut Vec<isize>) };
            list.push(hmon);
        }
        1
    }

    fn enumerate_monitors() -> Vec<isize> {
        let mut monitors = Vec::new();
        // SAFETY: Passes stack-local `Vec<isize>` exclusively for the synchronous enumeration callback.
        unsafe {
            let _ = EnumDisplayMonitors(
                0,
                std::ptr::null(),
                enum_monitors_proc,
                (&raw mut monitors) as isize,
            );
        }
        monitors
    }

    fn monitor_info(hmon: isize) -> Option<MonitorInfoExW> {
        if hmon == 0 {
            return None;
        }
        let mut info = MonitorInfoExW::default();
        // SAFETY: `info.cb_size` equals `size_of::<MonitorInfoExW>()`.
        let ok = unsafe { GetMonitorInfoW(hmon, &raw mut info) };
        (ok != 0).then_some(info)
    }

    fn monitor_scale(hmon: isize, fallback_hwnd: isize) -> f32 {
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        // SAFETY: Stack-local DPI out-parameters for `hmon`.
        let hr =
            unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) };
        if hr == 0 && dpi_x > 0 {
            return dpi_x as f32 / 96.0;
        }
        // SAFETY: `fallback_hwnd` is a valid window handle.
        let win_dpi = unsafe { GetDpiForWindow(fallback_hwnd) };
        if win_dpi > 0 {
            win_dpi as f32 / 96.0
        } else {
            1.0
        }
    }

    fn resolve_target_monitor(
        hwnd: isize,
        monitor: &QuakeMonitor,
    ) -> Option<(isize, MonitorInfoExW)> {
        let pick_primary = || {
            // SAFETY: `MONITOR_DEFAULTTOPRIMARY` resolves the primary display cleanly.
            let hmon = unsafe { MonitorFromPoint(PointW::default(), MONITOR_DEFAULTTOPRIMARY) };
            monitor_info(hmon).map(|info| (hmon, info))
        };
        let pick_window_or_primary = || {
            // SAFETY: `MONITOR_DEFAULTTONEAREST` resolves the monitor containing `hwnd`.
            let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            monitor_info(hmon)
                .map(|info| (hmon, info))
                .or_else(pick_primary)
        };

        match monitor.sanitized() {
            QuakeMonitor::Active => {
                let mut pt = PointW::default();
                // SAFETY: Stack-local cursor coordinate out-parameter.
                if unsafe { GetCursorPos(&raw mut pt) } != 0 {
                    // SAFETY: Resolves the monitor currently containing the pointer.
                    let hmon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
                    if let Some(info) = monitor_info(hmon) {
                        return Some((hmon, info));
                    }
                }
                pick_window_or_primary()
            }
            QuakeMonitor::Primary => pick_primary().or_else(pick_window_or_primary),
            QuakeMonitor::Index(idx) => {
                let mons = enumerate_monitors();
                if let Some(&hmon) = mons.get(idx)
                    && let Some(info) = monitor_info(hmon)
                {
                    return Some((hmon, info));
                }
                pick_primary().or_else(pick_window_or_primary)
            }
            QuakeMonitor::Named(target_name) => {
                for hmon in enumerate_monitors() {
                    if let Some(info) = monitor_info(hmon) {
                        let end = info
                            .sz_device
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(info.sz_device.len());
                        let dev_name = String::from_utf16_lossy(&info.sz_device[..end]);
                        let stripped = dev_name.trim_start_matches(r"\\.\");
                        if dev_name.eq_ignore_ascii_case(&target_name)
                            || stripped.eq_ignore_ascii_case(&target_name)
                        {
                            return Some((hmon, info));
                        }
                    }
                }
                pick_primary().or_else(pick_window_or_primary)
            }
        }
    }

    /// Computes `(left, top, right, bottom)` invisible DWM border padding around `hwnd`, clamped
    /// safely to `0..=32` physical pixels so the visible visor sits flush against screen edges.
    fn invisible_border_margins(hwnd: isize) -> (i32, i32, i32, i32) {
        let mut wr = RectW::default();
        let mut ef = RectW::default();
        let rect_size = u32::try_from(size_of::<RectW>()).unwrap_or(16);
        // SAFETY: `wr` and `ef` are stack-local `RECT` structs matching `rect_size`.
        let got_wr = unsafe { GetWindowRect(hwnd, &raw mut wr) } != 0;
        // SAFETY: `ef` is a valid stack-local `RECT` out-parameter.
        let dwm_hr = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut ef).cast::<c_void>(),
                rect_size,
            )
        };
        if !got_wr || dwm_hr != 0 || ef.right <= ef.left || ef.bottom <= ef.top {
            return (0, 0, 0, 0);
        }
        let pad_l = (ef.left - wr.left).clamp(0, 32);
        let pad_t = (ef.top - wr.top).clamp(0, 32);
        let pad_r = (wr.right - ef.right).clamp(0, 32);
        let pad_b = (wr.bottom - ef.bottom).clamp(0, 32);
        (pad_l, pad_t, pad_r, pad_b)
    }

    /// Brings `hwnd` reliably to the foreground even when summoned from a background global
    /// hotkey while another process owns OS foreground focus (without synthesizing Alt keys).
    fn force_foreground(hwnd: isize) {
        // SAFETY: Standard Win32 foreground activation against a validated live `hwnd`.
        unsafe {
            if IsIconic(hwnd) != 0 {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else if IsWindowVisible(hwnd) == 0 {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = BringWindowToTop(hwnd);
            let fg = GetForegroundWindow();
            if fg == hwnd {
                let _ = SetActiveWindow(hwnd);
                let _ = SetFocus(hwnd);
                return;
            }
            // Prefer direct `SetForegroundWindow` first — succeeds immediately when
            // `AllowSetForegroundWindow` was granted by `WM_HOTKEY` or IPC launcher.
            if SetForegroundWindow(hwnd) != 0 {
                let _ = SetActiveWindow(hwnd);
                let _ = SetFocus(hwnd);
                return;
            }
            let fg_tid = if fg != 0 {
                GetWindowThreadProcessId(fg, std::ptr::null_mut())
            } else {
                0
            };
            let cur_tid = GetCurrentThreadId();
            let attached =
                fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetActiveWindow(hwnd);
            let _ = SetFocus(hwnd);
            if attached {
                let _ = AttachThreadInput(cur_tid, fg_tid, 0);
            }
        }
    }

    pub fn apply_quake_deferred(
        hwnd: isize,
        cfg: &QuakeSettings,
        visible: bool,
        can_hide_completely: bool,
    ) {
        // SAFETY: Checks that `hwnd` is still alive before issuing any Win32 mutation.
        if unsafe { IsWindow(hwnd) } == 0 {
            return;
        }

        // Disable DWM zoom/fade transitions while in Quake mode so hide & show are crisp and
        // never flash an unfocused Acrylic ghost frame.
        set_dwm_transitions_disabled(hwnd, true);

        if !visible {
            // Snapshot exact margins while still visible so the next summon positions accurately
            // before revealing a single pixel.
            // SAFETY: Queries visibility and DPI of validated `hwnd`.
            if unsafe { IsWindowVisible(hwnd) } != 0 {
                // SAFETY: Queries current DPI of validated `hwnd`.
                let dpi = unsafe { GetDpiForWindow(hwnd) };
                let margins = invisible_border_margins(hwnd);
                *LAST_DWM_MARGINS.lock() = Some((dpi, margins));
            }
            let cmd = if can_hide_completely {
                SW_HIDE
            } else {
                SW_MINIMIZE
            };
            // SAFETY: Runs on the foreground executor outside GPUI's `App` borrow.
            unsafe {
                let _ = ShowWindow(hwnd, cmd);
            }
            return;
        }

        // Exit maximized/minimized state cleanly before positioning the visor.
        // SAFETY: Runs outside GPUI's `App` borrow on the UI thread.
        unsafe {
            if IsZoomed(hwnd) != 0 || IsIconic(hwnd) != 0 {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
        }

        let Some((hmon, info)) = resolve_target_monitor(hwnd, &cfg.monitor) else {
            force_foreground(hwnd);
            return;
        };
        let scale = monitor_scale(hmon, hwnd);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "monitor scale is positive finite and bounded around 1.0..=5.0"
        )]
        let target_dpi = (scale * 96.0).round().clamp(96.0, 960.0) as u32;
        let (tx, ty, tw, th) = compute_physical_quake_rect(
            info.rc_work.left,
            info.rc_work.top,
            info.rc_work.right,
            info.rc_work.bottom,
            cfg,
            scale,
        );

        // SAFETY: Queries visibility of validated `hwnd`.
        let was_visible = unsafe { IsWindowVisible(hwnd) } != 0;
        let initial_margins = if was_visible {
            let m = invisible_border_margins(hwnd);
            // SAFETY: Queries current DPI of validated `hwnd`.
            let cur_dpi = unsafe { GetDpiForWindow(hwnd) };
            *LAST_DWM_MARGINS.lock() = Some((cur_dpi, m));
            m
        } else {
            LAST_DWM_MARGINS
                .lock()
                .and_then(|(dpi, m)| (dpi == target_dpi).then_some(m))
                .unwrap_or((0, 0, 0, 0))
        };

        let position_quietly = |(pl, pt, pr, pb): (i32, i32, i32, i32)| {
            let x = tx.saturating_sub(pl);
            let y = ty.saturating_sub(pt);
            let w = tw.saturating_add(pl).saturating_add(pr).max(1);
            let h = th.saturating_add(pt).saturating_add(pb).max(1);
            // SAFETY: Runs deferred on GPUI's foreground executor (no active `App` RefCell borrow).
            // Positioning WITHOUT `SWP_SHOWWINDOW` or `SWP_FRAMECHANGED` avoids non-client DWM
            // surface invalidation flicker and allows `ShowWindow(SW_SHOW)` below to emit
            // `WM_SHOWWINDOW(TRUE)` cleanly so GPUI draws synchronously on reveal.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                );
            }
        };

        // 1. Place the window at its target Quake coordinates before revealing it.
        position_quietly(initial_margins);

        // 2. Reveal via `ShowWindow(SW_SHOW)` when transitioning from hidden so GPUI receives
        //    `WM_SHOWWINDOW(TRUE)` and renders the first visible frame immediately.
        if !was_visible {
            // SAFETY: Runs outside GPUI's `App` borrow on validated `hwnd`.
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
        }

        // 3. Measure post-show DWM invisible border margins & DPI; only re-adjust if they
        //    actually differed (e.g. first-ever summon or crossing onto a different-DPI monitor).
        // SAFETY: Queries post-show DPI of validated `hwnd`.
        let new_dpi = unsafe { GetDpiForWindow(hwnd) };
        let refined_margins = invisible_border_margins(hwnd);
        *LAST_DWM_MARGINS.lock() = Some((new_dpi, refined_margins));
        if new_dpi != target_dpi || refined_margins != initial_margins {
            position_quietly(refined_margins);
        }

        force_foreground(hwnd);
    }

    pub fn restore_normal_deferred(
        hwnd: isize,
        saved_bounds: Option<&WindowBoundsState>,
        always_on_top: bool,
    ) {
        // SAFETY: Verifies `hwnd` is still alive before issuing any Win32 mutation.
        if unsafe { IsWindow(hwnd) } == 0 {
            return;
        }

        // Restore standard Windows DWM show/hide/minimize animations upon exiting Quake mode.
        set_dwm_transitions_disabled(hwnd, false);

        let insert_after = if always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };

        // SAFETY: Queries visibility of validated `hwnd`.
        let was_visible = unsafe { IsWindowVisible(hwnd) } != 0;
        // SAFETY: Ensure window is restored before moving back to normal bounds.
        unsafe {
            if IsZoomed(hwnd) != 0 || IsIconic(hwnd) != 0 {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
        }

        let Some((hmon, info)) = resolve_target_monitor(hwnd, &QuakeMonitor::Primary) else {
            // SAFETY: Reset Z-order and show even if monitor lookup fails.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    insert_after,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                if !was_visible {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                }
            }
            force_foreground(hwnd);
            return;
        };

        let scale = f64::from(monitor_scale(hmon, hwnd));
        let work_w = (info.rc_work.right - info.rc_work.left).max(1);
        let work_h = (info.rc_work.bottom - info.rc_work.top).max(1);
        let (x, y, w, h, restore_maximized) = if let Some(b) = saved_bounds {
            let bw = f64_to_i32((f64::from(b.width.max(MIN_WINDOW_WIDTH)) * scale).round())
                .clamp(320, work_w);
            let bh = f64_to_i32((f64::from(b.height.max(MIN_WINDOW_HEIGHT)) * scale).round())
                .clamp(240, work_h);
            let max_x = info.rc_work.right.saturating_sub(bw).max(info.rc_work.left);
            let max_y = info.rc_work.bottom.saturating_sub(bh).max(info.rc_work.top);
            let bx = f64_to_i32((f64::from(b.x) * scale).round()).clamp(info.rc_work.left, max_x);
            let by = f64_to_i32((f64::from(b.y) * scale).round()).clamp(info.rc_work.top, max_y);
            (bx, by, bw, bh, b.maximized)
        } else {
            let bw = f64_to_i32((1240.0 * scale).round()).clamp(320, work_w);
            let bh = f64_to_i32((780.0 * scale).round()).clamp(240, work_h);
            let bx = info.rc_work.left + (work_w - bw) / 2;
            let by = info.rc_work.top + (work_h - bh) / 2;
            (bx, by, bw, bh, false)
        };

        // SAFETY: Deferred call outside GPUI's `App` borrow restores normal bounds & Z-order.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                insert_after,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            if !was_visible {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            if restore_maximized {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            }
        }
        force_foreground(hwnd);
    }
}

// =================================================================================================
// macOS AppKit Native Quake & Window Mode Helpers (ABI-safe on both aarch64 & x86_64)
// =================================================================================================

#[cfg(target_os = "macos")]
mod macos_native {
    use super::{
        MACOS_COLLECTION_BEHAVIOR_UNSET, MACOS_FLOATING_WINDOW_LEVEL, QUAKE_MIN_LOGICAL_HEIGHT,
        QUAKE_MIN_LOGICAL_WIDTH, compute_macos_quake_nsrect, macos_window_level,
    };
    use gpui_kit::Window;
    use pawsh_config::{QuakeMonitor, QuakeSettings, WindowBoundsState};
    use pawsh_ui::window_chrome::{MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type ObjcId = *mut c_void;
    type ObjcClass = *mut c_void;
    type ObjcSel = *mut c_void;

    const NS_COLLECTION_CAN_JOIN_ALL_SPACES: usize = 1 << 0;
    const NS_COLLECTION_MOVE_TO_ACTIVE_SPACE: usize = 1 << 1;
    const NS_COLLECTION_FULL_SCREEN_AUXILIARY: usize = 1 << 8;
    const NS_WINDOW_STYLE_FULL_SCREEN: usize = 1 << 14;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NSPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NSSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NSRect {
        origin: NSPoint,
        size: NSSize,
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> ObjcClass;
        fn sel_registerName(name: *const c_char) -> ObjcSel;
        fn objc_msgSend();
        #[cfg(target_arch = "x86_64")]
        fn objc_msgSend_stret();
    }

    /// Calls a zero-argument Objective-C method returning `NSRect` using the exact Apple ABI
    /// (`objc_msgSend_stret` on x86_64, `objc_msgSend` on aarch64).
    unsafe fn msg_send_rect(obj: ObjcId, sel: ObjcSel) -> NSRect {
        #[cfg(target_arch = "x86_64")]
        {
            let raw: unsafe extern "C" fn() = objc_msgSend_stret;
            // SAFETY: On x86_64, 32-byte `NSRect` returns use the hidden sret pointer ABI.
            let func = unsafe {
                std::mem::transmute::<
                    unsafe extern "C" fn(),
                    unsafe extern "C" fn(*mut NSRect, ObjcId, ObjcSel),
                >(raw)
            };
            let mut out = NSRect::default();
            // SAFETY: `obj` and `sel` are valid Objective-C receiver/selector on main thread.
            unsafe { func(&raw mut out, obj, sel) };
            out
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            let raw: unsafe extern "C" fn() = objc_msgSend;
            // SAFETY: On aarch64, `NSRect` is a 4-double HFA returned directly in floating registers.
            let func = unsafe {
                std::mem::transmute::<
                    unsafe extern "C" fn(),
                    unsafe extern "C" fn(ObjcId, ObjcSel) -> NSRect,
                >(raw)
            };
            // SAFETY: `obj` and `sel` are valid Objective-C receiver/selector on main thread.
            unsafe { func(obj, sel) }
        }
    }

    unsafe fn msg_send_id(obj: ObjcId, sel: ObjcSel) -> ObjcId {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL) -> id`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId,
            >(raw)
        };
        // SAFETY: Caller supplies live `obj` and registered `sel`.
        unsafe { func(obj, sel) }
    }

    unsafe fn msg_send_usize(obj: ObjcId, sel: ObjcSel) -> usize {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL) -> NSUInteger`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> usize,
            >(raw)
        };
        // SAFETY: Caller supplies live `obj` and registered `sel`.
        unsafe { func(obj, sel) }
    }

    unsafe fn msg_send_bool(obj: ObjcId, sel: ObjcSel) -> bool {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL) -> BOOL (i8)`.
        let func = unsafe {
            std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(ObjcId, ObjcSel) -> i8>(
                raw,
            )
        };
        // SAFETY: Caller supplies live `obj` and registered `sel`.
        unsafe { func(obj, sel) != 0 }
    }

    unsafe fn msg_send_point(obj: ObjcId, sel: ObjcSel) -> NSPoint {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: 16-byte `NSPoint` is returned in registers on both x86_64 and aarch64.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> NSPoint,
            >(raw)
        };
        // SAFETY: Caller supplies live `obj` and registered `sel`.
        unsafe { func(obj, sel) }
    }

    unsafe fn msg_send_void_id(obj: ObjcId, sel: ObjcSel, arg: ObjcId) {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL, id) -> void`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId),
            >(raw)
        };
        // SAFETY: Caller supplies live `obj` and registered `sel`.
        unsafe { func(obj, sel, arg) };
    }

    unsafe fn msg_send_void_isize(obj: ObjcId, sel: ObjcSel, arg: isize) {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL, NSInteger) -> void`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel, isize),
            >(raw)
        };
        // SAFETY: Caller supplies live `obj` and registered `sel`.
        unsafe { func(obj, sel, arg) };
    }

    unsafe fn msg_send_void_usize(obj: ObjcId, sel: ObjcSel, arg: usize) {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL, NSUInteger) -> void`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel, usize),
            >(raw)
        };
        // SAFETY: Caller supplies live `obj` and registered `sel`.
        unsafe { func(obj, sel, arg) };
    }

    unsafe fn msg_send_void_bool(obj: ObjcId, sel: ObjcSel, arg: bool) {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL, BOOL) -> void`.
        let func = unsafe {
            std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(ObjcId, ObjcSel, i8)>(
                raw,
            )
        };
        // SAFETY: Caller supplies live `obj` and registered `sel`.
        unsafe { func(obj, sel, i8::from(arg)) };
    }

    unsafe fn msg_send_void_size(obj: ObjcId, sel: ObjcSel, arg: NSSize) {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `(id, SEL, NSSize) -> void`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel, NSSize),
            >(raw)
        };
        // SAFETY: Caller supplies live `obj` and registered `sel`.
        unsafe { func(obj, sel, arg) };
    }

    unsafe fn msg_send_set_frame(obj: ObjcId, frame: NSRect, display: bool, animate: bool) {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `setFrame:display:animate:`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel, NSRect, i8, i8),
            >(raw)
        };
        // SAFETY: Registered AppKit selector on live `NSWindow`.
        unsafe {
            let sel = sel_registerName(c"setFrame:display:animate:".as_ptr());
            func(obj, sel, frame, i8::from(display), i8::from(animate));
        }
    }

    unsafe fn msg_send_id_usize(obj: ObjcId, sel: ObjcSel, idx: usize) -> ObjcId {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `objectAtIndex:`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel, usize) -> ObjcId,
            >(raw)
        };
        // SAFETY: Caller ensures `idx < count` on valid `NSArray`.
        unsafe { func(obj, sel, idx) }
    }

    pub fn resolve_ns_view_addr(window: &Window) -> Option<usize> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        Some(appkit.ns_view.as_ptr() as usize)
    }

    unsafe fn ns_window_from_view_addr(ns_view_addr: usize) -> ObjcId {
        if ns_view_addr == 0 {
            return std::ptr::null_mut();
        }
        let ns_view = ns_view_addr as ObjcId;
        // SAFETY: `ns_view` is a live `NSView*` on the AppKit main thread.
        unsafe {
            let win_sel = sel_registerName(c"window".as_ptr());
            msg_send_id(ns_view, win_sel)
        }
    }

    pub fn is_window_hidden_or_minimized(window: &Window) -> bool {
        let Some(addr) = resolve_ns_view_addr(window) else {
            return false;
        };
        // SAFETY: Runs on the AppKit main thread while `window` is borrowed.
        unsafe {
            let ns_window = ns_window_from_view_addr(addr);
            if ns_window.is_null() {
                return false;
            }
            let visible = msg_send_bool(ns_window, sel_registerName(c"isVisible".as_ptr()));
            let mini = msg_send_bool(ns_window, sel_registerName(c"isMiniaturized".as_ptr()));
            !visible || mini
        }
    }

    /// Returns `true` when focus genuinely moved to another macOS application (`![NSApp isActive]`)
    /// rather than to a Pawsh-owned sheet, panel, popover, or IME candidate window.
    pub fn is_app_inactive(window: &Window) -> bool {
        if resolve_ns_view_addr(window).is_none() {
            return true;
        }
        // SAFETY: Queries `[NSApplication sharedApplication].isActive` on AppKit main thread.
        unsafe {
            let app_cls = objc_getClass(c"NSApplication".as_ptr());
            if app_cls.is_null() {
                return true;
            }
            let shared_app = msg_send_id(app_cls, sel_registerName(c"sharedApplication".as_ptr()));
            if shared_app.is_null() {
                return true;
            }
            !msg_send_bool(shared_app, sel_registerName(c"isActive".as_ptr()))
        }
    }

    pub fn set_window_level_deferred(ns_view_addr: usize, enabled: bool) {
        // SAFETY: Runs deferred on the AppKit main thread; `alive` was checked by caller.
        unsafe {
            let ns_window = ns_window_from_view_addr(ns_view_addr);
            if ns_window.is_null() {
                return;
            }
            let level = macos_window_level(enabled);
            msg_send_void_isize(ns_window, sel_registerName(c"setLevel:".as_ptr()), level);
        }
    }

    unsafe fn msg_send_bool_sel(obj: ObjcId, sel: ObjcSel, arg: ObjcSel) -> bool {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` signature for `respondsToSelector:`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel, ObjcSel) -> i8,
            >(raw)
        };
        // SAFETY: Caller supplies live `obj` and registered selectors.
        unsafe { func(obj, sel, arg) != 0 }
    }

    unsafe fn screen_localized_name(screen: ObjcId) -> Option<String> {
        // SAFETY: Checks `respondsToSelector:` before calling macOS 10.15+ `localizedName`.
        unsafe {
            let sel = sel_registerName(c"localizedName".as_ptr());
            if !msg_send_bool_sel(
                screen,
                sel_registerName(c"respondsToSelector:".as_ptr()),
                sel,
            ) {
                return None;
            }
            let name_obj = msg_send_id(screen, sel);
            if name_obj.is_null() {
                return None;
            }
            let raw: unsafe extern "C" fn() = objc_msgSend;
            let utf8_fn = std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> *const c_char,
            >(raw);
            let cstr = utf8_fn(name_obj, sel_registerName(c"UTF8String".as_ptr()));
            if cstr.is_null() {
                return None;
            }
            Some(CStr::from_ptr(cstr).to_string_lossy().into_owned())
        }
    }

    unsafe fn resolve_target_screen(ns_window: ObjcId, monitor: &QuakeMonitor) -> ObjcId {
        // SAFETY: Queries `[NSScreen screens]` / `[NSEvent mouseLocation]` on AppKit main thread.
        unsafe {
            let screen_cls = objc_getClass(c"NSScreen".as_ptr());
            if screen_cls.is_null() {
                return std::ptr::null_mut();
            }
            let screens = msg_send_id(screen_cls, sel_registerName(c"screens".as_ptr()));
            let count = if screens.is_null() {
                0
            } else {
                msg_send_usize(screens, sel_registerName(c"count".as_ptr()))
            };
            let obj_at_idx = sel_registerName(c"objectAtIndex:".as_ptr());
            let primary = if count > 0 {
                msg_send_id_usize(screens, obj_at_idx, 0)
            } else {
                msg_send_id(screen_cls, sel_registerName(c"mainScreen".as_ptr()))
            };
            let fallback = || {
                // SAFETY: `ns_window` is a validated live `NSWindow` on the AppKit main thread.
                let win_screen =
                    unsafe { msg_send_id(ns_window, sel_registerName(c"screen".as_ptr())) };
                if !win_screen.is_null() {
                    win_screen
                } else {
                    primary
                }
            };

            match monitor.sanitized() {
                QuakeMonitor::Primary => primary,
                QuakeMonitor::Index(idx) => {
                    if idx < count {
                        msg_send_id_usize(screens, obj_at_idx, idx)
                    } else {
                        primary
                    }
                }
                QuakeMonitor::Active => {
                    let event_cls = objc_getClass(c"NSEvent".as_ptr());
                    if !event_cls.is_null() && count > 0 {
                        let mouse =
                            msg_send_point(event_cls, sel_registerName(c"mouseLocation".as_ptr()));
                        let frame_sel = sel_registerName(c"frame".as_ptr());
                        for i in 0..count {
                            let scr = msg_send_id_usize(screens, obj_at_idx, i);
                            if scr.is_null() {
                                continue;
                            }
                            let f = msg_send_rect(scr, frame_sel);
                            if mouse.x >= f.origin.x
                                && mouse.x < f.origin.x + f.size.width
                                && mouse.y >= f.origin.y
                                && mouse.y < f.origin.y + f.size.height
                            {
                                return scr;
                            }
                        }
                    }
                    fallback()
                }
                QuakeMonitor::Named(target) => {
                    for i in 0..count {
                        let scr = msg_send_id_usize(screens, obj_at_idx, i);
                        if !scr.is_null()
                            && screen_localized_name(scr)
                                .is_some_and(|n| n.eq_ignore_ascii_case(&target))
                        {
                            return scr;
                        }
                    }
                    primary
                }
            }
        }
    }

    pub fn apply_quake_deferred(
        ns_view_addr: usize,
        cfg: &QuakeSettings,
        visible: bool,
        saved_behavior: Option<&Arc<AtomicUsize>>,
    ) {
        // SAFETY: Runs deferred on GPUI's foreground executor (AppKit main thread, no `App` borrow).
        unsafe {
            let ns_window = ns_window_from_view_addr(ns_view_addr);
            if ns_window.is_null() {
                return;
            }

            if !visible {
                msg_send_void_id(
                    ns_window,
                    sel_registerName(c"orderOut:".as_ptr()),
                    std::ptr::null_mut(),
                );
                // If no other Pawsh windows remain visible, hide the app so macOS immediately
                // returns keyboard focus to whichever application was active underneath.
                let app_cls = objc_getClass(c"NSApplication".as_ptr());
                if !app_cls.is_null() {
                    let shared_app =
                        msg_send_id(app_cls, sel_registerName(c"sharedApplication".as_ptr()));
                    if !shared_app.is_null() {
                        let windows =
                            msg_send_id(shared_app, sel_registerName(c"windows".as_ptr()));
                        let count = if windows.is_null() {
                            0
                        } else {
                            msg_send_usize(windows, sel_registerName(c"count".as_ptr()))
                        };
                        let obj_at_idx = sel_registerName(c"objectAtIndex:".as_ptr());
                        let is_vis_sel = sel_registerName(c"isVisible".as_ptr());
                        let mut any_other_visible = false;
                        for i in 0..count {
                            let w = msg_send_id_usize(windows, obj_at_idx, i);
                            if !w.is_null() && w != ns_window && msg_send_bool(w, is_vis_sel) {
                                any_other_visible = true;
                                break;
                            }
                        }
                        if !any_other_visible {
                            msg_send_void_id(
                                shared_app,
                                sel_registerName(c"hide:".as_ptr()),
                                std::ptr::null_mut(),
                            );
                        }
                    }
                }
                return;
            }

            // Avoid mutating frame/style if user placed window in native macOS fullscreen Space.
            let style_mask = msg_send_usize(ns_window, sel_registerName(c"styleMask".as_ptr()));
            if (style_mask & NS_WINDOW_STYLE_FULL_SCREEN) != 0 {
                msg_send_void_id(
                    ns_window,
                    sel_registerName(c"makeKeyAndOrderFront:".as_ptr()),
                    std::ptr::null_mut(),
                );
                return;
            }

            let cur_behavior =
                msg_send_usize(ns_window, sel_registerName(c"collectionBehavior".as_ptr()));
            if let Some(slot) = saved_behavior {
                let _ = slot.compare_exchange(
                    MACOS_COLLECTION_BEHAVIOR_UNSET,
                    cur_behavior,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
            // `CanJoinAllSpaces` and `MoveToActiveSpace` are mutually exclusive in AppKit.
            let quake_behavior = (cur_behavior & !NS_COLLECTION_CAN_JOIN_ALL_SPACES)
                | NS_COLLECTION_MOVE_TO_ACTIVE_SPACE
                | NS_COLLECTION_FULL_SCREEN_AUXILIARY;
            msg_send_void_usize(
                ns_window,
                sel_registerName(c"setCollectionBehavior:".as_ptr()),
                quake_behavior,
            );
            msg_send_void_isize(
                ns_window,
                sel_registerName(c"setLevel:".as_ptr()),
                MACOS_FLOATING_WINDOW_LEVEL,
            );
            msg_send_void_size(
                ns_window,
                sel_registerName(c"setContentMinSize:".as_ptr()),
                NSSize {
                    width: f64::from(QUAKE_MIN_LOGICAL_WIDTH),
                    height: f64::from(QUAKE_MIN_LOGICAL_HEIGHT),
                },
            );

            if msg_send_bool(ns_window, sel_registerName(c"isMiniaturized".as_ptr())) {
                msg_send_void_id(
                    ns_window,
                    sel_registerName(c"deminiaturize:".as_ptr()),
                    std::ptr::null_mut(),
                );
            }

            let screen = resolve_target_screen(ns_window, &cfg.monitor);
            if !screen.is_null() {
                let vf = msg_send_rect(screen, sel_registerName(c"visibleFrame".as_ptr()));
                let (x, y, w, h) = compute_macos_quake_nsrect(
                    vf.origin.x,
                    vf.origin.y,
                    vf.size.width,
                    vf.size.height,
                    cfg,
                );
                msg_send_set_frame(
                    ns_window,
                    NSRect {
                        origin: NSPoint { x, y },
                        size: NSSize {
                            width: w,
                            height: h,
                        },
                    },
                    true,
                    false,
                );
            }

            let was_visible = msg_send_bool(ns_window, sel_registerName(c"isVisible".as_ptr()));
            if !was_visible {
                let ns_view = ns_view_addr as ObjcId;
                msg_send_void_bool(
                    ns_view,
                    sel_registerName(c"setNeedsDisplay:".as_ptr()),
                    true,
                );
            }
            let app_cls = objc_getClass(c"NSApplication".as_ptr());
            if !app_cls.is_null() {
                let shared_app =
                    msg_send_id(app_cls, sel_registerName(c"sharedApplication".as_ptr()));
                if !shared_app.is_null() {
                    msg_send_void_bool(
                        shared_app,
                        sel_registerName(c"activateIgnoringOtherApps:".as_ptr()),
                        true,
                    );
                }
            }
            msg_send_void_id(
                ns_window,
                sel_registerName(c"makeKeyAndOrderFront:".as_ptr()),
                std::ptr::null_mut(),
            );
        }
    }

    pub fn restore_normal_deferred(
        ns_view_addr: usize,
        saved_bounds: Option<&WindowBoundsState>,
        saved_behavior: Option<&Arc<AtomicUsize>>,
        always_on_top: bool,
    ) {
        // SAFETY: Runs deferred on GPUI's foreground executor (AppKit main thread, no `App` borrow).
        unsafe {
            let ns_window = ns_window_from_view_addr(ns_view_addr);
            if ns_window.is_null() {
                return;
            }

            if let Some(slot) = saved_behavior {
                let orig = slot.swap(MACOS_COLLECTION_BEHAVIOR_UNSET, Ordering::AcqRel);
                if orig != MACOS_COLLECTION_BEHAVIOR_UNSET {
                    msg_send_void_usize(
                        ns_window,
                        sel_registerName(c"setCollectionBehavior:".as_ptr()),
                        orig,
                    );
                }
            }
            msg_send_void_isize(
                ns_window,
                sel_registerName(c"setLevel:".as_ptr()),
                macos_window_level(always_on_top),
            );
            msg_send_void_size(
                ns_window,
                sel_registerName(c"setContentMinSize:".as_ptr()),
                NSSize {
                    width: f64::from(MIN_WINDOW_WIDTH),
                    height: f64::from(MIN_WINDOW_HEIGHT),
                },
            );

            let screen = resolve_target_screen(ns_window, &QuakeMonitor::Primary);
            if !screen.is_null() {
                let sf = msg_send_rect(screen, sel_registerName(c"frame".as_ptr()));
                let vf = msg_send_rect(screen, sel_registerName(c"visibleFrame".as_ptr()));
                let frame = if let Some(b) = saved_bounds {
                    let w = f64::from(b.width.max(MIN_WINDOW_WIDTH)).min(vf.size.width);
                    let h = f64::from(b.height.max(MIN_WINDOW_HEIGHT)).min(vf.size.height);
                    // Convert GPUI top-left display-relative origin back to AppKit bottom-left.
                    let raw_x = sf.origin.x + f64::from(b.x);
                    let raw_y = sf.origin.y + sf.size.height - f64::from(b.y) - h;
                    let x = raw_x.clamp(
                        vf.origin.x,
                        (vf.origin.x + vf.size.width - w).max(vf.origin.x),
                    );
                    let y = raw_y.clamp(
                        vf.origin.y,
                        (vf.origin.y + vf.size.height - h).max(vf.origin.y),
                    );
                    NSRect {
                        origin: NSPoint { x, y },
                        size: NSSize {
                            width: w,
                            height: h,
                        },
                    }
                } else {
                    let w = 1240.0_f64.min(vf.size.width);
                    let h = 780.0_f64.min(vf.size.height);
                    NSRect {
                        origin: NSPoint {
                            x: vf.origin.x + (vf.size.width - w) * 0.5,
                            y: vf.origin.y + (vf.size.height - h) * 0.5,
                        },
                        size: NSSize {
                            width: w,
                            height: h,
                        },
                    }
                };
                msg_send_set_frame(ns_window, frame, true, false);
            }

            msg_send_void_id(
                ns_window,
                sel_registerName(c"makeKeyAndOrderFront:".as_ptr()),
                std::ptr::null_mut(),
            );
        }
    }
}

// =================================================================================================
// Linux X11 Runtime-Loaded `libxcb.so.1` EWMH & Geometry Helpers (Zero Link Dependency)
// =================================================================================================

#[cfg(all(unix, not(target_os = "macos")))]
mod x11_native {
    use super::f64_to_i32;
    use gpui_kit::{Bounds, Pixels, Window};
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use std::ffi::{c_char, c_int, c_void};
    use std::sync::OnceLock;

    const RTLD_LAZY: c_int = 1;
    const XCB_CONFIG_WINDOW_X: u16 = 1 << 0;
    const XCB_CONFIG_WINDOW_Y: u16 = 1 << 1;
    const XCB_CONFIG_WINDOW_WIDTH: u16 = 1 << 2;
    const XCB_CONFIG_WINDOW_HEIGHT: u16 = 1 << 3;
    const XCB_CLIENT_MESSAGE: u8 = 33;
    const XCB_EVENT_MASK_SUBSTRUCTURE_NOTIFY: u32 = 1 << 19;
    const XCB_EVENT_MASK_SUBSTRUCTURE_REDIRECT: u32 = 1 << 20;
    const NET_WM_STATE_REMOVE: u32 = 0;
    const NET_WM_STATE_ADD: u32 = 1;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XcbCookie {
        sequence: u32,
    }

    #[repr(C)]
    struct XcbInternAtomReply {
        _response_type: u8,
        _pad0: u8,
        _sequence: u16,
        _length: u32,
        atom: u32,
    }

    #[repr(C)]
    struct XcbGetGeometryReply {
        _response_type: u8,
        _depth: u8,
        _sequence: u16,
        _length: u32,
        root: u32,
        _x: i16,
        _y: i16,
        _width: u16,
        _height: u16,
        _border_width: u16,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XcbClientMessageEvent {
        response_type: u8,
        format: u8,
        sequence: u16,
        window: u32,
        type_: u32,
        data: [u32; 5],
    }

    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    unsafe extern "C" {
        fn free(ptr: *mut c_void);
    }

    struct XcbLib {
        intern_atom: unsafe extern "C" fn(*mut c_void, u8, u16, *const c_char) -> XcbCookie,
        intern_atom_reply: unsafe extern "C" fn(
            *mut c_void,
            XcbCookie,
            *mut *mut c_void,
        ) -> *mut XcbInternAtomReply,
        get_geometry: unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie,
        get_geometry_reply: unsafe extern "C" fn(
            *mut c_void,
            XcbCookie,
            *mut *mut c_void,
        ) -> *mut XcbGetGeometryReply,
        configure_window: unsafe extern "C" fn(*mut c_void, u32, u16, *const c_void) -> XcbCookie,
        map_window: unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie,
        unmap_window: unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie,
        send_event: unsafe extern "C" fn(*mut c_void, u8, u32, u32, *const c_char) -> XcbCookie,
        flush: unsafe extern "C" fn(*mut c_void) -> c_int,
    }

    static XCB_LIB: OnceLock<Option<XcbLib>> = OnceLock::new();

    fn xcb_lib() -> Option<&'static XcbLib> {
        XCB_LIB
            .get_or_init(|| {
                // SAFETY: Dynamically loads `libxcb.so.1` (kept loaded for process lifetime).
                let handle = unsafe { dlopen(c"libxcb.so.1".as_ptr(), RTLD_LAZY) };
                if handle.is_null() {
                    return None;
                }
                macro_rules! sym {
                    ($name:literal, $ty:ty) => {{
                        // SAFETY: Valid `dlopen` handle and NUL-terminated C symbol name.
                        let ptr = unsafe { dlsym(handle, $name.as_ptr()) };
                        if ptr.is_null() {
                            return None;
                        }
                        // SAFETY: Symbol matches the exact `libxcb` C ABI signature.
                        unsafe { std::mem::transmute::<*mut c_void, $ty>(ptr) }
                    }};
                }
                Some(XcbLib {
                    intern_atom: sym!(
                        c"xcb_intern_atom",
                        unsafe extern "C" fn(*mut c_void, u8, u16, *const c_char) -> XcbCookie
                    ),
                    intern_atom_reply: sym!(
                        c"xcb_intern_atom_reply",
                        unsafe extern "C" fn(
                            *mut c_void,
                            XcbCookie,
                            *mut *mut c_void,
                        ) -> *mut XcbInternAtomReply
                    ),
                    get_geometry: sym!(
                        c"xcb_get_geometry",
                        unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie
                    ),
                    get_geometry_reply: sym!(
                        c"xcb_get_geometry_reply",
                        unsafe extern "C" fn(
                            *mut c_void,
                            XcbCookie,
                            *mut *mut c_void,
                        ) -> *mut XcbGetGeometryReply
                    ),
                    configure_window: sym!(
                        c"xcb_configure_window",
                        unsafe extern "C" fn(*mut c_void, u32, u16, *const c_void) -> XcbCookie
                    ),
                    map_window: sym!(
                        c"xcb_map_window",
                        unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie
                    ),
                    unmap_window: sym!(
                        c"xcb_unmap_window",
                        unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie
                    ),
                    send_event: sym!(
                        c"xcb_send_event",
                        unsafe extern "C" fn(*mut c_void, u8, u32, u32, *const c_char) -> XcbCookie
                    ),
                    flush: sym!(c"xcb_flush", unsafe extern "C" fn(*mut c_void) -> c_int),
                })
            })
            .as_ref()
    }

    pub fn resolve_xcb_handles(window: &Window) -> Option<(usize, u32)> {
        let win_h = HasWindowHandle::window_handle(window).ok()?;
        let disp_h = HasDisplayHandle::display_handle(window).ok()?;
        let RawWindowHandle::Xcb(xcb_win) = win_h.as_raw() else {
            return None;
        };
        let RawDisplayHandle::Xcb(xcb_disp) = disp_h.as_raw() else {
            return None;
        };
        let conn = xcb_disp.connection?;
        Some((conn.as_ptr() as usize, xcb_win.window.get()))
    }

    unsafe fn intern_atom(xcb: &XcbLib, conn: *mut c_void, name: &str) -> u32 {
        let Ok(len) = u16::try_from(name.len()) else {
            return 0;
        };
        // SAFETY: `conn` is a live `xcb_connection_t*` and `name.as_ptr()` is valid for `len` bytes.
        let cookie = unsafe { (xcb.intern_atom)(conn, 0, len, name.as_ptr().cast::<c_char>()) };
        let mut err: *mut c_void = std::ptr::null_mut();
        // SAFETY: Waits for `xcb_intern_atom` reply and frees the malloc'd reply buffer.
        let reply = unsafe { (xcb.intern_atom_reply)(conn, cookie, &raw mut err) };
        if !err.is_null() {
            // SAFETY: XCB allocates error structs with `malloc`.
            unsafe { free(err) };
        }
        if reply.is_null() {
            return 0;
        }
        // SAFETY: `reply` is non-null and initialized by `libxcb`.
        let atom = unsafe { (*reply).atom };
        // SAFETY: XCB allocates reply structs with `malloc`.
        unsafe { free(reply.cast::<c_void>()) };
        atom
    }

    unsafe fn root_window_of(xcb: &XcbLib, conn: *mut c_void, x_window: u32) -> Option<u32> {
        // SAFETY: Queries geometry of `x_window` on live `conn` to read its root window ID.
        let cookie = unsafe { (xcb.get_geometry)(conn, x_window) };
        let mut err: *mut c_void = std::ptr::null_mut();
        // SAFETY: Waits for `xcb_get_geometry` reply.
        let reply = unsafe { (xcb.get_geometry_reply)(conn, cookie, &raw mut err) };
        if !err.is_null() {
            // SAFETY: XCB error struct freed via `free`.
            unsafe { free(err) };
        }
        if reply.is_null() {
            return None;
        }
        // SAFETY: `reply` is non-null and initialized by `libxcb`.
        let root = unsafe { (*reply).root };
        // SAFETY: XCB reply struct freed via `free`.
        unsafe { free(reply.cast::<c_void>()) };
        Some(root)
    }

    struct XcbTarget<'a> {
        xcb: &'a XcbLib,
        conn: *mut c_void,
        root: u32,
        x_window: u32,
    }

    unsafe fn send_wm_state(
        target: &XcbTarget<'_>,
        net_wm_state: u32,
        action: u32,
        atoms: (u32, u32),
    ) {
        if net_wm_state == 0 || (atoms.0 == 0 && atoms.1 == 0) {
            return;
        }
        let ev = XcbClientMessageEvent {
            response_type: XCB_CLIENT_MESSAGE,
            format: 32,
            sequence: 0,
            window: target.x_window,
            type_: net_wm_state,
            data: [action, atoms.0, atoms.1, 1, 0],
        };
        // SAFETY: `ev` is an exact 32-byte X11 `ClientMessage` struct sent to `root`.
        unsafe {
            let _ = (target.xcb.send_event)(
                target.conn,
                0,
                target.root,
                XCB_EVENT_MASK_SUBSTRUCTURE_REDIRECT | XCB_EVENT_MASK_SUBSTRUCTURE_NOTIFY,
                (&raw const ev).cast::<c_char>(),
            );
        }
    }

    unsafe fn send_active_window(target: &XcbTarget<'_>, net_active_window: u32) {
        if net_active_window == 0 {
            return;
        }
        let ev = XcbClientMessageEvent {
            response_type: XCB_CLIENT_MESSAGE,
            format: 32,
            sequence: 0,
            window: target.x_window,
            type_: net_active_window,
            data: [1, 0, 0, 0, 0],
        };
        // SAFETY: `ev` is an exact 32-byte X11 `ClientMessage` struct sent to `root`.
        unsafe {
            let _ = (target.xcb.send_event)(
                target.conn,
                0,
                target.root,
                XCB_EVENT_MASK_SUBSTRUCTURE_REDIRECT | XCB_EVENT_MASK_SUBSTRUCTURE_NOTIFY,
                (&raw const ev).cast::<c_char>(),
            );
        }
    }

    unsafe fn configure_bounds(
        xcb: &XcbLib,
        conn: *mut c_void,
        x_window: u32,
        bounds: Bounds<Pixels>,
        scale: f32,
    ) {
        let s = if scale.is_finite() && scale > 0.25 {
            f64::from(scale)
        } else {
            1.0
        };
        let x = f64_to_i32((f64::from(f32::from(bounds.origin.x)) * s).round());
        let y = f64_to_i32((f64::from(f32::from(bounds.origin.y)) * s).round());
        let w = f64_to_i32((f64::from(f32::from(bounds.size.width)) * s).round()).max(320);
        let h = f64_to_i32((f64::from(f32::from(bounds.size.height)) * s).round()).max(180);
        let values: [u32; 4] = [
            x.cast_unsigned(),
            y.cast_unsigned(),
            w.cast_unsigned(),
            h.cast_unsigned(),
        ];
        // SAFETY: `values` holds 4 `u32` words matching `X | Y | WIDTH | HEIGHT` mask order.
        unsafe {
            let _ = (xcb.configure_window)(
                conn,
                x_window,
                XCB_CONFIG_WINDOW_X
                    | XCB_CONFIG_WINDOW_Y
                    | XCB_CONFIG_WINDOW_WIDTH
                    | XCB_CONFIG_WINDOW_HEIGHT,
                values.as_ptr().cast::<c_void>(),
            );
        }
    }

    pub fn set_always_on_top_deferred(conn_addr: usize, x_window: u32, enabled: bool) -> bool {
        let Some(xcb) = xcb_lib() else {
            return false;
        };
        let conn = conn_addr as *mut c_void;
        if conn.is_null() {
            return false;
        }
        // SAFETY: Runs deferred on GPUI's main thread while the X11 window is alive.
        unsafe {
            let Some(root) = root_window_of(xcb, conn, x_window) else {
                return false;
            };
            let target = XcbTarget {
                xcb,
                conn,
                root,
                x_window,
            };
            let net_wm_state = intern_atom(xcb, conn, "_NET_WM_STATE");
            let above = intern_atom(xcb, conn, "_NET_WM_STATE_ABOVE");
            let action = if enabled {
                NET_WM_STATE_ADD
            } else {
                NET_WM_STATE_REMOVE
            };
            send_wm_state(&target, net_wm_state, action, (above, 0));
            let _ = (xcb.flush)(conn);
            true
        }
    }

    pub fn apply_quake_deferred(
        conn_addr: usize,
        x_window: u32,
        bounds: Bounds<Pixels>,
        scale: f32,
        visible: bool,
    ) {
        let Some(xcb) = xcb_lib() else {
            return;
        };
        let conn = conn_addr as *mut c_void;
        if conn.is_null() {
            return;
        }
        // SAFETY: Runs deferred on GPUI's main thread while the X11 window is alive.
        unsafe {
            if !visible {
                let _ = (xcb.unmap_window)(conn, x_window);
                let _ = (xcb.flush)(conn);
                return;
            }
            let _ = (xcb.map_window)(conn, x_window);
            if let Some(root) = root_window_of(xcb, conn, x_window) {
                let target = XcbTarget {
                    xcb,
                    conn,
                    root,
                    x_window,
                };
                let net_wm_state = intern_atom(xcb, conn, "_NET_WM_STATE");
                let max_v = intern_atom(xcb, conn, "_NET_WM_STATE_MAXIMIZED_VERT");
                let max_h = intern_atom(xcb, conn, "_NET_WM_STATE_MAXIMIZED_HORZ");
                let hidden = intern_atom(xcb, conn, "_NET_WM_STATE_HIDDEN");
                let above = intern_atom(xcb, conn, "_NET_WM_STATE_ABOVE");
                let sticky = intern_atom(xcb, conn, "_NET_WM_STATE_STICKY");
                let active = intern_atom(xcb, conn, "_NET_ACTIVE_WINDOW");

                send_wm_state(&target, net_wm_state, NET_WM_STATE_REMOVE, (max_v, max_h));
                send_wm_state(&target, net_wm_state, NET_WM_STATE_REMOVE, (hidden, 0));
                send_wm_state(&target, net_wm_state, NET_WM_STATE_ADD, (above, sticky));
                configure_bounds(xcb, conn, x_window, bounds, scale);
                send_active_window(&target, active);
            } else {
                configure_bounds(xcb, conn, x_window, bounds, scale);
            }
            let _ = (xcb.flush)(conn);
        }
    }

    pub fn restore_normal_deferred(
        conn_addr: usize,
        x_window: u32,
        bounds: Bounds<Pixels>,
        scale: f32,
        always_on_top: bool,
    ) {
        let Some(xcb) = xcb_lib() else {
            return;
        };
        let conn = conn_addr as *mut c_void;
        if conn.is_null() {
            return;
        }
        // SAFETY: Runs deferred on GPUI's main thread while the X11 window is alive.
        unsafe {
            let _ = (xcb.map_window)(conn, x_window);
            if let Some(root) = root_window_of(xcb, conn, x_window) {
                let target = XcbTarget {
                    xcb,
                    conn,
                    root,
                    x_window,
                };
                let net_wm_state = intern_atom(xcb, conn, "_NET_WM_STATE");
                let above = intern_atom(xcb, conn, "_NET_WM_STATE_ABOVE");
                let sticky = intern_atom(xcb, conn, "_NET_WM_STATE_STICKY");
                let active = intern_atom(xcb, conn, "_NET_ACTIVE_WINDOW");

                send_wm_state(
                    &target,
                    net_wm_state,
                    NET_WM_STATE_REMOVE,
                    (sticky, if always_on_top { 0 } else { above }),
                );
                if always_on_top {
                    send_wm_state(&target, net_wm_state, NET_WM_STATE_ADD, (above, 0));
                }
                configure_bounds(xcb, conn, x_window, bounds, scale);
                send_active_window(&target, active);
            } else {
                configure_bounds(xcb, conn, x_window, bounds, scale);
            }
            let _ = (xcb.flush)(conn);
        }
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
    let clamped = quake_cfg.clamped();
    let _ = (
        &clamped,
        can_hide_completely,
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
        return;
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

/// Plays a non-blocking OS alert sound or custom audio file according to `mode`.
pub fn play_audio_bell(mode: &AudioBellMode) {
    match mode {
        AudioBellMode::Off => {}
        AudioBellMode::System => play_system_alert_sound(),
        AudioBellMode::Custom(path) => {
            if path.is_file() {
                play_custom_audio_file(path);
            } else {
                tracing::debug!(path = %path.display(), "custom audio bell file not found; falling back to system alert");
                play_system_alert_sound();
            }
        }
    }
}

fn play_system_alert_sound() {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MessageBeep(u_type: u32) -> i32;
        }
        // SAFETY: `MessageBeep(0xFFFFFFFF)` triggers the standard non-blocking OS beep.
        unsafe {
            let _ = MessageBeep(0xFFFF_FFFF);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/usr/bin/afplay")
            .arg("/System/Library/Sounds/Ping.aiff")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("canberra-gtk-play")
            .arg("--id=bell")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

fn play_custom_audio_file(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        const SND_ASYNC: u32 = 0x0001;
        const SND_NODEFAULT: u32 = 0x0002;
        const SND_FILENAME: u32 = 0x0002_0000;

        #[link(name = "winmm")]
        unsafe extern "system" {
            fn PlaySoundW(psz_sound: *const u16, hmod: isize, fdw_sound: u32) -> i32;
        }

        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated UTF-16 valid for the synchronous setup of `PlaySoundW`.
        unsafe {
            let _ = PlaySoundW(wide.as_ptr(), 0, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/usr/bin/afplay")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let spawned = std::process::Command::new("paplay")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if spawned.is_err() {
            let _ = std::process::Command::new("aplay")
                .arg("-q")
                .arg(path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    }
}

#[cfg(any(target_os = "windows", test))]
const TBPF_NOPROGRESS: u32 = 0x0;
#[cfg(any(target_os = "windows", test))]
const TBPF_INDETERMINATE: u32 = 0x1;
#[cfg(any(target_os = "windows", test))]
const TBPF_NORMAL: u32 = 0x2;
#[cfg(any(target_os = "windows", test))]
const TBPF_ERROR: u32 = 0x4;
#[cfg(any(target_os = "windows", test))]
const TBPF_PAUSED: u32 = 0x8;

#[cfg(any(target_os = "windows", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowsTaskbarProgressOp {
    SetState(u32),
    SetValue { completed: u64, total: u64 },
}

/// Translates a clamped [`TerminalProgressUpdate`] into the exact ordered Win32
/// `ITaskbarList3` calls required by Windows Explorer's taskbar contract.
///
/// Key Win32 invariants enforced here:
/// - `Hidden` calls ONLY `SetProgressState(TBPF_NOPROGRESS)` (never `SetProgressValue`, which
///   would implicitly transition back to `TBPF_NORMAL`).
/// - `Indeterminate` resets via `TBPF_NOPROGRESS` before `TBPF_INDETERMINATE` (matching
///   Windows Terminal) so Explorer clears any prior determinate fill and pulses cleanly.
/// - Determinate states (`Normal`, `Error`, `Paused`) always apply both `SetProgressState` and
///   an explicit `SetProgressValue(_, 100)` so Explorer never leaks a stale percentage from a
///   previous command or falls back to a generic half-filled bar.
#[cfg(any(target_os = "windows", test))]
fn plan_windows_taskbar_progress_ops(
    progress: TerminalProgressUpdate,
) -> smallvec::SmallVec<[WindowsTaskbarProgressOp; 2]> {
    let clamped = progress.clamped();
    let mut ops = smallvec::SmallVec::new();
    match clamped.state {
        TerminalProgressState::Hidden => {
            ops.push(WindowsTaskbarProgressOp::SetState(TBPF_NOPROGRESS));
        }
        TerminalProgressState::Indeterminate => {
            ops.push(WindowsTaskbarProgressOp::SetState(TBPF_NOPROGRESS));
            ops.push(WindowsTaskbarProgressOp::SetState(TBPF_INDETERMINATE));
        }
        TerminalProgressState::Normal => {
            let pct = u64::from(clamped.progress.unwrap_or(0));
            ops.push(WindowsTaskbarProgressOp::SetState(TBPF_NORMAL));
            ops.push(WindowsTaskbarProgressOp::SetValue {
                completed: pct,
                total: 100,
            });
        }
        TerminalProgressState::Error => {
            let pct = u64::from(clamped.progress.unwrap_or(100));
            ops.push(WindowsTaskbarProgressOp::SetState(TBPF_ERROR));
            ops.push(WindowsTaskbarProgressOp::SetValue {
                completed: pct,
                total: 100,
            });
        }
        TerminalProgressState::Paused => {
            let pct = u64::from(clamped.progress.unwrap_or(100));
            ops.push(WindowsTaskbarProgressOp::SetState(TBPF_PAUSED));
            ops.push(WindowsTaskbarProgressOp::SetValue {
                completed: pct,
                total: 100,
            });
        }
    }
    ops
}

/// Updates OS taskbar progress (`OSC 9;4`) for `window` where natively supported.
pub fn apply_taskbar_progress(window: &Window, progress: TerminalProgressUpdate) {
    let clamped = progress.clamped();
    let _ = (window, clamped);

    #[cfg(target_os = "windows")]
    {
        // Resolve the exact native HWND of `window` (never `active_pawsh_hwnd()`), so updates
        // — especially `Hidden` (`TBPF_NOPROGRESS`) when a background command finishes — always
        // reach the owning window even while unfocused, minimized, or in multi-window setups.
        if let Some(hwnd) = crate::workbench::window_drag::resolve_window_native_hwnd(window) {
            apply_windows_taskbar_progress_to_hwnd(hwnd, clamped);
        }
    }
}

#[cfg(target_os = "windows")]
fn apply_windows_taskbar_progress_to_hwnd(hwnd: isize, progress: TerminalProgressUpdate) {
    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // CLSID_TaskbarList: {56FDF344-FD6D-11D0-958A-006097C9A090}
    static CLSID_TASKBAR_LIST: Guid = Guid {
        data1: 0x56FD_F344,
        data2: 0xFD6D,
        data3: 0x11D0,
        data4: [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    };
    // IID_ITaskbarList3: {EA1AFB91-9E28-4B86-90E9-9E9F8A5EEFAF}
    static IID_ITASKBAR_LIST3: Guid = Guid {
        data1: 0xEA1A_FB91,
        data2: 0x9E28,
        data3: 0x4B86,
        data4: [0x90, 0xE9, 0x9E, 0x9F, 0x8A, 0x5E, 0xEF, 0xAF],
    };
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CO_E_NOTINITIALIZED: i32 = -2_147_221_008; // 0x8004_01F0

    #[repr(C)]
    struct ITaskbarList3Vtbl {
        _query_interface: usize,
        _add_ref: usize,
        release: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
        hr_init: unsafe extern "system" fn(*mut std::ffi::c_void) -> i32,
        _add_tab: usize,
        _delete_tab: usize,
        _activate_tab: usize,
        _set_active_alt: usize,
        _mark_fullscreen: usize,
        set_progress_value:
            unsafe extern "system" fn(*mut std::ffi::c_void, isize, u64, u64) -> i32,
        set_progress_state: unsafe extern "system" fn(*mut std::ffi::c_void, isize, u32) -> i32,
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(pv_reserved: *mut std::ffi::c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut std::ffi::c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut std::ffi::c_void,
        ) -> i32;
    }

    if hwnd == 0 {
        return;
    }

    let ops = plan_windows_taskbar_progress_ops(progress);

    // SAFETY: Standard Windows COM ITaskbarList3 lifecycle (CoCreateInstance -> HrInit ->
    // SetProgressState / SetProgressValue -> Release). GPUI initializes COM on the UI thread,
    // and we fall back to a scoped STA CoInitializeEx/CoUninitialize pair if COM is uninitialized.
    unsafe {
        let mut raw_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut com_initialized = false;
        let mut hr = CoCreateInstance(
            &raw const CLSID_TASKBAR_LIST,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &raw const IID_ITASKBAR_LIST3,
            &raw mut raw_ptr,
        );
        if hr == CO_E_NOTINITIALIZED {
            let init_com_hr = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
            if init_com_hr >= 0 {
                com_initialized = true;
                hr = CoCreateInstance(
                    &raw const CLSID_TASKBAR_LIST,
                    std::ptr::null_mut(),
                    CLSCTX_INPROC_SERVER,
                    &raw const IID_ITASKBAR_LIST3,
                    &raw mut raw_ptr,
                );
            }
        }
        if hr < 0 || raw_ptr.is_null() {
            tracing::debug!(hr, hwnd, ?progress, "ITaskbarList3 CoCreateInstance failed");
            if com_initialized {
                CoUninitialize();
            }
            return;
        }
        let vtbl = *(raw_ptr as *const *const ITaskbarList3Vtbl);
        if !vtbl.is_null() {
            let init_hr = ((*vtbl).hr_init)(raw_ptr);
            if init_hr >= 0 {
                for op in ops {
                    let op_hr = match op {
                        WindowsTaskbarProgressOp::SetState(flag) => {
                            ((*vtbl).set_progress_state)(raw_ptr, hwnd, flag)
                        }
                        WindowsTaskbarProgressOp::SetValue { completed, total } => {
                            ((*vtbl).set_progress_value)(raw_ptr, hwnd, completed, total)
                        }
                    };
                    if op_hr < 0 {
                        tracing::debug!(
                            hr = op_hr,
                            hwnd,
                            ?op,
                            "ITaskbarList3 progress update call returned error"
                        );
                    }
                }
            } else {
                tracing::debug!(hr = init_hr, hwnd, "ITaskbarList3::HrInit failed");
            }
            let _ = ((*vtbl).release)(raw_ptr);
        }
        if com_initialized {
            CoUninitialize();
        }
    }
}

/// Lightweight per-window system tray / minimize-to-tray controller (`P2.6`).
#[derive(Debug, Default)]
pub struct SystemTrayController {
    pub in_tray: bool,
    #[cfg(target_os = "windows")]
    tray_hwnd: Option<isize>,
}

impl SystemTrayController {
    pub fn new() -> Self {
        Self::default()
    }

    /// Minimizes `window` into the OS system tray (or gracefully minimizes on platforms without
    /// native tray icon APIs).
    pub fn minimize_to_tray(&mut self, window: &Window) -> bool {
        #[cfg(target_os = "windows")]
        {
            if let Some(hwnd) = active_pawsh_hwnd()
                && win32_tray_add_icon(hwnd, "Pawsh Terminal")
            {
                self.tray_hwnd = Some(hwnd);
                self.in_tray = true;
                window.minimize_window();
                return true;
            }
        }
        self.in_tray = true;
        window.minimize_window();
        true
    }

    /// Restores the window from tray and removes any active tray icon.
    pub fn restore_from_tray(&mut self, window: &Window) {
        self.remove_tray_icon();
        self.in_tray = false;
        window.activate_window();
    }

    /// Removes any installed OS system tray icon cleanly (also called on window drop).
    pub fn remove_tray_icon(&mut self) {
        #[cfg(target_os = "windows")]
        if let Some(hwnd) = self.tray_hwnd.take() {
            win32_tray_remove_icon(hwnd);
        }
        self.in_tray = false;
    }
}

impl Drop for SystemTrayController {
    fn drop(&mut self) {
        self.remove_tray_icon();
    }
}

/// Exact Win32 `NOTIFYICONDATAW` V1 layout (`NOTIFYICONDATAW_V1_SIZE`: 168 bytes on 64-bit,
/// 152 bytes on 32-bit Windows). `Shell_NotifyIconW` strictly validates `cb_size`.
#[cfg(target_os = "windows")]
#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    hwnd: isize,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: isize,
    sz_tip: [u16; 64],
}

#[cfg(target_os = "windows")]
fn win32_tray_add_icon(hwnd: isize, tooltip: &str) -> bool {
    const NIM_ADD: u32 = 0x0000_0000;
    const NIF_ICON: u32 = 0x0000_0002;
    const NIF_TIP: u32 = 0x0000_0004;
    const IDI_APPLICATION: usize = 32512;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn LoadIconW(h_instance: isize, lp_icon_name: *const u16) -> isize;
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NotifyIconDataW) -> i32;
    }

    let mut tip = [0u16; 64];
    for (dst, ch) in tip.iter_mut().take(63).zip(tooltip.encode_utf16()) {
        *dst = ch;
    }

    // SAFETY: `NotifyIconDataW` is zero-initialized/populated with exact `cb_size`.
    unsafe {
        let icon = LoadIconW(0, IDI_APPLICATION as *const u16);
        let data = NotifyIconDataW {
            cb_size: u32::try_from(size_of::<NotifyIconDataW>()).unwrap_or(u32::MAX),
            hwnd,
            u_id: 0x5041_5753, // "PAWS"
            u_flags: NIF_ICON | NIF_TIP,
            u_callback_message: 0,
            h_icon: icon,
            sz_tip: tip,
        };
        Shell_NotifyIconW(NIM_ADD, &raw const data) != 0
    }
}

#[cfg(target_os = "windows")]
fn win32_tray_remove_icon(hwnd: isize) {
    const NIM_DELETE: u32 = 0x0000_0002;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NotifyIconDataW) -> i32;
    }

    let data = NotifyIconDataW {
        cb_size: u32::try_from(size_of::<NotifyIconDataW>()).unwrap_or(u32::MAX),
        hwnd,
        u_id: 0x5041_5753,
        u_flags: 0,
        u_callback_message: 0,
        h_icon: 0,
        sz_tip: [0u16; 64],
    };
    // SAFETY: `data` is stack-local with exact `cb_size` matching `win32_tray_add_icon`.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &raw const data);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quake_bounds_computes_all_four_screen_edges_accurately() {
        let display = Bounds::new(point(px(100.0), px(50.0)), size(px(1600.0), px(1000.0)));

        let top = compute_quake_bounds(
            display,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Top,
                height_percent: 40,
                ..QuakeSettings::default()
            },
        );
        assert_eq!(f32::from(top.origin.x), 100.0);
        assert_eq!(f32::from(top.origin.y), 50.0);
        assert_eq!(f32::from(top.size.width), 1600.0);
        assert_eq!(f32::from(top.size.height), 400.0);

        let bottom = compute_quake_bounds(
            display,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Bottom,
                height_percent: 30,
                ..QuakeSettings::default()
            },
        );
        assert_eq!(f32::from(bottom.origin.y), 750.0);
        assert_eq!(f32::from(bottom.size.height), 300.0);

        let left = compute_quake_bounds(
            display,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Left,
                height_percent: 50,
                ..QuakeSettings::default()
            },
        );
        assert_eq!(f32::from(left.origin.x), 100.0);
        assert_eq!(f32::from(left.size.width), 800.0);
        assert_eq!(f32::from(left.size.height), 1000.0);

        let right = compute_quake_bounds(
            display,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Right,
                height_percent: 25,
                ..QuakeSettings::default()
            },
        );
        assert_eq!(f32::from(right.origin.x), 1300.0);
        assert_eq!(f32::from(right.size.width), 400.0);
        assert_eq!(f32::from(right.size.height), 1000.0);
    }

    #[test]
    fn physical_quake_rect_handles_secondary_negative_and_hidpi_monitors() {
        // Secondary monitor to the left of primary with negative X origin at 150% DPI.
        let top = compute_physical_quake_rect(
            -2560,
            0,
            0,
            1380,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Top,
                height_percent: 40,
                ..QuakeSettings::default()
            },
            1.5,
        );
        assert_eq!(top, (-2560, 0, 2560, 552));

        let bottom = compute_physical_quake_rect(
            1920,
            0,
            5760,
            2100,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Bottom,
                height_percent: 30,
                ..QuakeSettings::default()
            },
            2.0,
        );
        assert_eq!(bottom, (1920, 1470, 3840, 630));

        let right = compute_physical_quake_rect(
            0,
            0,
            1920,
            1040,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Right,
                height_percent: 50,
                ..QuakeSettings::default()
            },
            1.0,
        );
        assert_eq!(right, (960, 0, 960, 1040));
    }

    #[test]
    fn macos_quake_nsrect_uses_bottom_left_appkit_coordinates() {
        // Visible frame with 70px bottom Dock and 25px top menu bar on 1512x982 display.
        let top = compute_macos_quake_nsrect(
            0.0,
            70.0,
            1512.0,
            887.0,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Top,
                height_percent: 40,
                ..QuakeSettings::default()
            },
        );
        // h = round(887 * 0.4) = 355; top origin y = 70 + 887 - 355 = 602.
        assert_eq!(top, (0.0, 602.0, 1512.0, 355.0));

        let bottom = compute_macos_quake_nsrect(
            0.0,
            70.0,
            1512.0,
            887.0,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Bottom,
                height_percent: 30,
                ..QuakeSettings::default()
            },
        );
        assert_eq!(bottom, (0.0, 70.0, 1512.0, 266.0));

        let right = compute_macos_quake_nsrect(
            1512.0,
            0.0,
            2560.0,
            1415.0,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Right,
                height_percent: 25,
                ..QuakeSettings::default()
            },
        );
        assert_eq!(right, (1512.0 + 1920.0, 0.0, 640.0, 1415.0));
    }

    #[test]
    fn quake_bounds_support_centered_width_and_edge_margin_with_safe_clamping() {
        let display = Bounds::new(point(px(0.0), px(0.0)), size(px(1600.0), px(1000.0)));
        let cfg = QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Top,
            height_percent: 50,
            width_percent: 75,
            edge_margin_px: 20,
            ..QuakeSettings::default()
        };
        let top = compute_quake_bounds(display, &cfg);
        // Inset display: x=20, y=20, w=1560, h=960 -> 75% w=1170, 50% h=480, centered x=20+195=215
        assert_eq!(f32::from(top.origin.x), 215.0);
        assert_eq!(f32::from(top.origin.y), 20.0);
        assert_eq!(f32::from(top.size.width), 1170.0);
        assert_eq!(f32::from(top.size.height), 480.0);

        let right = compute_quake_bounds(
            display,
            &QuakeSettings {
                edge: QuakeEdge::Right,
                ..cfg.clone()
            },
        );
        // w=round(1560*0.5)=780, h=round(960*0.75)=720, y=20+120=140, x=20+1560-780=800
        assert_eq!(f32::from(right.origin.x), 800.0);
        assert_eq!(f32::from(right.origin.y), 140.0);
        assert_eq!(f32::from(right.size.width), 780.0);
        assert_eq!(f32::from(right.size.height), 720.0);

        // Physical HiDPI 2x scaling for margins and centered width.
        let phys = compute_physical_quake_rect(0, 0, 2000, 1000, &cfg, 2.0);
        // margin = 40px -> inset 1920x920 -> w=1440, h=460, x=40+240=280, y=40
        assert_eq!(phys, (280, 40, 1440, 460));

        // AppKit bottom-left origin coordinates.
        let mac = compute_macos_quake_nsrect(0.0, 50.0, 1600.0, 1000.0, &cfg);
        // inset x0=20, y0=70, dw=1560, dh=960 -> w=1170, h=480, x=215, y=70+960-480=550
        assert_eq!(mac, (215.0, 550.0, 1170.0, 480.0));

        // Tiny display safely clamps margin so visor never shrinks below minimum usable dimensions.
        let tiny = Bounds::new(point(px(0.0), px(0.0)), size(px(340.0), px(200.0)));
        let tiny_rect = compute_quake_bounds(
            tiny,
            &QuakeSettings {
                enabled: true,
                edge: QuakeEdge::Bottom,
                height_percent: 100,
                width_percent: 100,
                edge_margin_px: 48,
                ..QuakeSettings::default()
            },
        );
        assert!(f32::from(tiny_rect.size.width) >= QUAKE_MIN_LOGICAL_WIDTH);
        assert!(f32::from(tiny_rect.size.height) >= QUAKE_MIN_LOGICAL_HEIGHT);
    }

    #[test]
    fn quake_controller_grace_and_toggle_debounce_guard_transient_events() {
        let mut ctrl = QuakeWindowController::new(true);
        let t0 = Instant::now();
        ctrl.mark_shown(t0);
        assert!(ctrl.visible);
        assert!(ctrl.is_within_show_grace(t0 + Duration::from_millis(200)));
        assert!(!ctrl.is_within_show_grace(t0 + Duration::from_millis(450)));

        assert!(!ctrl.should_debounce_toggle(t0));
        assert!(ctrl.should_debounce_toggle(t0 + Duration::from_millis(20)));
        assert!(!ctrl.should_debounce_toggle(t0 + Duration::from_millis(100)));
    }

    #[test]
    fn audio_bell_off_is_zero_cost_noop() {
        play_audio_bell(&AudioBellMode::Off);
    }

    #[test]
    fn macos_window_level_maps_always_on_top_to_appkit_levels() {
        assert_eq!(macos_window_level(false), MACOS_NORMAL_WINDOW_LEVEL);
        assert_eq!(macos_window_level(false), 0);
        assert_eq!(macos_window_level(true), MACOS_FLOATING_WINDOW_LEVEL);
        assert_eq!(macos_window_level(true), 3);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn notify_icon_data_v1_size_matches_win32_abi() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<NotifyIconDataW>(), 168);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(size_of::<NotifyIconDataW>(), 152);
    }

    #[test]
    fn windows_taskbar_progress_ops_enforce_win32_state_value_contract() {
        // Hidden emits ONLY TBPF_NOPROGRESS (never SetProgressValue).
        assert_eq!(
            plan_windows_taskbar_progress_ops(TerminalProgressUpdate::hidden()).as_slice(),
            &[WindowsTaskbarProgressOp::SetState(TBPF_NOPROGRESS)]
        );
        assert_eq!(
            plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
                state: TerminalProgressState::Hidden,
                progress: Some(50),
            })
            .as_slice(),
            &[WindowsTaskbarProgressOp::SetState(TBPF_NOPROGRESS)]
        );

        // Indeterminate resets via TBPF_NOPROGRESS before TBPF_INDETERMINATE and never calls SetValue.
        assert_eq!(
            plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
                state: TerminalProgressState::Indeterminate,
                progress: Some(50),
            })
            .as_slice(),
            &[
                WindowsTaskbarProgressOp::SetState(TBPF_NOPROGRESS),
                WindowsTaskbarProgressOp::SetState(TBPF_INDETERMINATE),
            ]
        );

        // Normal defaults omitted progress to 0 and clamps >100.
        assert_eq!(
            plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
                state: TerminalProgressState::Normal,
                progress: None,
            })
            .as_slice(),
            &[
                WindowsTaskbarProgressOp::SetState(TBPF_NORMAL),
                WindowsTaskbarProgressOp::SetValue {
                    completed: 0,
                    total: 100,
                },
            ]
        );
        assert_eq!(
            plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
                state: TerminalProgressState::Normal,
                progress: Some(150),
            })
            .as_slice(),
            &[
                WindowsTaskbarProgressOp::SetState(TBPF_NORMAL),
                WindowsTaskbarProgressOp::SetValue {
                    completed: 100,
                    total: 100,
                },
            ]
        );

        // Error and Paused default omitted progress to 100 so Explorer never shows a stale/generic bar.
        assert_eq!(
            plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
                state: TerminalProgressState::Error,
                progress: None,
            })
            .as_slice(),
            &[
                WindowsTaskbarProgressOp::SetState(TBPF_ERROR),
                WindowsTaskbarProgressOp::SetValue {
                    completed: 100,
                    total: 100,
                },
            ]
        );
        assert_eq!(
            plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
                state: TerminalProgressState::Paused,
                progress: None,
            })
            .as_slice(),
            &[
                WindowsTaskbarProgressOp::SetState(TBPF_PAUSED),
                WindowsTaskbarProgressOp::SetValue {
                    completed: 100,
                    total: 100,
                },
            ]
        );
        assert_eq!(
            plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
                state: TerminalProgressState::Paused,
                progress: Some(42),
            })
            .as_slice(),
            &[
                WindowsTaskbarProgressOp::SetState(TBPF_PAUSED),
                WindowsTaskbarProgressOp::SetValue {
                    completed: 42,
                    total: 100,
                },
            ]
        );
    }
}
