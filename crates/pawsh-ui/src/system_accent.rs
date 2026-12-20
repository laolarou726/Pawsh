//! Cross-platform OS system accent color detection and event-driven change monitoring.
//!
//! - **Windows**: Reads `HKCU\Software\Microsoft\Windows\DWM\AccentColor` (`0xAABBGGRR`),
//!   falling back to `ColorizationColor` (`0xAARRGGBB`) and `dwmapi::DwmGetColorizationColor`.
//!   Live changes are observed via Win32 `RegNotifyChangeKeyValue` (0% idle CPU, clean stop on drop).
//! - **macOS**: Reads `defaults read -g AppleAccentColor` (`-1..=6`), defaulting to macOS Blue
//!   (`#007AFF`) when unset or set to Multicolor.
//! - **Linux**: Checks GNOME `gsettings get org.gnome.desktop.interface accent-color` and KDE
//!   Plasma `kdeglobals` (`[General] AccentColor=r,g,b`).

use pawsh_core::RgbColor;
use std::fmt;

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

/// Detects the current operating system accent color, or returns `None` when unavailable.
#[allow(clippy::unnecessary_wraps)]
pub fn detect_system_accent() -> Option<RgbColor> {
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
}

/// Handle to a background OS accent-color change watcher.
///
/// Dropping this handle cleanly signals and joins the background watcher thread without blocking
/// on OS timeouts.
pub struct SystemAccentWatcher {
    #[cfg(target_os = "windows")]
    inner: Option<windows_impl::WatcherHandle>,
    #[cfg(not(target_os = "windows"))]
    _inert: (),
}

impl SystemAccentWatcher {
    /// Returns `true` when an event-driven OS accent watcher thread is actively running.
    #[inline]
    #[allow(clippy::unused_self)]
    pub const fn is_active(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            self.inner.is_some()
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

/// Spawns an event-driven background watcher invoking `on_change` whenever the OS system accent
/// color changes.
///
/// - On **Windows**, watches `HKCU\Software\Microsoft\Windows\DWM` via `RegNotifyChangeKeyValue`
///   at 0% idle CPU and stops immediately when the returned [`SystemAccentWatcher`] is dropped.
/// - On **macOS** and **Linux**, returns an inert handle (callers re-query
///   [`detect_system_accent`] on window appearance / activation events).
pub fn spawn_system_accent_watcher<F>(on_change: F) -> SystemAccentWatcher
where
    F: FnMut(Option<RgbColor>) + Send + 'static,
{
    #[cfg(target_os = "windows")]
    {
        SystemAccentWatcher {
            inner: windows_impl::spawn(on_change),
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
    use super::{detect_system_accent, parse_windows_abgr_accent, parse_windows_argb_colorization};
    use pawsh_core::RgbColor;
    use std::ffi::c_void;
    use std::ptr;
    use std::thread::{self, JoinHandle};

    type Handle = *mut c_void;
    type Hkey = isize;

    const HKEY_CURRENT_USER: Hkey = -2_147_483_647_i32 as isize;
    const ERROR_SUCCESS: i32 = 0;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const KEY_NOTIFY: u32 = 0x0010;
    const REG_NOTIFY_CHANGE_LAST_SET: u32 = 0x0000_0004;
    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const INFINITE: u32 = 0xFFFF_FFFF;

    const DWM_SUBKEY: &str = r"Software\Microsoft\Windows\DWM";

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            hkey: Hkey,
            sub_key: *const u16,
            value: *const u16,
            flags: u32,
            data_type: *mut u32,
            data: *mut c_void,
            data_len: *mut u32,
        ) -> i32;

        fn RegOpenKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            options: u32,
            sam_desired: u32,
            result: *mut Hkey,
        ) -> i32;

        fn RegNotifyChangeKeyValue(
            hkey: Hkey,
            watch_subtree: i32,
            notify_filter: u32,
            event: Handle,
            asynchronous: i32,
        ) -> i32;

        fn RegCloseKey(hkey: Hkey) -> i32;
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetColorizationColor(colorization: *mut u32, opaque_blend: *mut i32) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateEventW(
            security_attributes: *const c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> Handle;

        fn SetEvent(event: Handle) -> i32;

        fn WaitForMultipleObjects(
            count: u32,
            handles: *const Handle,
            wait_all: i32,
            milliseconds: u32,
        ) -> u32;

        fn CloseHandle(handle: Handle) -> i32;
    }

    fn encode_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read_dwm_dword(value_name: &str) -> Option<u32> {
        let subkey = encode_wide(DWM_SUBKEY);
        let value = encode_wide(value_name);
        let mut out: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: `subkey` and `value` are null-terminated UTF-16 buffers; `out` and `size` are
        // valid stack out-pointers with `size == size_of::<u32>()`.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                ptr::null_mut(),
                (&raw mut out).cast::<c_void>(),
                &raw mut size,
            )
        };
        if status == ERROR_SUCCESS && size == size_of::<u32>() as u32 {
            Some(out)
        } else {
            None
        }
    }

    pub(super) fn detect() -> Option<RgbColor> {
        if let Some(abgr) = read_dwm_dword("AccentColor") {
            return Some(parse_windows_abgr_accent(abgr));
        }
        if let Some(argb) = read_dwm_dword("ColorizationColor") {
            return Some(parse_windows_argb_colorization(argb));
        }
        let mut colorization: u32 = 0;
        let mut opaque_blend: i32 = 0;
        // SAFETY: Both pointers refer to valid initialized stack locals.
        let hr = unsafe { DwmGetColorizationColor(&raw mut colorization, &raw mut opaque_blend) };
        if hr >= 0 {
            Some(parse_windows_argb_colorization(colorization))
        } else {
            None
        }
    }

