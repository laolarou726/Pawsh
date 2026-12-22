//! Cross-platform OS system accent color detection and event-driven change monitoring.
//!
//! - **Windows**: Queries WinRT `Windows.UI.ViewManagement.UISettings::GetColorValue(Accent)`
//!   first (authoritative in Windows 10/11 for both manual and Automatic wallpaper-derived accent
//!   colors and under restricted permissions), falling back to
//!   `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Accent\AccentPalette` (entry 3),
//!   `Explorer\Accent\AccentColorMenu`, `HKCU\Software\Microsoft\Windows\DWM\AccentColor`,
//!   `DWM\ColorizationColor`, and `dwmapi::DwmGetColorizationColor`. Live changes are observed on
//!   a dedicated STA thread combining WinRT `UISettings::ColorValuesChanged`, a hidden top-level
//!   Win32 listener for `WM_SETTINGCHANGE` / `WM_DWMCOLORIZATIONCOLORCHANGED` / `WM_THEMECHANGED` /
//!   `WM_SYSCOLORCHANGE`, and `RegNotifyChangeKeyValue` on `Explorer\Accent`, `DWM`, and
//!   `Control Panel\Desktop` (0% idle CPU, settled re-checks for multi-step Automatic updates,
//!   clean stop on drop).
//! - **macOS**: Reads `defaults read -g AppleAccentColor` (`-1..=6`), defaulting to macOS Blue
//!   (`#007AFF`) when unset or set to Multicolor.
//! - **Linux**: Checks GNOME `gsettings get org.gnome.desktop.interface accent-color`, KDE
//!   Plasma `kdeglobals` (`[General] AccentColor=r,g,b`), and XDG Desktop Portal
//!   `org.freedesktop.appearance accent-color` via `gdbus`.

use parking_lot::Mutex;
use pawsh_core::RgbColor;
use std::fmt;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CachedAccent {
    Uninitialized,
    Known(Option<RgbColor>),
}

/// Process-wide cache of the most recently observed OS system accent color.
static CACHED_SYSTEM_ACCENT: OnceLock<Mutex<CachedAccent>> = OnceLock::new();

#[inline]
fn accent_cache_slot() -> &'static Mutex<CachedAccent> {
    CACHED_SYSTEM_ACCENT.get_or_init(|| Mutex::new(CachedAccent::Uninitialized))
}

#[inline]
fn store_cached_accent(val: Option<RgbColor>) {
    *accent_cache_slot().lock() = CachedAccent::Known(val);
}

/// Default macOS system accent color (Apple System Blue `#007AFF`), used when
/// `AppleAccentColor` is unset or configured as Multicolor.
pub const MACOS_DEFAULT_ACCENT: RgbColor = RgbColor::from_u32(0x007AFF);

/// Decodes a Windows DWM `AccentColor` `REG_DWORD` packed as `0xAABBGGRR` into an [`RgbColor`].
#[inline]
pub const fn parse_windows_abgr_accent(abgr: u32) -> RgbColor {
    RgbColor::new(
        (abgr & 0xFF) as u8,
        ((abgr >> 8) & 0xFF) as u8,
        ((abgr >> 16) & 0xFF) as u8,
    )
}

/// Decodes a Windows DWM `ColorizationColor` / `DwmGetColorizationColor` `DWORD` packed as
/// `0xAARRGGBB` into an [`RgbColor`].
#[inline]
pub const fn parse_windows_argb_colorization(argb: u32) -> RgbColor {
    RgbColor::new(
        ((argb >> 16) & 0xFF) as u8,
        ((argb >> 8) & 0xFF) as u8,
        (argb & 0xFF) as u8,
    )
}

/// Decodes Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Accent\AccentPalette`
/// `REG_BINARY` data (8 packed `[R, G, B, A]` entries where index `3`, bytes `12..15`, matches
/// `UIColorType::Accent`).
pub fn parse_windows_accent_palette(bytes: &[u8]) -> Option<RgbColor> {
    if bytes.len() < 16 || bytes[..16].iter().all(|&b| b == 0) {
        return None;
    }
    Some(RgbColor::new(bytes[12], bytes[13], bytes[14]))
}

/// Maps a macOS `AppleAccentColor` user-defaults integer (`-1..=6`) to Apple's official
/// accent [`RgbColor`].
///
/// Mapping:
/// - `-1` -> Graphite (`#8E8E93`)
/// - `0`  -> Red (`#FF3B30`)
/// - `1`  -> Orange (`#FF9500`)
/// - `2`  -> Yellow (`#FFCC00`)
/// - `3`  -> Green (`#34C759`)
/// - `4`  -> Blue (`#007AFF`)
/// - `5`  -> Purple (`#AF52DE`)
/// - `6`  -> Pink (`#FF2D55`)
pub fn parse_macos_accent_id(raw: &str) -> Option<RgbColor> {
    let id = raw.trim().parse::<i32>().ok()?;
    let hex = match id {
        -1 => 0x8E8E93,
        0 => 0xFF3B30,
        1 => 0xFF9500,
        2 => 0xFFCC00,
        3 => 0x34C759,
        4 => 0x007AFF,
        5 => 0xAF52DE,
        6 => 0xFF2D55,
        _ => return None,
    };
    Some(RgbColor::from_u32(hex))
}

