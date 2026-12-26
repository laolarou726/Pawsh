//! Cross-platform OS high-contrast mode detection and event-driven change monitoring.
//!
//! - **Windows**: Queries `user32::SystemParametersInfoW(SPI_GETHIGHCONTRAST)` and infers the
//!   active high-contrast tone (Light vs Dark) from `GetSysColor(COLOR_WINDOW)`. Live changes are
//!   observed on a dedicated singleton thread combining a hidden top-level Win32 listener for
//!   `WM_SYSCOLORCHANGE` / `WM_THEMECHANGED` / `WM_SETTINGCHANGE` and `RegNotifyChangeKeyValue`
//!   on `HKCU\Control Panel\Accessibility\HighContrast` (0% idle CPU, settled re-checks, clean
//!   non-blocking unsubscribe on drop).
//! - **macOS**: Queries `[[NSWorkspace sharedWorkspace] accessibilityDisplayShouldIncreaseContrast]`
//!   via AppKit Objective-C runtime FFI, falling back to
//!   `defaults read com.apple.universalaccess increaseContrast`.
//! - **Linux**: Checks XDG Desktop Portal `org.freedesktop.appearance contrast` via `gdbus`,
//!   GNOME `gsettings` (`org.gnome.desktop.a11y.interface high-contrast` and `gtk-theme`), and
//!   KDE Plasma `kdeglobals` (`[General] ColorScheme`).

use parking_lot::Mutex;
use pawsh_core::{RgbColor, SystemHighContrast, ThemeTone, relative_luminance};
use std::fmt;
use std::sync::OnceLock;

/// Win32 `HCF_HIGHCONTRASTON` bit in `HIGHCONTRASTW::dwFlags`.
pub const WINDOWS_HCF_HIGHCONTRASTON: u32 = 0x0000_0001;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CachedHighContrast {
    Uninitialized,
    Known(SystemHighContrast),
}

static CACHED_SYSTEM_HC: OnceLock<Mutex<CachedHighContrast>> = OnceLock::new();

#[inline]
fn hc_cache_slot() -> &'static Mutex<CachedHighContrast> {
    CACHED_SYSTEM_HC.get_or_init(|| Mutex::new(CachedHighContrast::Uninitialized))
}

#[inline]
fn store_cached_hc(val: SystemHighContrast) {
    *hc_cache_slot().lock() = CachedHighContrast::Known(val);
}

/// Decodes Windows `HIGHCONTRASTW::dwFlags` and optional `GetSysColor(COLOR_WINDOW)` (`0x00BBGGRR`)
/// into a [`SystemHighContrast`] descriptor.
#[must_use]
pub fn parse_windows_high_contrast(
    dw_flags: u32,
    window_colorref: Option<u32>,
) -> SystemHighContrast {
    if (dw_flags & WINDOWS_HCF_HIGHCONTRASTON) == 0 {
        return SystemHighContrast::inactive();
    }
    let preferred_tone = window_colorref.map(|cref| {
        let rgb = RgbColor::new(
            (cref & 0xFF) as u8,
            ((cref >> 8) & 0xFF) as u8,
            ((cref >> 16) & 0xFF) as u8,
        );
        if relative_luminance(rgb) >= 0.45 {
            ThemeTone::Light
        } else {
            ThemeTone::Dark
        }
    });
    SystemHighContrast::active_with_tone(preferred_tone)
}

/// Parses macOS `defaults read com.apple.universalaccess increaseContrast` output.
#[must_use]
pub fn parse_macos_increase_contrast(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes"
    )
}

