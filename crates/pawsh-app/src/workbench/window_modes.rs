//! Cross-platform window modes (`P2.6`) and OS shell integration helpers (`P0.3`):
//! - **Always on Top** (`HWND_TOPMOST` / `HWND_NOTOPMOST` on Windows; AppKit `NSWindow` `NSFloatingWindowLevel` / `NSNormalWindowLevel` on macOS; safe fallback elsewhere)
//! - **Audio Bell** (`AudioBellMode::{Off, System, Custom}` with non-blocking OS playback)
//! - **Taskbar Progress** (Windows COM `ITaskbarList3` for `OSC 9;4`; safe fallback elsewhere)
//! - **Quake / Drop-Down Visor Window** (configurable screen edge, height %, hide-on-blur)
//! - **System Tray / Minimize-to-Tray** (Win32 `Shell_NotifyIconW`; safe fallback elsewhere)
//!
//! Pure-Rust supply chain: zero external C dependencies or extra crate dependencies.

use gpui_kit::{Bounds, Pixels, Window, point, px, size};
use pawsh_config::{AudioBellMode, QuakeEdge, QuakeSettings, WindowBoundsState};
#[cfg(target_os = "windows")]
use pawsh_plugin_api::TerminalProgressState;
use pawsh_plugin_api::TerminalProgressUpdate;
use std::path::Path;

/// Per-window Quake / drop-down visor state.
#[derive(Clone, Debug, Default)]
pub struct QuakeWindowController {
    pub visor_active: bool,
    pub visible: bool,
    pub saved_normal_bounds: Option<WindowBoundsState>,
}

impl QuakeWindowController {
    pub fn new(enabled: bool) -> Self {
        Self {
            visor_active: enabled,
            visible: true,
            saved_normal_bounds: None,
        }
    }
}

/// Computes the exact GPUI logical window rectangle for a Quake visor docked to `config.edge`
/// covering `config.height_percent` of `display_bounds`.
#[must_use]
pub fn compute_quake_bounds(
    display_bounds: Bounds<Pixels>,
    config: &QuakeSettings,
) -> Bounds<Pixels> {
    let clamped = config.clamped();
    let frac = f32::from(clamped.height_percent) / 100.0;
    let dx = f32::from(display_bounds.origin.x);
    let dy = f32::from(display_bounds.origin.y);
    let dw = f32::from(display_bounds.size.width).max(320.0);
    let dh = f32::from(display_bounds.size.height).max(240.0);

    match clamped.edge {
        QuakeEdge::Top => Bounds::new(point(px(dx), px(dy)), size(px(dw), px((dh * frac).round()))),
        QuakeEdge::Bottom => {
            let h = (dh * frac).round();
            Bounds::new(point(px(dx), px(dy + dh - h)), size(px(dw), px(h)))
        }
        QuakeEdge::Left => {
            Bounds::new(point(px(dx), px(dy)), size(px((dw * frac).round()), px(dh)))
        }
        QuakeEdge::Right => {
            let w = (dw * frac).round();
            Bounds::new(point(px(dx + dw - w), px(dy)), size(px(w), px(dh)))
        }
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

/// Applies macOS native Always-on-Top via AppKit `-[NSWindow setLevel:]`.
#[cfg(target_os = "macos")]
fn apply_macos_always_on_top(window: &Window, enabled: bool) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::{c_char, c_void};

    type ObjcId = *mut c_void;
    type ObjcSel = *mut c_void;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn sel_registerName(name: *const c_char) -> ObjcSel;
        fn objc_msgSend();
    }

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return false;
    };
    let ns_view: ObjcId = appkit.ns_view.as_ptr();
    let level = macos_window_level(enabled);

    // SAFETY: `ns_view` is a live `NSView*` borrowed from `window`'s `AppKitWindowHandle` on the
    // AppKit main thread. `-[NSView window]` takes no arguments and returns `NSWindow*` (or nil),
    // and `-[NSWindow setLevel:]` takes a single `NSInteger` (`isize`) and returns `void`.
    // Casting `objc_msgSend` to each method's exact non-variadic `extern "C"` signature satisfies
    // both x86_64 and aarch64 Apple ABI rules.
    unsafe {
        let raw_send: unsafe extern "C" fn() = objc_msgSend;
        let get_window = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId,
        >(raw_send);
        let win_sel = sel_registerName(c"window".as_ptr());
        let ns_window = get_window(ns_view, win_sel);
        if ns_window.is_null() {
            return false;
        }

        let set_level = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(ObjcId, ObjcSel, isize),
        >(raw_send);
        let level_sel = sel_registerName(c"setLevel:".as_ptr());
        set_level(ns_window, level_sel, level);
    }

    true
}