/// Parses a GNOME / Ubuntu `gsettings get org.gnome.desktop.interface accent-color` value
/// (e.g. `'blue'`, `'teal'`, `'orange'`, `'yaru'`) into an [`RgbColor`].
pub fn parse_gnome_accent_name(raw: &str) -> Option<RgbColor> {
    let normalized = raw
        .trim()
        .trim_matches(|ch| ch == '\'' || ch == '"')
        .trim()
        .to_ascii_lowercase();
    let hex = match normalized.as_str() {
        // GNOME 47+ official Libadwaita accent palette
        "blue" | "default" => 0x3584E4,
        "teal" => 0x2190A4,
        "green" => 0x3A944A,
        "yellow" => 0xC88800,
        "orange" => 0xED5B00,
        "red" => 0xE62D42,
        "pink" => 0xD56199,
        "purple" => 0x9141AC,
        "slate" => 0x6F8396,
        // Ubuntu Yaru desktop accent extensions
        "ubuntu" | "yaru" => 0xE95420,
        "bark" => 0x787859,
        "sage" => 0x657B69,
        "olive" => 0x4B8501,
        "viridian" => 0x03875B,
        "prussiangreen" => 0x308280,
        "magenta" => 0xB34CB3,
        "wartybrown" => 0xB39169,
        _ => return None,
    };
    Some(RgbColor::from_u32(hex))
}

/// Parses KDE Plasma's `kdeglobals` INI text for `[General] AccentColor=r,g,b` (or `#RRGGBB`).
pub fn parse_kde_globals_accent(contents: &str) -> Option<RgbColor> {
    let mut in_general_or_root = true;

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = line[1..line.len() - 1].trim();
            in_general_or_root = section.eq_ignore_ascii_case("General");
            continue;
        }
        if !in_general_or_root {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("AccentColor") {
            continue;
        }
        let val = value.trim();
        if val.is_empty() {
            return None;
        }
        if val.starts_with('#') {
            return RgbColor::from_hex(val).ok();
        }
        let mut parts = val.split(',');
        let r = parts.next()?.trim().parse::<u8>().ok()?;
        let g = parts.next()?.trim().parse::<u8>().ok()?;
        let b = parts.next()?.trim().parse::<u8>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        return Some(RgbColor::new(r, g, b));
    }

    None
}

/// Parses XDG Desktop Portal `org.freedesktop.appearance` `accent-color` tuple output from
/// `gdbus` (e.g. `(<(0.207843, 0.517647, 0.894118)>,)`).
pub fn parse_xdg_portal_accent(raw: &str) -> Option<RgbColor> {
    let end = raw.find(')')?;
    let start = raw[..end].rfind('(')?;
    let inner = &raw[start + 1..end];
    let mut parts = inner.split(',');
    let parse_chan = |s: &str| -> Option<u8> {
        let v = s.trim().parse::<f64>().ok()?;
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return None;
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "v is verified finite and in 0.0..=1.0 so (v * 255.0).round() is in 0..=255"
        )]
        let chan = (v * 255.0).round() as u8;
        Some(chan)
    };
    let r = parse_chan(parts.next()?)?;
    let g = parse_chan(parts.next()?)?;
    let b = parse_chan(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some(RgbColor::new(r, g, b))
}

/// Detects the current operating system accent color, or returns `None` when unavailable.
///
/// Updates the process-wide cache read by [`cached_system_accent`] / [`detect_system_accent_cached`].
#[allow(
    clippy::unnecessary_wraps,
    reason = "returns Option across platforms where accent detection may be unavailable; macOS always yields Some"
)]
pub fn detect_system_accent() -> Option<RgbColor> {
    let detected = {
        #[cfg(target_os = "windows")]
        {
            windows_impl::detect()
        }
        #[cfg(target_os = "macos")]
        {
            Some(macos_impl::detect())
        }
        #[cfg(target_os = "linux")]
        {
            linux_impl::detect()
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            None
        }
    };
    store_cached_accent(detected);
    detected
}

/// Returns the cached OS system accent color without performing any syscalls or spawning
/// subprocesses (`None` if no probe or watcher has populated the cache yet).
#[inline]
#[must_use]
pub fn cached_system_accent() -> Option<RgbColor> {
    let cached = *accent_cache_slot().lock();
    match cached {
        CachedAccent::Uninitialized => None,
        CachedAccent::Known(val) => val,
    }
}