/// Parses XDG Desktop Portal `org.freedesktop.appearance` `contrast` output from `gdbus`
/// (e.g. `(<uint32 1>,)` or `(<<1>>,)`): `1` => `Some(true)`, `0` => `Some(false)`.
#[must_use]
pub fn parse_xdg_portal_contrast(raw: &str) -> Option<bool> {
    let lower = raw.to_ascii_lowercase();
    if let Some(idx) = lower.find("uint32") {
        let tail = lower[idx + 6..].trim_start();
        let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
        return match digits.parse::<u32>().ok()? {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        };
    }
    let digits: String = lower
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == ' ')
        .collect();
    let trimmed = digits.trim();
    match trimmed {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// Parses GNOME `gsettings get org.gnome.desktop.a11y.interface high-contrast` output.
#[must_use]
pub fn parse_gnome_high_contrast(raw: &str) -> Option<bool> {
    match raw
        .trim()
        .trim_matches(|ch| ch == '\'' || ch == '"')
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// Parses GNOME `gsettings get org.gnome.desktop.interface gtk-theme` output for high-contrast themes.
#[must_use]
pub fn parse_gnome_gtk_theme_high_contrast(raw: &str) -> Option<SystemHighContrast> {
    let normalized = raw
        .trim()
        .trim_matches(|ch| ch == '\'' || ch == '"')
        .trim()
        .to_ascii_lowercase();
    match normalized.as_str() {
        "highcontrastinverse" | "high-contrast-inverse" => {
            Some(SystemHighContrast::active_with_tone(Some(ThemeTone::Dark)))
        }
        "highcontrast" | "high-contrast" => {
            Some(SystemHighContrast::active_with_tone(Some(ThemeTone::Light)))
        }
        _ => None,
    }
}

/// Parses KDE Plasma `kdeglobals` INI text for `[General] ColorScheme=...` high-contrast schemes.
#[must_use]
pub fn parse_kde_globals_high_contrast(contents: &str) -> Option<SystemHighContrast> {
    let mut in_general = false;
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = line[1..line.len() - 1].trim();
            in_general = section.eq_ignore_ascii_case("General");
            continue;
        }
        if !in_general {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("ColorScheme") {
            continue;
        }
        let scheme = value.trim().to_ascii_lowercase();
        if scheme.contains("highcontrast") || scheme.contains("high contrast") {
            let preferred_tone =
                if scheme.contains("dark") || scheme.contains("inverse") || scheme.contains("black")
                {
                    Some(ThemeTone::Dark)
                } else if scheme.contains("light") || scheme.contains("white") {
                    Some(ThemeTone::Light)
                } else {
                    None
                };
            return Some(SystemHighContrast::active_with_tone(preferred_tone));
        }
        return Some(SystemHighContrast::inactive());
    }
    None
}

/// Detects the current operating system high-contrast accessibility state and updates the cache.
#[must_use]
pub fn detect_system_high_contrast() -> SystemHighContrast {
    let detected = {
        #[cfg(target_os = "windows")]
        {
            windows_impl::detect()
        }
        #[cfg(target_os = "macos")]
        {
            macos_impl::detect()
        }
        #[cfg(target_os = "linux")]
        {
            linux_impl::detect()
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            SystemHighContrast::inactive()
        }
    };
    store_cached_hc(detected);
    detected
}

/// Returns the cached OS high-contrast state without performing syscalls or subprocesses.
#[inline]
#[must_use]
pub fn cached_system_high_contrast() -> SystemHighContrast {
    let value = *hc_cache_slot().lock();
    match value {
        CachedHighContrast::Uninitialized => SystemHighContrast::inactive(),
        CachedHighContrast::Known(val) => val,
    }
}

/// Returns the cached OS high-contrast state when initialized, otherwise probes once and caches.
#[must_use]
pub fn detect_system_high_contrast_cached() -> SystemHighContrast {
    let value = *hc_cache_slot().lock();
    if let CachedHighContrast::Known(val) = value {
        return val;
    }
    detect_system_high_contrast()
}

/// Refreshes and returns the cached OS high-contrast state (intended for background tasks).
#[inline]
#[must_use]
pub fn refresh_system_high_contrast_cache() -> SystemHighContrast {
    detect_system_high_contrast()
}

/// Handle to a subscription on the process-wide background OS high-contrast change watcher.
///
/// Dropping this handle immediately unregisters this window's callback with zero blocking I/O.
pub struct SystemHighContrastWatcher {
    #[cfg(target_os = "windows")]
    inner: windows_impl::WatcherSubscription,
    #[cfg(not(target_os = "windows"))]
    _inert: (),
}

impl SystemHighContrastWatcher {
    /// Returns `true` when the event-driven OS high-contrast watcher thread is actively running.
    #[inline]
    #[allow(
        clippy::unused_self,
        reason = "self is used on Windows to query the active watcher hub; inert stub on other platforms"
    )]
    pub fn is_active(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            self.inner.is_active()
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    }
}