    struct SendHandle(Handle);

    impl SendHandle {
        const fn raw(&self) -> Handle {
            self.0
        }
    }

    // SAFETY: Win32 event handles are thread-safe kernel objects and may be signaled/waited from
    // another thread; handle lifetime is strictly bounded by `WatcherHandle::drop` joining first.
    unsafe impl Send for SendHandle {}

    struct OwnedHandle(Handle);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an exclusively owned valid Win32 handle.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    struct OwnedRegKey(Hkey);

    impl Drop for OwnedRegKey {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: `self.0` is an exclusively owned valid Win32 registry key handle.
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    pub(super) struct WatcherHandle {
        stop_event: SendHandle,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for WatcherHandle {
        fn drop(&mut self) {
            // SAFETY: `self.stop_event.0` is a valid manual-reset Win32 event handle.
            unsafe {
                let _ = SetEvent(self.stop_event.0);
            }
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
            // SAFETY: The watcher thread has completely exited, so no other reference remains.
            unsafe {
                let _ = CloseHandle(self.stop_event.0);
            }
        }
    }

    pub(super) fn spawn<F>(mut on_change: F) -> Option<WatcherHandle>
    where
        F: FnMut(Option<RgbColor>) + Send + 'static,
    {
        let subkey = encode_wide(DWM_SUBKEY);
        let mut hkey: Hkey = 0;
        // SAFETY: `subkey` is null-terminated UTF-16; `hkey` is a valid out-pointer.
        let open_status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_NOTIFY | KEY_QUERY_VALUE,
                &raw mut hkey,
            )
        };
        if open_status != ERROR_SUCCESS || hkey == 0 {
            tracing::debug!(
                code = open_status,
                "failed to open HKCU\\Software\\Microsoft\\Windows\\DWM for accent watching"
            );
            return None;
        }

        // SAFETY: Null security attributes & name create an unnamed manual-reset event.
        let stop_event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if stop_event.is_null() {
            // SAFETY: `hkey` was opened successfully above.
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            return None;
        }

        // SAFETY: Null security attributes & name create an unnamed auto-reset event.
        let change_event = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
        if change_event.is_null() {
            // SAFETY: Both handles were created/opened successfully above.
            unsafe {
                let _ = CloseHandle(stop_event);
                let _ = RegCloseKey(hkey);
            }
            return None;
        }

        let stop_ref = SendHandle(stop_event);
        let change_owned = SendHandle(change_event);

        let spawn_result = thread::Builder::new()
            .name("pawsh-accent-watcher".to_string())
            .spawn(move || {
                // Declare `change_guard` BEFORE `key_guard` so Rust drops `key_guard` first
                // (`RegCloseKey` cancels any pending `RegNotifyChangeKeyValue`) before closing
                // `change_event`.
                let change_guard = OwnedHandle(change_owned.raw());
                let key_guard = OwnedRegKey(hkey);
                let handles = [stop_ref.raw(), change_guard.0];

                let arm_notify = || -> bool {
                    // SAFETY: `key_guard.0` and `change_guard.0` are valid open handles.
                    let status = unsafe {
                        RegNotifyChangeKeyValue(
                            key_guard.0,
                            0,
                            REG_NOTIFY_CHANGE_LAST_SET,
                            change_guard.0,
                            1,
                        )
                    };
                    if status == ERROR_SUCCESS {
                        true
                    } else {
                        tracing::debug!(code = status, "RegNotifyChangeKeyValue failed");
                        false
                    }
                };

                if !arm_notify() {
                    return;
                }
                let mut last_accent = detect_system_accent();

                loop {
                    // SAFETY: Both handles stay valid for the full lifetime of this thread.
                    let wait = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
                    if wait == WAIT_OBJECT_0 {
                        break;
                    }
                    if wait == WAIT_OBJECT_0 + 1 {
                        if !arm_notify() {
                            break;
                        }
                        let next = detect_system_accent();
                        if next != last_accent {
                            last_accent = next;
                            on_change(next);
                        }
                    } else {
                        tracing::debug!(wait, "WaitForMultipleObjects returned unexpected status");
                        break;
                    }
                }
            });

        match spawn_result {
            Ok(thread) => Some(WatcherHandle {
                stop_event: SendHandle(stop_event),
                thread: Some(thread),
            }),
            Err(err) => {
                tracing::debug!(%err, "failed to spawn system accent watcher thread");
                // SAFETY: Thread did not start, so all three handles are still owned here.
                unsafe {
                    let _ = RegCloseKey(hkey);
                    let _ = CloseHandle(change_event);
                    let _ = CloseHandle(stop_event);
                }
                None
            }
        }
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
    use super::{parse_gnome_accent_name, parse_kde_globals_accent};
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

    pub(super) fn detect() -> Option<RgbColor> {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        if desktop.to_ascii_lowercase().contains("kde") {
            detect_kde().or_else(detect_gnome)
        } else {
            detect_gnome().or_else(detect_kde)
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

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_detect_system_accent_and_watcher_drop_smoke_test() {
        let accent = detect_system_accent();
        assert!(
            accent.is_some(),
            "expected Windows DWM system accent detection to succeed"
        );

        let start = std::time::Instant::now();
        let watcher = spawn_system_accent_watcher(|_| {});
        assert!(
            watcher.is_active(),
            "Windows accent watcher should be active"
        );
        drop(watcher);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "Windows accent watcher should stop cleanly on drop"
        );
    }
}