/// Returns the cached OS system accent color when already populated, otherwise performs one
/// synchronous detection via [`detect_system_accent`] and caches the result.
#[must_use]
pub fn detect_system_accent_cached() -> Option<RgbColor> {
    let cached = *accent_cache_slot().lock();
    if let CachedAccent::Known(val) = cached {
        return val;
    }
    detect_system_accent()
}

/// Refreshes and returns the cached OS system accent color (intended for background tasks).
#[inline]
#[must_use]
pub fn refresh_system_accent_cache() -> Option<RgbColor> {
    detect_system_accent()
}

/// Handle to a subscription on the process-wide background OS accent-color change watcher.
///
/// Dropping this handle immediately unregisters this window's callback with zero blocking I/O
/// or thread joins.
pub struct SystemAccentWatcher {
    #[cfg(target_os = "windows")]
    inner: windows_impl::WatcherSubscription,
    #[cfg(not(target_os = "windows"))]
    _inert: (),
}

impl SystemAccentWatcher {
    /// Returns `true` when the process-wide event-driven OS accent watcher thread is actively running.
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

impl fmt::Debug for SystemAccentWatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SystemAccentWatcher")
            .field("active", &self.is_active())
            .finish()
    }
}

/// Subscribes `on_change` to a non-blocking, process-wide event-driven OS system accent watcher.
///
/// - On **Windows**, lazily spawns **at most one** daemon STA thread per process (never blocks
///   the UI thread waiting for COM/WinRT initialization!) listening to WinRT
///   `UISettings::ColorValuesChanged`, top-level `WM_SETTINGCHANGE` /
///   `WM_DWMCOLORIZATIONCOLORCHANGED` / `WM_THEMECHANGED` / `WM_SYSCOLORCHANGE` broadcasts, and
///   `RegNotifyChangeKeyValue` on `Explorer\Accent`, `DWM`, and `Control Panel\Desktop` at 0% idle
///   CPU, fanning out changes to all active windows. Dropping the returned [`SystemAccentWatcher`]
///   unregisters the callback instantaneously without blocking.
/// - On **macOS** and **Linux**, returns an inert handle (callers refresh asynchronously via
///   [`refresh_system_accent_cache`] on window appearance / activation events).
pub fn spawn_system_accent_watcher<F>(on_change: F) -> SystemAccentWatcher
where
    F: FnMut(Option<RgbColor>) + Send + 'static,
{
    #[cfg(target_os = "windows")]
    {
        SystemAccentWatcher {
            inner: windows_impl::subscribe(on_change),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = on_change;
        SystemAccentWatcher { _inert: () }
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::{
        parse_windows_abgr_accent, parse_windows_accent_palette, parse_windows_argb_colorization,
        store_cached_accent,
    };
    use parking_lot::Mutex;
    use pawsh_core::RgbColor;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, OnceLock};
    use std::thread;
    use std::time::{Duration, Instant};
    use windows::Foundation::TypedEventHandler;
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_SUCCESS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RPC_E_CHANGED_MODE,
        S_FALSE, S_OK, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
    };
    use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
    use windows::Win32::Graphics::Gdi::HBRUSH;
    use windows::Win32::System::Com::{
        COINIT, COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_QUERY_VALUE, REG_NOTIFY_CHANGE_LAST_SET,
        RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegCloseKey, RegGetValueW, RegNotifyChangeKeyValue,
        RegOpenKeyExW,
    };
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
        GetWindowLongPtrW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
        RegisterClassExW, SetWindowLongPtrW, TranslateMessage, WINDOW_EX_STYLE,
        WM_DWMCOLORIZATIONCOLORCHANGED, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_THEMECHANGED,
        WNDCLASSEXW, WS_OVERLAPPED,
    };
    use windows::core::{BOOL, IInspectable, PCWSTR, Ref, w};

    const EXPLORER_ACCENT_SUBKEY: PCWSTR =
        w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent");
    const DWM_SUBKEY: PCWSTR = w!(r"Software\Microsoft\Windows\DWM");
    const DESKTOP_SUBKEY: PCWSTR = w!(r"Control Panel\Desktop");
    const WATCHER_CLASS_NAME: PCWSTR = w!("PawshSystemAccentWatcherWindow");
    const WATCHER_WINDOW_TITLE: PCWSTR = w!("PawshSystemAccentWatcher");

    const RECHECK_DELAY_FIRST: Duration = Duration::from_millis(150);
    const RECHECK_DELAY_SECOND: Duration = Duration::from_millis(500);
    const MAX_RECHECK_WAIT_MS: u32 = 60_000;

    static WINDOW_CLASS_REGISTERED: OnceLock<bool> = OnceLock::new();

    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn enter(coinit: COINIT) -> Self {
            // SAFETY: Balanced with `CoUninitialize` in `Drop` only when initialization returned
            // `S_OK` or `S_FALSE`. `RPC_E_CHANGED_MODE` means COM is already initialized on this
            // thread in another apartment and remains usable without uninitializing.
            let hr = unsafe { CoInitializeEx(None, coinit) };
            let should_uninit = hr == S_OK || hr == S_FALSE;
            if !should_uninit && hr != RPC_E_CHANGED_MODE {
                tracing::debug!(?hr, "CoInitializeEx failed for system accent detection");
            }
            Self { should_uninit }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                // SAFETY: Paired with a successful `CoInitializeEx` on the same thread.
                unsafe {
                    CoUninitialize();
                }
            }
        }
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

        fn signal(&self) -> bool {
            // SAFETY: `self.0` is a valid Win32 event handle kept alive for the lifetime of `self`.
            unsafe { SetEvent(self.0) }.is_ok()
        }
    }

    impl Drop for OwnedEvent {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                // SAFETY: `self.0` is exclusively owned by this `OwnedEvent` (shared only via `Arc`).
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    // SAFETY: Win32 event kernel objects may be signaled and waited on from any thread; closing
    // is synchronized by `OwnedEvent`'s `Drop` (and `Arc` when shared across threads).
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
        // Declare `event` BEFORE `key` so Rust drops `key` first (`RegCloseKey` cancels any
        // pending `RegNotifyChangeKeyValue`) before closing `event`.
        event: OwnedEvent,
        key: OwnedRegKey,
        label: &'static str,
    }

    impl RegWatch {
        fn open(subkey: PCWSTR, label: &'static str) -> Option<Self> {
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
                tracing::debug!(
                    code = status.0,
                    key = label,
                    "failed to open registry key for accent watching"
                );
                return None;
            }
            let key = OwnedRegKey(hkey);
            let event = OwnedEvent::new_auto_reset()?;
            let watch = Self { event, key, label };
            if watch.arm() { Some(watch) } else { None }
        }

        fn arm(&self) -> bool {
            // SAFETY: Both `self.key.0` and `self.event.raw()` are valid open handles.
            let status = unsafe {
                RegNotifyChangeKeyValue(
                    self.key.0,
                    false,
                    REG_NOTIFY_CHANGE_LAST_SET,
                    Some(self.event.raw()),
                    true,
                )
            };
            if status == ERROR_SUCCESS {
                true
            } else {
                tracing::debug!(
                    code = status.0,
                    key = self.label,
                    "RegNotifyChangeKeyValue failed"
                );
                false
            }
        }
    }

    fn read_reg_dword(subkey: PCWSTR, value_name: PCWSTR) -> Option<u32> {
        let mut out: u32 = 0;
        let dword_size = u32::try_from(size_of::<u32>()).unwrap_or(4);
        let mut size = dword_size;
        // SAFETY: `subkey` and `value_name` are static null-terminated UTF-16 strings; `out` and
        // `size` are valid stack pointers with `size == size_of::<u32>()`.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey,
                value_name,
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut out).cast()),
                Some(&raw mut size),
            )
        };
        if status == ERROR_SUCCESS && size == dword_size {
            Some(out)
        } else {
            None
        }
    }

    fn read_reg_binary(subkey: PCWSTR, value_name: PCWSTR) -> Option<Vec<u8>> {
        let mut size: u32 = 0;
        // SAFETY: First call queries required byte length with `pvData = None`.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey,
                value_name,
                RRF_RT_REG_BINARY,
                None,
                None,
                Some(&raw mut size),
            )
        };
        if status != ERROR_SUCCESS || size == 0 || size > 4096 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        // SAFETY: `buf` is uniquely owned with capacity matching `size`.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey,
                value_name,
                RRF_RT_REG_BINARY,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&raw mut size),
            )
        };
        if status == ERROR_SUCCESS {
            buf.truncate(size as usize);
            Some(buf)
        } else {
            None
        }
    }

    fn detect_via_ui_settings() -> Option<RgbColor> {
        // Do NOT wrap with `CoInitializeEx`/`CoUninitialize`: `windows-core`'s `FactoryCache`
        // caches the agile `UISettings` activation factory process-wide and calls
        // `CoIncrementMTAUsage` automatically if COM is not yet initialized on the calling thread.
        // Calling `CoUninitialize` after `UISettings::new()` can unload the cached factory DLL
        // and cause an access violation on subsequent calls.
        let ui_settings = UISettings::new().ok()?;
        let color = ui_settings.GetColorValue(UIColorType::Accent).ok()?;
        if color.A == 0 && color.R == 0 && color.G == 0 && color.B == 0 {
            return None;
        }
        Some(RgbColor::new(color.R, color.G, color.B))
    }

    pub(super) fn detect() -> Option<RgbColor> {
        if let Some(accent) = detect_via_ui_settings() {
            return Some(accent);
        }
        if let Some(palette) = read_reg_binary(EXPLORER_ACCENT_SUBKEY, w!("AccentPalette"))
            .and_then(|bytes| parse_windows_accent_palette(&bytes))
        {
            return Some(palette);
        }
        if let Some(abgr) = read_reg_dword(EXPLORER_ACCENT_SUBKEY, w!("AccentColorMenu")) {
            return Some(parse_windows_abgr_accent(abgr));
        }
        if let Some(abgr) = read_reg_dword(DWM_SUBKEY, w!("AccentColor")) {
            return Some(parse_windows_abgr_accent(abgr));
        }
        if let Some(argb) = read_reg_dword(DWM_SUBKEY, w!("ColorizationColor")) {
            return Some(parse_windows_argb_colorization(argb));
        }
        let mut colorization: u32 = 0;
        let mut opaque_blend = BOOL(0);
        // SAFETY: Both pointers refer to valid initialized stack locals.
        if unsafe { DwmGetColorizationColor(&raw mut colorization, &raw mut opaque_blend) }.is_ok()
        {
            Some(parse_windows_argb_colorization(colorization))
        } else {
            None
        }
    }

    fn lparam_matches_accent_setting(lparam: LPARAM) -> bool {
        if lparam.0 == 0 {
            return true;
        }
        let ptr = lparam.0 as *const u16;
        let mut len = 0usize;
        while len < 64 {
            // SAFETY: For `WM_SETTINGCHANGE` with non-null `lparam`, Windows supplies a
            // null-terminated UTF-16 string pointer. Bounding the scan to 64 code units avoids
            // reading past unexpected payloads.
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
        matches_ascii("ImmersiveColorSet")
            || matches_ascii("WindowsThemeElement")
            || matches_ascii("ColorizationColor")
    }

    unsafe extern "system" fn watcher_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let should_signal = match msg {
            WM_DWMCOLORIZATIONCOLORCHANGED | WM_THEMECHANGED | WM_SYSCOLORCHANGE => true,
            WM_SETTINGCHANGE => lparam_matches_accent_setting(lparam),
            _ => false,
        };
        if should_signal {
            // SAFETY: `GWLP_USERDATA` stores a raw `HANDLE` for an `OwnedEvent` kept alive by the
            // owning thread until after `DestroyWindow` clears this slot to 0.
            let raw_event = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            if raw_event != 0 {
                let handle = HANDLE(raw_event as *mut std::ffi::c_void);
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
            let atom = unsafe { RegisterClassExW(&raw const wc) };
            if atom == 0 {
                tracing::debug!("RegisterClassExW failed for accent watcher window");
                false
            } else {
                true
            }
        })
    }

    fn create_hidden_broadcast_window(notify_event: HANDLE) -> Option<HWND> {
        // SAFETY: `None` retrieves the current process module handle.
        let module = unsafe { GetModuleHandleW(None) }.ok()?;
        let hinstance = HINSTANCE(module.0);
        if !ensure_window_class(hinstance) {
            return None;
        }
        // SAFETY: Creates a hidden top-level window (`hwndparent = None`, NOT `HWND_MESSAGE`, so
        // Windows delivers `HWND_BROADCAST` messages such as `WM_SETTINGCHANGE`).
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

    type AccentSubscriber = Box<dyn FnMut(Option<RgbColor>) + Send + 'static>;

    struct AccentWatcherHub {
        subscribers: Mutex<Vec<(u64, AccentSubscriber)>>,
        next_id: AtomicU64,
        active: AtomicBool,
    }

    impl AccentWatcherHub {
        fn new() -> Self {
            Self {
                subscribers: Mutex::new(Vec::new()),
                next_id: AtomicU64::new(1),
                active: AtomicBool::new(false),
            }
        }

        fn emit(&self, next: Option<RgbColor>) {
            store_cached_accent(next);
            let mut subs = self.subscribers.lock();
            for (_, cb) in subs.iter_mut() {
                cb(next);
            }
        }

        fn add_subscriber(&self, cb: AccentSubscriber) -> u64 {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            self.subscribers.lock().push((id, cb));
            id
        }

        fn remove_subscriber(&self, id: u64) {
            self.subscribers.lock().retain(|(sub_id, _)| *sub_id != id);
        }
    }

    static SINGLETON_HUB: OnceLock<Arc<AccentWatcherHub>> = OnceLock::new();

    fn check_and_emit(last_accent: &mut Option<RgbColor>, hub: &AccentWatcherHub) {
        let next = detect();
        if next != *last_accent {
            *last_accent = next;
            hub.emit(next);
        }
    }

    fn run_watcher_loop(hub: &AccentWatcherHub) {
        // STA apartment enables both WinRT `UISettings::ColorValuesChanged` callbacks and the
        // hidden Win32 top-level broadcast listener on the same message pump.
        let com_guard = ComGuard::enter(COINIT_APARTMENTTHREADED);

        let Some(notify_event) = OwnedEvent::new_auto_reset().map(Arc::new) else {
            hub.active.store(false, Ordering::Release);
            return;
        };

        let mut hwnd = create_hidden_broadcast_window(notify_event.raw());

        let mut ui_subscription: Option<(UISettings, i64)> = UISettings::new().ok().and_then(|s| {
            let ui_notify = Arc::clone(&notify_event);
            let handler = TypedEventHandler::<UISettings, IInspectable>::new(
                move |_sender: Ref<'_, UISettings>, _args: Ref<'_, IInspectable>| {
                    let _ = ui_notify.signal();
                    Ok(())
                },
            );
            match s.ColorValuesChanged(&handler) {
                Ok(token) => Some((s, token)),
                Err(err) => {
                    tracing::debug!(?err, "UISettings::ColorValuesChanged subscription failed");
                    None
                }
            }
        });

        let mut reg_watches: Vec<RegWatch> = [
            (EXPLORER_ACCENT_SUBKEY, r"Explorer\Accent"),
            (DWM_SUBKEY, "DWM"),
            (DESKTOP_SUBKEY, r"Control Panel\Desktop"),
        ]
        .into_iter()
        .filter_map(|(subkey, label)| RegWatch::open(subkey, label))
        .collect();

        let has_any_source = hwnd.is_some() || ui_subscription.is_some() || !reg_watches.is_empty();
        if !has_any_source {
            hub.active.store(false, Ordering::Release);
            return;
        }

        let mut last_accent = detect();
        store_cached_accent(last_accent);
        let mut rechecks: [Option<Instant>; 2] = [None, None];
        let mut wait_handles = Vec::with_capacity(1 + reg_watches.len());

        loop {
            wait_handles.clear();
            wait_handles.push(notify_event.raw());
            for rw in &reg_watches {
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
                check_and_emit(&mut last_accent, hub);
                schedule_rechecks(&mut rechecks);
            } else if wait.0 > base && wait.0 < base + count {
                let rw_idx = (wait.0 - base - 1) as usize;
                if !reg_watches[rw_idx].arm() {
                    reg_watches.remove(rw_idx);
                }
                check_and_emit(&mut last_accent, hub);
                schedule_rechecks(&mut rechecks);
            } else if wait.0 == base + count {
                let mut msg = MSG::default();
                // SAFETY: Drains all queued messages for this thread's hidden broadcast window and
                // WinRT STA apartment without blocking.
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
                check_and_emit(&mut last_accent, hub);
            } else {
                tracing::debug!(
                    wait = wait.0,
                    "MsgWaitForMultipleObjects returned unexpected status"
                );
                break;
            }
        }

        hub.active.store(false, Ordering::Release);

        // Strict teardown order: revoke WinRT event -> clear GWLP_USERDATA & destroy window ->
        // drop registry watches (`RegCloseKey` before closing event) -> uninitialize COM.
        if let Some((settings, token)) = ui_subscription.take() {
            let _ = settings.RemoveColorValuesChanged(token);
            drop(settings);
        }
        if let Some(h) = hwnd.take() {
            // SAFETY: `h` was created on this thread and `notify_event` is still alive.
            unsafe {
                let _ = SetWindowLongPtrW(h, GWLP_USERDATA, 0);
                let _ = DestroyWindow(h);
            }
        }
        reg_watches.clear();
        drop(com_guard);
    }

    fn get_or_spawn_hub() -> &'static Arc<AccentWatcherHub> {
        SINGLETON_HUB.get_or_init(|| {
            let hub = Arc::new(AccentWatcherHub::new());
            hub.active.store(true, Ordering::Release);
            let bg_hub = Arc::clone(&hub);
            if let Err(err) = thread::Builder::new()
                .name("pawsh-accent-watcher".to_string())
                .spawn(move || {
                    run_watcher_loop(&bg_hub);
                })
            {
                tracing::debug!(%err, "failed to spawn system accent watcher thread");
                hub.active.store(false, Ordering::Release);
            }
            hub
        })
    }

    pub(super) struct WatcherSubscription {
        id: u64,
        hub: Arc<AccentWatcherHub>,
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
        F: FnMut(Option<RgbColor>) + Send + 'static,
    {
        let hub = Arc::clone(get_or_spawn_hub());
        let id = hub.add_subscriber(Box::new(on_change));
        WatcherSubscription { id, hub }
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::{MACOS_DEFAULT_ACCENT, parse_macos_accent_id};
    use pawsh_core::RgbColor;
    use std::process::Command;

    pub(super) fn detect() -> RgbColor {
        let output = Command::new("defaults")
            .args(["read", "-g", "AppleAccentColor"])
            .output()
            .ok();
        if let Some(out) = output
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(accent) = parse_macos_accent_id(&text) {
                return accent;
            }
        }
        MACOS_DEFAULT_ACCENT
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::{parse_gnome_accent_name, parse_kde_globals_accent, parse_xdg_portal_accent};
    use pawsh_core::RgbColor;
    use std::path::PathBuf;
    use std::process::Command;

    fn detect_gnome() -> Option<RgbColor> {
        let output = Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "accent-color"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        parse_gnome_accent_name(&text)
    }

    fn detect_kde() -> Option<RgbColor> {
        let config_dir = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|h| PathBuf::from(h).join(".config"))
            })?;
        let contents = std::fs::read_to_string(config_dir.join("kdeglobals")).ok()?;
        parse_kde_globals_accent(&contents)
    }

    fn detect_xdg_portal() -> Option<RgbColor> {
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
                "accent-color",
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        parse_xdg_portal_accent(&text)
    }

    pub(super) fn detect() -> Option<RgbColor> {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        if desktop.to_ascii_lowercase().contains("kde") {
            detect_kde()
                .or_else(detect_gnome)
                .or_else(detect_xdg_portal)
        } else {
            detect_gnome()
                .or_else(detect_kde)
                .or_else(detect_xdg_portal)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_windows_abgr_accent_decodes_byte_order() {
        // Real Windows 11 AccentColor DWORD: 0xAABBGGRR -> R=0x99, G=0x68, B=0x47
        assert_eq!(
            parse_windows_abgr_accent(0xFF47_6899),
            RgbColor::new(0x99, 0x68, 0x47)
        );
        // Windows default blue #0078D4 stored as ABGR: 0xFFD47800
        assert_eq!(
            parse_windows_abgr_accent(0xFFD4_7800),
            RgbColor::from_u32(0x0078D4)
        );
        // Alpha byte ignored
        assert_eq!(
            parse_windows_abgr_accent(0x0033_2211),
            RgbColor::new(0x11, 0x22, 0x33)
        );
    }

    #[test]
    fn parse_windows_argb_colorization_decodes_byte_order() {
        // Matching Windows ColorizationColor DWORD: 0xAARRGGBB -> R=0x99, G=0x68, B=0x47
        assert_eq!(
            parse_windows_argb_colorization(0x0099_6847),
            RgbColor::new(0x99, 0x68, 0x47)
        );
        // Windows default blue #0078D4 stored as ARGB: 0xC40078D4
        assert_eq!(
            parse_windows_argb_colorization(0xC400_78D4),
            RgbColor::from_u32(0x0078D4)
        );
        // Distinct R, G, B verify ARGB != ABGR
        assert_ne!(
            parse_windows_abgr_accent(0xFF11_2233),
            parse_windows_argb_colorization(0xFF11_2233)
        );
    }

    #[test]
    fn parse_windows_accent_palette_decodes_slot_3_and_rejects_short_or_zero() {
        // Real 32-byte Windows 11 AccentPalette where slot 3 (bytes 12..15) is #A3671E
        let palette: [u8; 32] = [
            0xEE, 0xD7, 0x8A, 0x00, 0xE2, 0xBA, 0x61, 0x00, 0xC1, 0x80, 0x24, 0x00, 0xA3, 0x67,
            0x1E, 0x00, 0x8A, 0x50, 0x17, 0x00, 0x6A, 0x34, 0x0F, 0x00, 0x46, 0x13, 0x05, 0x00,
            0x88, 0x17, 0x98, 0x00,
        ];
        assert_eq!(
            parse_windows_accent_palette(&palette),
            Some(RgbColor::new(0xA3, 0x67, 0x1E))
        );
        assert_eq!(parse_windows_accent_palette(&palette[..15]), None);
        assert_eq!(parse_windows_accent_palette(&[0u8; 32]), None);
    }

    #[test]
    fn parse_macos_accent_id_maps_all_apple_ids_and_rejects_invalid() {
        assert_eq!(
            parse_macos_accent_id("-1\n"),
            Some(RgbColor::from_u32(0x8E8E93))
        );
        assert_eq!(
            parse_macos_accent_id("0"),
            Some(RgbColor::from_u32(0xFF3B30))
        );
        assert_eq!(
            parse_macos_accent_id(" 1 "),
            Some(RgbColor::from_u32(0xFF9500))
        );
        assert_eq!(
            parse_macos_accent_id("2"),
            Some(RgbColor::from_u32(0xFFCC00))
        );
        assert_eq!(
            parse_macos_accent_id("3"),
            Some(RgbColor::from_u32(0x34C759))
        );
        assert_eq!(parse_macos_accent_id("4"), Some(MACOS_DEFAULT_ACCENT));
        assert_eq!(
            parse_macos_accent_id("5"),
            Some(RgbColor::from_u32(0xAF52DE))
        );
        assert_eq!(
            parse_macos_accent_id("6"),
            Some(RgbColor::from_u32(0xFF2D55))
        );

        assert_eq!(parse_macos_accent_id("-2"), None);
        assert_eq!(parse_macos_accent_id("7"), None);
        assert_eq!(parse_macos_accent_id(""), None);
        assert_eq!(parse_macos_accent_id("blue"), None);
    }

    #[test]
    fn parse_gnome_accent_name_maps_standard_and_ubuntu_names() {
        assert_eq!(
            parse_gnome_accent_name("'blue'\n"),
            Some(RgbColor::from_u32(0x3584E4))
        );
        assert_eq!(
            parse_gnome_accent_name("'teal'"),
            Some(RgbColor::from_u32(0x2190A4))
        );
        assert_eq!(
            parse_gnome_accent_name("\"GREEN\""),
            Some(RgbColor::from_u32(0x3A944A))
        );
        assert_eq!(
            parse_gnome_accent_name("orange"),
            Some(RgbColor::from_u32(0xED5B00))
        );
        assert_eq!(
            parse_gnome_accent_name("'purple'"),
            Some(RgbColor::from_u32(0x9141AC))
        );
        assert_eq!(
            parse_gnome_accent_name("'slate'"),
            Some(RgbColor::from_u32(0x6F8396))
        );
        assert_eq!(
            parse_gnome_accent_name("'yaru'"),
            Some(RgbColor::from_u32(0xE95420))
        );
        assert_eq!(parse_gnome_accent_name("''"), None);
        assert_eq!(parse_gnome_accent_name("'not-a-color'"), None);
    }

    #[test]
    fn parse_kde_globals_accent_parses_general_section_rgb_and_hex() {
        let kde = r"
[Colors:Window]
AccentColor=1,2,3
BackgroundNormal=255,255,255

[General]
# Plasma Breeze accent
ColorScheme=BreezeDark
AccentColor=61, 174, 233

[KDE]
LookAndFeelPackage=org.kde.breezedark.desktop
";
        assert_eq!(
            parse_kde_globals_accent(kde),
            Some(RgbColor::new(61, 174, 233))
        );

        let hex_kde = "[General]\nAccentColor=#7AA2F7\n";
        assert_eq!(
            parse_kde_globals_accent(hex_kde),
            Some(RgbColor::from_u32(0x7AA2F7))
        );

        // Unrelated section only -> ignored
        let wrong_section = "[Other]\nAccentColor=10,20,30\n";
        assert_eq!(parse_kde_globals_accent(wrong_section), None);

        // Empty or invalid values -> None
        assert_eq!(parse_kde_globals_accent("[General]\nAccentColor=\n"), None);
        assert_eq!(
            parse_kde_globals_accent("[General]\nAccentColor=300,10,10\n"),
            None
        );
        assert_eq!(
            parse_kde_globals_accent("[General]\nAccentColor=10,20,30,40\n"),
            None
        );
    }

    #[test]
    fn parse_xdg_portal_accent_decodes_rgb_floats_and_rejects_invalid() {
        assert_eq!(
            parse_xdg_portal_accent("(<(0.207843, 0.517647, 0.894118)>,)\n"),
            Some(RgbColor::new(53, 132, 228))
        );
        assert_eq!(
            parse_xdg_portal_accent("(0.0, 1.0, 0.5)"),
            Some(RgbColor::new(0, 255, 128))
        );
        assert_eq!(parse_xdg_portal_accent("(<(-0.1, 0.5, 0.5)>,)"), None);
        assert_eq!(parse_xdg_portal_accent("(<(1.5, 0.5, 0.5)>,)"), None);
        assert_eq!(parse_xdg_portal_accent("(<(NaN, 0.5, 0.5)>,)"), None);
        assert_eq!(parse_xdg_portal_accent("(<(0.1, 0.2)>,)"), None);
        assert_eq!(parse_xdg_portal_accent("not a tuple"), None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_detect_system_accent_and_watcher_drop_smoke_test() {
        let accent = detect_system_accent();
        assert!(
            accent.is_some(),
            "expected Windows system accent detection to succeed"
        );

        let thread_accent = std::thread::spawn(detect_system_accent)
            .join()
            .expect("accent detection thread should not panic");
        assert!(
            thread_accent.is_some(),
            "expected Windows system accent detection to succeed on a fresh thread"
        );
        assert_eq!(accent, thread_accent);

        let start = std::time::Instant::now();
        let watcher_a = spawn_system_accent_watcher(|_| {});
        let watcher_b = spawn_system_accent_watcher(|_| {});
        assert!(
            watcher_a.is_active(),
            "first Windows accent watcher should be active"
        );
        assert!(
            watcher_b.is_active(),
            "second concurrent Windows accent watcher should be active"
        );
        drop(watcher_a);
        drop(watcher_b);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "Windows accent watchers should stop cleanly on drop"
        );
        assert_eq!(detect_system_accent(), accent);
    }
}