/// Applies the native OS Always-on-Top (topmost Z-order) flag to `window`.
///
/// Returns `true` when the OS flag was applied natively, or `false` on platforms using
/// graceful fallback.
pub fn apply_always_on_top(window: &Window, enabled: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        const HWND_TOPMOST: isize = -1;
        const HWND_NOTOPMOST: isize = -2;
        const SWP_NOSIZE: u32 = 0x0001;
        const SWP_NOMOVE: u32 = 0x0002;
        const SWP_NOACTIVATE: u32 = 0x0010;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn SetWindowPos(
                hwnd: isize,
                hwnd_insert_after: isize,
                x: i32,
                y: i32,
                cx: i32,
                cy: i32,
                u_flags: u32,
            ) -> i32;
        }

        if let Some(hwnd) = crate::workbench::window_drag::resolve_window_native_hwnd(window)
            .or_else(active_pawsh_hwnd)
        {
            let insert_after = if enabled {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            // SAFETY: `hwnd` belongs to the current process's active UI thread window.
            let ok = unsafe {
                SetWindowPos(
                    hwnd,
                    insert_after,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
            return ok != 0;
        }
        false
    }

    #[cfg(target_os = "macos")]
    {
        apply_macos_always_on_top(window, enabled)
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = window;
        tracing::debug!(
            enabled,
            "always-on-top native toggle requested (graceful platform fallback)"
        );
        false
    }
}

/// Moves/resizes and shows/hides a Quake visor window cleanly on supported platforms.
pub fn apply_quake_window_geometry(window: &Window, bounds: Bounds<Pixels>, visible: bool) {
    let _ = (window, bounds, visible);
    #[cfg(target_os = "windows")]
    {
        const HWND_TOPMOST: isize = -1;
        const SWP_SHOWWINDOW: u32 = 0x0040;
        const SWP_HIDEWINDOW: u32 = 0x0080;
        const SWP_NOACTIVATE: u32 = 0x0010;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn SetWindowPos(
                hwnd: isize,
                hwnd_insert_after: isize,
                x: i32,
                y: i32,
                cx: i32,
                cy: i32,
                u_flags: u32,
            ) -> i32;
        }

        #[inline]
        fn f32_to_win32_i32(v: f32) -> i32 {
            if !v.is_finite() {
                return 0;
            }
            let clamped = f64::from(v.round()).clamp(f64::from(i32::MIN), f64::from(i32::MAX));
            #[expect(
                clippy::cast_possible_truncation,
                reason = "rounded Win32 pixel coordinate/dimension is clamped strictly within i32 range via exact f64 bounds"
            )]
            {
                clamped as i32
            }
        }

        if let Some(hwnd) = crate::workbench::window_drag::resolve_window_native_hwnd(window)
            .or_else(active_pawsh_hwnd)
        {
            let scale = window.scale_factor();
            let x = f32_to_win32_i32(f32::from(bounds.origin.x) * scale);
            let y = f32_to_win32_i32(f32::from(bounds.origin.y) * scale);
            let w = f32_to_win32_i32((f32::from(bounds.size.width) * scale).max(320.0));
            let h = f32_to_win32_i32((f32::from(bounds.size.height) * scale).max(180.0));
            let flags = if visible {
                SWP_SHOWWINDOW
            } else {
                SWP_HIDEWINDOW | SWP_NOACTIVATE
            };
            // SAFETY: `hwnd` is a live window owned by this process.
            unsafe {
                let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, flags);
            }
            return;
        }
    }

    if visible {
        window.activate_window();
    } else {
        window.minimize_window();
    }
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

/// Updates OS taskbar progress (`OSC 9;4`) for the active window where natively supported.
pub fn apply_taskbar_progress(window: &Window, progress: TerminalProgressUpdate) {
    let clamped = progress.clamped();
    let _ = (window, clamped);

    #[cfg(target_os = "windows")]
    {
        apply_windows_taskbar_progress(clamped);
    }
}

#[cfg(target_os = "windows")]
fn apply_windows_taskbar_progress(progress: TerminalProgressUpdate) {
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

    const TBPF_NOPROGRESS: u32 = 0x0;
    const TBPF_INDETERMINATE: u32 = 0x1;
    const TBPF_NORMAL: u32 = 0x2;
    const TBPF_ERROR: u32 = 0x4;
    const TBPF_PAUSED: u32 = 0x8;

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
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut std::ffi::c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut std::ffi::c_void,
        ) -> i32;
    }

    let Some(hwnd) = active_pawsh_hwnd() else {
        return;
    };

    let state_flag = match progress.state {
        TerminalProgressState::Hidden => TBPF_NOPROGRESS,
        TerminalProgressState::Indeterminate => TBPF_INDETERMINATE,
        TerminalProgressState::Normal => TBPF_NORMAL,
        TerminalProgressState::Error => TBPF_ERROR,
        TerminalProgressState::Paused => TBPF_PAUSED,
    };

    // SAFETY: Standard Windows COM ITaskbarList3 lifecycle (CoCreateInstance -> HrInit ->
    // SetProgressState / SetProgressValue -> Release). GPUI initializes COM on the UI thread.
    unsafe {
        let mut raw_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &raw const CLSID_TASKBAR_LIST,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &raw const IID_ITASKBAR_LIST3,
            &raw mut raw_ptr,
        );
        if hr < 0 || raw_ptr.is_null() {
            return;
        }
        let vtbl = *(raw_ptr as *const *const ITaskbarList3Vtbl);
        if !vtbl.is_null() {
            let init_hr = ((*vtbl).hr_init)(raw_ptr);
            if init_hr >= 0 {
                let _ = ((*vtbl).set_progress_state)(raw_ptr, hwnd, state_flag);
                if let Some(pct) = progress.progress {
                    let _ = ((*vtbl).set_progress_value)(raw_ptr, hwnd, u64::from(pct), 100);
                }
            }
            let _ = ((*vtbl).release)(raw_ptr);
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
}
