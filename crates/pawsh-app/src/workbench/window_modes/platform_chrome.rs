use gpui_kit::Window;
use pawsh_config::AudioBellMode;
#[cfg(any(target_os = "windows", test))]
use pawsh_plugin_api::TerminalProgressState;
use pawsh_plugin_api::TerminalProgressUpdate;
use std::path::Path;

#[cfg(target_os = "windows")]
use super::active_pawsh_hwnd;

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
pub(super) const TBPF_NOPROGRESS: u32 = 0x0;
#[cfg(any(target_os = "windows", test))]
pub(super) const TBPF_INDETERMINATE: u32 = 0x1;
#[cfg(any(target_os = "windows", test))]
pub(super) const TBPF_NORMAL: u32 = 0x2;
#[cfg(any(target_os = "windows", test))]
pub(super) const TBPF_ERROR: u32 = 0x4;
#[cfg(any(target_os = "windows", test))]
pub(super) const TBPF_PAUSED: u32 = 0x8;

#[cfg(any(target_os = "windows", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WindowsTaskbarProgressOp {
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
pub(super) fn plan_windows_taskbar_progress_ops(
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
pub(super) struct NotifyIconDataW {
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
