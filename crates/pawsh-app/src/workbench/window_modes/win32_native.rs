// Windows Native Quake & Window Mode Helpers (ALWAYS deferred off GPUI's `AppCell` borrow!)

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
    fn GetDpiForMonitor(h_monitor: isize, dpi_type: i32, dpi_x: *mut u32, dpi_y: *mut u32) -> i32;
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
    let hr = unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) };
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

fn resolve_target_monitor(hwnd: isize, monitor: &QuakeMonitor) -> Option<(isize, MonitorInfoExW)> {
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