impl fmt::Debug for SystemHighContrastWatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SystemHighContrastWatcher")
            .field("active", &self.is_active())
            .finish()
    }
}

/// Subscribes `on_change` to a non-blocking, process-wide event-driven OS high-contrast watcher.
pub fn spawn_system_high_contrast_watcher<F>(on_change: F) -> SystemHighContrastWatcher
where
    F: FnMut(SystemHighContrast) + Send + 'static,
{
    #[cfg(target_os = "windows")]
    {
        SystemHighContrastWatcher {
            inner: windows_impl::subscribe(on_change),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = on_change;
        SystemHighContrastWatcher { _inert: () }
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::{parse_windows_high_contrast, store_cached_hc};
    use parking_lot::Mutex;
    use pawsh_core::SystemHighContrast;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, OnceLock};
    use std::thread;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_SUCCESS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0,
        WAIT_TIMEOUT, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::HBRUSH;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_QUERY_VALUE, REG_NOTIFY_CHANGE_LAST_SET,
        RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW,
    };
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
        GetWindowLongPtrW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
        RegisterClassExW, SetWindowLongPtrW, TranslateMessage, WINDOW_EX_STYLE, WM_SETTINGCHANGE,
        WM_SYSCOLORCHANGE, WM_THEMECHANGED, WNDCLASSEXW, WS_OVERLAPPED,
    };
    use windows::core::{PCWSTR, w};

    const SPI_GETHIGHCONTRAST: u32 = 0x0042;
    const COLOR_WINDOW: i32 = 5;
    const HC_SUBKEY: PCWSTR = w!(r"Control Panel\Accessibility\HighContrast");
    const WATCHER_CLASS_NAME: PCWSTR = w!("PawshSystemHighContrastWatcherWindow");
    const WATCHER_WINDOW_TITLE: PCWSTR = w!("PawshSystemHighContrastWatcher");

    const RECHECK_DELAY_FIRST: Duration = Duration::from_millis(150);
    const RECHECK_DELAY_SECOND: Duration = Duration::from_millis(500);
    const MAX_RECHECK_WAIT_MS: u32 = 60_000;

    static WINDOW_CLASS_REGISTERED: OnceLock<bool> = OnceLock::new();

    #[repr(C)]
    struct HighContrastW {
        cb_size: u32,
        dw_flags: u32,
        lpsz_default_scheme: *mut u16,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *mut c_void,
            f_win_ini: u32,
        ) -> i32;
        fn GetSysColor(n_index: i32) -> u32;
    }

    pub(super) fn detect() -> SystemHighContrast {
        let cb_size = u32::try_from(size_of::<HighContrastW>()).unwrap_or(0);
        let mut hc = HighContrastW {
            cb_size,
            dw_flags: 0,
            lpsz_default_scheme: std::ptr::null_mut(),
        };
        // SAFETY: `hc` is a properly sized, initialized `HIGHCONTRASTW` out-parameter for
        // `SPI_GETHIGHCONTRAST`; `lpsz_default_scheme` is never dereferenced.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                cb_size,
                (&raw mut hc).cast::<c_void>(),
                0,
            )
        };
        if ok == 0 {
            return SystemHighContrast::inactive();
        }
        // SAFETY: `GetSysColor` takes a constant Win32 color index and returns a `COLORREF`.
        let window_color = unsafe { GetSysColor(COLOR_WINDOW) };
        parse_windows_high_contrast(hc.dw_flags, Some(window_color))
    }

    struct OwnedEvent(HANDLE);

    impl OwnedEvent {
        fn new_auto_reset() -> Option<Self> {
            // SAFETY: Creating an unnamed auto-reset Win32 event with default security.
            unsafe { CreateEventW(None, false, false, None) }
                .ok()
                .map(Self)
        }

        const fn raw(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for OwnedEvent {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                // SAFETY: `self.0` is exclusively owned by this `OwnedEvent`.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    // SAFETY: Win32 event handles may be signaled/waited on across threads.
    unsafe impl Send for OwnedEvent {}
    // SAFETY: `SetEvent` is thread-safe on valid Win32 event handles.
    unsafe impl Sync for OwnedEvent {}

    struct OwnedRegKey(HKEY);

    impl Drop for OwnedRegKey {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                // SAFETY: `self.0` is an exclusively owned valid Win32 registry key handle.
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    struct RegWatch {
        // Declare `event` BEFORE `key` so `RegCloseKey` runs before `CloseHandle`.
        event: OwnedEvent,
        key: OwnedRegKey,
    }

    impl RegWatch {
        fn open(subkey: PCWSTR) -> Option<Self> {
            let mut hkey = HKEY::default();
            // SAFETY: `subkey` is a static null-terminated UTF-16 string; `hkey` is a valid out-ref.
            let status = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    subkey,
                    None,
                    KEY_NOTIFY | KEY_QUERY_VALUE,
                    &raw mut hkey,
                )
            };
            if status != ERROR_SUCCESS || hkey.is_invalid() {
                return None;
            }
            let key = OwnedRegKey(hkey);
            let event = OwnedEvent::new_auto_reset()?;
            let watch = Self { event, key };
            if watch.arm() { Some(watch) } else { None }
        }

        fn arm(&self) -> bool {
            // SAFETY: Both `self.key.0` and `self.event.raw()` are valid open handles.
            unsafe {
                RegNotifyChangeKeyValue(
                    self.key.0,
                    false,
                    REG_NOTIFY_CHANGE_LAST_SET,
                    Some(self.event.raw()),
                    true,
                ) == ERROR_SUCCESS
            }
        }
    }

    fn lparam_matches_hc_setting(lparam: LPARAM) -> bool {
        if lparam.0 == 0 {
            return true;
        }
        let ptr = lparam.0 as *const u16;
        let mut len = 0usize;
        while len < 64 {
            // SAFETY: For `WM_SETTINGCHANGE` with non-null `lparam`, Windows supplies a
            // null-terminated UTF-16 string pointer. Bound the scan to 64 code units.
            let ch = unsafe { *ptr.add(len) };
            if ch == 0 {
                break;
            }
            len += 1;
        }
        if len == 0 || len == 64 {
            return false;
        }
        // SAFETY: `len` code units were verified readable above.
        let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
        let matches_ascii = |expected: &str| {
            slice.len() == expected.len()
                && slice.iter().zip(expected.bytes()).all(|(&cu, b)| {
                    u8::try_from(cu).is_ok_and(|c| c.is_ascii() && c.eq_ignore_ascii_case(&b))
                })
        };
        matches_ascii("HighContrast")
            || matches_ascii("ImmersiveColorSet")
            || matches_ascii("WindowsThemeElement")
    }

    unsafe extern "system" fn watcher_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let should_signal = match msg {
            WM_SYSCOLORCHANGE | WM_THEMECHANGED => true,
            WM_SETTINGCHANGE => lparam_matches_hc_setting(lparam),
            _ => false,
        };
        if should_signal {
            // SAFETY: `GWLP_USERDATA` holds a valid `HANDLE` until `DestroyWindow` clears it.
            let raw_event = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            if raw_event != 0 {
                let handle = HANDLE(raw_event as *mut c_void);
                // SAFETY: `handle` is valid whenever `GWLP_USERDATA != 0`.
                unsafe {
                    let _ = SetEvent(handle);
                }
            }
        }
        // SAFETY: Forward all messages to the default Win32 window procedure.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn ensure_window_class(hinstance: HINSTANCE) -> bool {
        *WINDOW_CLASS_REGISTERED.get_or_init(|| {
            let wc = WNDCLASSEXW {
                cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or(0),
                lpfnWndProc: Some(watcher_wnd_proc),
                hInstance: hinstance,
                hbrBackground: HBRUSH::default(),
                lpszClassName: WATCHER_CLASS_NAME,
                ..Default::default()
            };
            // SAFETY: `wc` is fully initialized with a static class name and `extern "system"` wndproc.
            unsafe { RegisterClassExW(&raw const wc) != 0 }
        })
    }

    fn create_hidden_broadcast_window(notify_event: HANDLE) -> Option<HWND> {
        // SAFETY: `None` retrieves the current process module handle.
        let module = unsafe { GetModuleHandleW(None) }.ok()?;
        let hinstance = HINSTANCE(module.0);
        if !ensure_window_class(hinstance) {
            return None;
        }
        // SAFETY: Hidden top-level window receives `HWND_BROADCAST` messages such as `WM_SETTINGCHANGE`.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WATCHER_CLASS_NAME,
                WATCHER_WINDOW_TITLE,
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .ok()?;
        // SAFETY: Associates `notify_event` with `hwnd`; cleared before `DestroyWindow`.
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, notify_event.0 as isize);
        }
        Some(hwnd)
    }

    fn schedule_rechecks(rechecks: &mut [Option<Instant>; 2]) {
        let now = Instant::now();
        rechecks[0] = Some(now + RECHECK_DELAY_FIRST);
        rechecks[1] = Some(now + RECHECK_DELAY_SECOND);
    }

    fn compute_timeout_ms(rechecks: &[Option<Instant>; 2]) -> u32 {
        let Some(earliest) = rechecks.iter().filter_map(|&t| t).min() else {
            return INFINITE;
        };
        let remaining = earliest.saturating_duration_since(Instant::now());
        u32::try_from(remaining.as_millis())
            .unwrap_or(MAX_RECHECK_WAIT_MS)
            .min(MAX_RECHECK_WAIT_MS)
    }

    type HcSubscriber = Box<dyn FnMut(SystemHighContrast) + Send + 'static>;

    struct HcWatcherHub {
        subscribers: Mutex<Vec<(u64, HcSubscriber)>>,
        next_id: AtomicU64,
        active: AtomicBool,
    }

    impl HcWatcherHub {
        fn new() -> Self {
            Self {
                subscribers: Mutex::new(Vec::new()),
                next_id: AtomicU64::new(1),
                active: AtomicBool::new(false),
            }
        }

        fn emit(&self, next: SystemHighContrast) {
            store_cached_hc(next);
            let mut subs = self.subscribers.lock();
            for (_, cb) in subs.iter_mut() {
                cb(next);
            }
        }

        fn add_subscriber(&self, cb: HcSubscriber) -> u64 {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            self.subscribers.lock().push((id, cb));
            id
        }

        fn remove_subscriber(&self, id: u64) {
            self.subscribers.lock().retain(|(sub_id, _)| *sub_id != id);
        }
    }

    static SINGLETON_HUB: OnceLock<Arc<HcWatcherHub>> = OnceLock::new();

    fn check_and_emit(last: &mut SystemHighContrast, hub: &HcWatcherHub) {
        let next = detect();
        if next != *last {
            *last = next;
            hub.emit(next);
        }
    }

    fn run_watcher_loop(hub: &HcWatcherHub) {
        let Some(notify_event) = OwnedEvent::new_auto_reset() else {
            hub.active.store(false, Ordering::Release);
            return;
        };

        let mut hwnd = create_hidden_broadcast_window(notify_event.raw());
        let mut reg_watch = RegWatch::open(HC_SUBKEY);
        if hwnd.is_none() && reg_watch.is_none() {
            hub.active.store(false, Ordering::Release);
            return;
        }

        let mut last = detect();
        store_cached_hc(last);
        let mut rechecks: [Option<Instant>; 2] = [None, None];
        let mut wait_handles = Vec::with_capacity(2);

        loop {
            wait_handles.clear();
            wait_handles.push(notify_event.raw());
            if let Some(ref rw) = reg_watch {
                wait_handles.push(rw.event.raw());
            }

            let timeout_ms = compute_timeout_ms(&rechecks);
            // SAFETY: Every handle in `wait_handles` stays valid for the duration of this wait.
            let wait = unsafe {
                MsgWaitForMultipleObjects(Some(&wait_handles), false, timeout_ms, QS_ALLINPUT)
            };

            let base = WAIT_OBJECT_0.0;
            let count = u32::try_from(wait_handles.len()).unwrap_or(u32::MAX);

            if wait.0 == base {
                check_and_emit(&mut last, hub);
                schedule_rechecks(&mut rechecks);
            } else if wait.0 > base && wait.0 < base + count {
                if let Some(ref rw) = reg_watch
                    && !rw.arm()
                {
                    reg_watch = None;
                }
                check_and_emit(&mut last, hub);
                schedule_rechecks(&mut rechecks);
            } else if wait.0 == base + count {
                let mut msg = MSG::default();
                // SAFETY: Drains queued messages for the hidden broadcast window without blocking.
                unsafe {
                    while PeekMessageW(&raw mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&raw const msg);
                        DispatchMessageW(&raw const msg);
                    }
                }
            } else if wait == WAIT_TIMEOUT {
                let now = Instant::now();
                for slot in &mut rechecks {
                    if slot.is_some_and(|deadline| deadline <= now) {
                        *slot = None;
                    }
                }
                check_and_emit(&mut last, hub);
            } else {
                tracing::debug!(
                    wait = wait.0,
                    "high-contrast watcher MsgWaitForMultipleObjects returned unexpected status"
                );
                break;
            }
        }

        hub.active.store(false, Ordering::Release);
        if let Some(h) = hwnd.take() {
            // SAFETY: `h` was created on this thread and `notify_event` is still alive.
            unsafe {
                let _ = SetWindowLongPtrW(h, GWLP_USERDATA, 0);
                let _ = DestroyWindow(h);
            }
        }
        drop(reg_watch);
    }

    fn get_or_spawn_hub() -> &'static Arc<HcWatcherHub> {
        SINGLETON_HUB.get_or_init(|| {
            let hub = Arc::new(HcWatcherHub::new());
            hub.active.store(true, Ordering::Release);
            let bg_hub = Arc::clone(&hub);
            if let Err(err) = thread::Builder::new()
                .name("pawsh-hc-watcher".to_string())
                .spawn(move || {
                    run_watcher_loop(&bg_hub);
                })
            {
                tracing::debug!(%err, "failed to spawn system high-contrast watcher thread");
                hub.active.store(false, Ordering::Release);
            }
            hub
        })
    }

    pub(super) struct WatcherSubscription {
        id: u64,
        hub: Arc<HcWatcherHub>,
    }

    impl WatcherSubscription {
        #[inline]
        pub(super) fn is_active(&self) -> bool {
            self.hub.active.load(Ordering::Acquire)
        }
    }

    impl Drop for WatcherSubscription {
        fn drop(&mut self) {
            self.hub.remove_subscriber(self.id);
        }
    }

    pub(super) fn subscribe<F>(on_change: F) -> WatcherSubscription
    where
        F: FnMut(SystemHighContrast) + Send + 'static,
    {
        let hub = Arc::clone(get_or_spawn_hub());
        let id = hub.add_subscriber(Box::new(on_change));
        WatcherSubscription { id, hub }
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::parse_macos_increase_contrast;
    use pawsh_core::SystemHighContrast;
    use std::ffi::{c_char, c_void};
    use std::process::Command;

    type ObjcId = *mut c_void;
    type ObjcSel = *mut c_void;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> ObjcId;
        fn sel_registerName(name: *const c_char) -> ObjcSel;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    struct AutoreleasePool(*mut c_void);

    impl AutoreleasePool {
        fn push() -> Self {
            // SAFETY: Paired with `objc_autoreleasePoolPop` in `Drop`.
            Self(unsafe { objc_autoreleasePoolPush() })
        }
    }

    impl Drop for AutoreleasePool {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: Pops the autorelease pool pushed on this thread.
                unsafe {
                    objc_autoreleasePoolPop(self.0);
                }
            }
        }
    }

    fn detect_via_ns_workspace() -> Option<bool> {
        let _pool = AutoreleasePool::push();
        // SAFETY: Queries `[[NSWorkspace sharedWorkspace] accessibilityDisplayShouldIncreaseContrast]`.
        unsafe {
            let cls = objc_getClass(c"NSWorkspace".as_ptr());
            if cls.is_null() {
                return None;
            }
            let raw_send: unsafe extern "C" fn() = objc_msgSend;
            let send_id = std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId,
            >(raw_send);
            let workspace = send_id(cls, sel_registerName(c"sharedWorkspace".as_ptr()));
            if workspace.is_null() {
                return None;
            }
            let target_sel =
                sel_registerName(c"accessibilityDisplayShouldIncreaseContrast".as_ptr());
            let responds_sel = sel_registerName(c"respondsToSelector:".as_ptr());
            let send_responds = std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel, ObjcSel) -> i8,
            >(raw_send);
            if send_responds(workspace, responds_sel, target_sel) == 0 {
                return None;
            }
            let send_bool = std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> i8,
            >(raw_send);
            Some(send_bool(workspace, target_sel) != 0)
        }
    }

    pub(super) fn detect() -> SystemHighContrast {
        if let Some(active) = detect_via_ns_workspace() {
            return if active {
                SystemHighContrast::active_with_tone(None)
            } else {
                SystemHighContrast::inactive()
            };
        }
        let output = Command::new("defaults")
            .args(["read", "com.apple.universalaccess", "increaseContrast"])
            .output()
            .ok();
        if let Some(out) = output
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if parse_macos_increase_contrast(&text) {
                return SystemHighContrast::active_with_tone(None);
            }
        }
        SystemHighContrast::inactive()
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::{
        parse_gnome_gtk_theme_high_contrast, parse_gnome_high_contrast,
        parse_kde_globals_high_contrast, parse_xdg_portal_contrast,
    };
    use pawsh_core::SystemHighContrast;
    use std::path::PathBuf;
    use std::process::Command;

    fn detect_xdg_portal() -> Option<bool> {
        let output = Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.freedesktop.portal.Desktop",
                "--object-path",
                "/org/freedesktop/portal/desktop",
                "--method",
                "org.freedesktop.portal.Settings.Read",
                "org.freedesktop.appearance",
                "contrast",
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        parse_xdg_portal_contrast(&text)
    }

    fn detect_gnome_a11y() -> Option<bool> {
        let output = Command::new("gsettings")
            .args(["get", "org.gnome.desktop.a11y.interface", "high-contrast"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        parse_gnome_high_contrast(&text)
    }

    fn detect_gnome_gtk_theme() -> Option<SystemHighContrast> {
        let output = Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "gtk-theme"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        parse_gnome_gtk_theme_high_contrast(&text)
    }

    fn detect_kde() -> Option<SystemHighContrast> {
        let config_dir = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|h| PathBuf::from(h).join(".config"))
            })?;
        let contents = std::fs::read_to_string(config_dir.join("kdeglobals")).ok()?;
        parse_kde_globals_high_contrast(&contents)
    }

    pub(super) fn detect() -> SystemHighContrast {
        if let Some(true) = detect_xdg_portal() {
            return detect_gnome_gtk_theme()
                .or_else(detect_kde)
                .filter(|s| s.active)
                .unwrap_or_else(|| SystemHighContrast::active_with_tone(None));
        }
        if let Some(true) = detect_gnome_a11y() {
            return detect_gnome_gtk_theme()
                .filter(|s| s.active)
                .unwrap_or_else(|| SystemHighContrast::active_with_tone(None));
        }
        if let Some(hc) = detect_gnome_gtk_theme() {
            return hc;
        }
        if let Some(hc) = detect_kde() {
            return hc;
        }
        SystemHighContrast::inactive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_windows_high_contrast_decodes_flags_and_window_colorref() {
        assert_eq!(
            parse_windows_high_contrast(0, Some(0x0000_0000)),
            SystemHighContrast::inactive()
        );
        assert_eq!(
            parse_windows_high_contrast(WINDOWS_HCF_HIGHCONTRASTON, Some(0x0000_0000)),
            SystemHighContrast::active_with_tone(Some(ThemeTone::Dark))
        );
        assert_eq!(
            parse_windows_high_contrast(WINDOWS_HCF_HIGHCONTRASTON, Some(0x00FF_FFFF)),
            SystemHighContrast::active_with_tone(Some(ThemeTone::Light))
        );
        assert_eq!(
            parse_windows_high_contrast(WINDOWS_HCF_HIGHCONTRASTON, None),
            SystemHighContrast::active_with_tone(None)
        );
    }

    #[test]
    fn parse_macos_and_linux_high_contrast_formats() {
        assert!(parse_macos_increase_contrast("1\n"));
        assert!(parse_macos_increase_contrast("TRUE"));
        assert!(!parse_macos_increase_contrast("0\n"));

        assert_eq!(parse_xdg_portal_contrast("(<uint32 1>,)\n"), Some(true));
        assert_eq!(parse_xdg_portal_contrast("(<uint32 0>,)\n"), Some(false));
        assert_eq!(parse_xdg_portal_contrast("(<uint32 2>,)\n"), None);
        assert_eq!(parse_xdg_portal_contrast("invalid"), None);

        assert_eq!(parse_gnome_high_contrast("true\n"), Some(true));
        assert_eq!(parse_gnome_high_contrast("false"), Some(false));
        assert_eq!(parse_gnome_high_contrast("maybe"), None);

        assert_eq!(
            parse_gnome_gtk_theme_high_contrast("'HighContrastInverse'\n"),
            Some(SystemHighContrast::active_with_tone(Some(ThemeTone::Dark)))
        );
        assert_eq!(
            parse_gnome_gtk_theme_high_contrast("'HighContrast'"),
            Some(SystemHighContrast::active_with_tone(Some(ThemeTone::Light)))
        );
        assert_eq!(parse_gnome_gtk_theme_high_contrast("'Adwaita'"), None);

        let kde_dark = "[General]\nColorScheme=BreezeHighContrastDark\n";
        assert_eq!(
            parse_kde_globals_high_contrast(kde_dark),
            Some(SystemHighContrast::active_with_tone(Some(ThemeTone::Dark)))
        );
        let kde_light = "[General]\nColorScheme=HighContrastLight\n";
        assert_eq!(
            parse_kde_globals_high_contrast(kde_light),
            Some(SystemHighContrast::active_with_tone(Some(ThemeTone::Light)))
        );
        let kde_normal = "[General]\nColorScheme=BreezeDark\n";
        assert_eq!(
            parse_kde_globals_high_contrast(kde_normal),
            Some(SystemHighContrast::inactive())
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_detect_high_contrast_and_watcher_drop_smoke_test() {
        let state = detect_system_high_contrast();
        assert_eq!(detect_system_high_contrast_cached(), state);
        assert_eq!(cached_system_high_contrast(), state);

        let start = std::time::Instant::now();
        let watcher = spawn_system_high_contrast_watcher(|_| {});
        assert!(watcher.is_active());
        drop(watcher);
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }
}
