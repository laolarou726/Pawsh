//! Cross-platform operating system reduced-motion preference detection.
//!
//! GPUI 0.3 initializes [`gpui_kit::App::reduce_motion`] to `false` and expects host applications
//! to synchronize it via `cx.set_reduce_motion(...)`. This module queries native OS settings
//! with zero extra external crate dependencies:
//! - **Windows**: `user32::SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)` (the same Win32
//!   API used by Chromium and WinUI for `prefers-reduced-motion: reduce`).
//! - **macOS**: `defaults read com.apple.universalaccess reduceMotion`.
//! - **Linux**: GNOME `gsettings get org.gnome.desktop.interface enable-animations` and
//!   KDE Plasma `kdeglobals` (`[KDE] AnimationDurationFactor=0`).

use std::sync::atomic::{AtomicU8, Ordering};

/// Process-wide cached reduced-motion state (`0` = uninitialized, `1` = false, `2` = true).
static CACHED_REDUCE_MOTION: AtomicU8 = AtomicU8::new(0);

/// Decodes the Win32 `SPI_GETCLIENTAREAANIMATION` `BOOL` output (`0` => reduced motion active).
#[inline]
#[must_use]
pub const fn parse_windows_client_area_animation(enabled: i32) -> bool {
    enabled == 0
}

/// Parses macOS `defaults read com.apple.universalaccess reduceMotion` output.
#[must_use]
pub fn parse_macos_reduce_motion(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes"
    )
}

/// Parses GNOME `gsettings get org.gnome.desktop.interface enable-animations` output
/// (`false` => reduced motion active).
#[must_use]
pub fn parse_gnome_enable_animations(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "false" | "0" => Some(true),
        "true" | "1" => Some(false),
        _ => None,
    }
}

/// Parses KDE Plasma's `kdeglobals` INI text for `[KDE] AnimationDurationFactor=<float>`.
///
/// Returns `Some(true)` when the factor is `<= 0.0`, `Some(false)` when positive, or `None`
/// if unset.
#[must_use]
pub fn parse_kde_animation_duration_factor(contents: &str) -> Option<bool> {
    let mut in_kde = false;
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = line[1..line.len() - 1].trim();
            in_kde = section.eq_ignore_ascii_case("KDE");
            continue;
        }
        if !in_kde {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("AnimationDurationFactor") {
            continue;
        }
        let factor = value.trim().parse::<f32>().ok()?;
        if factor.is_finite() {
            return Some(factor <= 0.0);
        }
    }
    None
}

/// Detects whether the current operating system has reduced motion / disabled animations enabled.
///
/// Updates the process-wide atomic cache read by [`detect_os_reduce_motion_cached`].
#[must_use]
pub fn detect_os_reduce_motion() -> bool {
    let reduced = {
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
            false
        }
    };
    CACHED_REDUCE_MOTION.store(if reduced { 2 } else { 1 }, Ordering::Release);
    reduced
}

/// Lock-free read of the cached OS reduced-motion preference (1 atomic load when populated;
/// falls back to [`detect_os_reduce_motion`] only on the very first call).
#[inline]
#[must_use]
pub fn detect_os_reduce_motion_cached() -> bool {
    match CACHED_REDUCE_MOTION.load(Ordering::Acquire) {
        1 => false,
        2 => true,
        _ => detect_os_reduce_motion(),
    }
}

/// Refreshes and returns the cached OS reduced-motion preference (intended for background tasks
/// on window focus/activation so macOS `defaults` / Linux `gsettings` never block the UI thread).
#[inline]
#[must_use]
pub fn refresh_os_reduce_motion_cache() -> bool {
    detect_os_reduce_motion()
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::parse_windows_client_area_animation;
    use std::ffi::c_void;

    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *mut c_void,
            f_win_ini: u32,
        ) -> i32;
    }

    pub(super) fn detect() -> bool {
        let mut enabled: i32 = 1;
        // SAFETY: `enabled` is a valid aligned stack `BOOL` (`i32`) out-parameter for
        // `SPI_GETCLIENTAREAANIMATION`.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&raw mut enabled).cast::<c_void>(),
                0,
            )
        };
        if ok != 0 {
            parse_windows_client_area_animation(enabled)
        } else {
            false
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::parse_macos_reduce_motion;
    use std::process::Command;

    pub(super) fn detect() -> bool {
        let output = Command::new("defaults")
            .args(["read", "com.apple.universalaccess", "reduceMotion"])
            .output()
            .ok();
        if let Some(out) = output
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            return parse_macos_reduce_motion(&text);
        }
        false
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::{parse_gnome_enable_animations, parse_kde_animation_duration_factor};
    use std::path::PathBuf;
    use std::process::Command;

    fn detect_gnome() -> Option<bool> {
        let output = Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "enable-animations"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        parse_gnome_enable_animations(&text)
    }

    fn detect_kde() -> Option<bool> {
        let config_dir = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|h| PathBuf::from(h).join(".config"))
            })?;
        let contents = std::fs::read_to_string(config_dir.join("kdeglobals")).ok()?;
        parse_kde_animation_duration_factor(&contents)
    }

    pub(super) fn detect() -> bool {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        if desktop.to_ascii_lowercase().contains("kde") {
            detect_kde().or_else(detect_gnome).unwrap_or(false)
        } else {
            detect_gnome().or_else(detect_kde).unwrap_or(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsers_handle_windows_macos_gnome_and_kde_formats() {
        assert!(parse_windows_client_area_animation(0));
        assert!(!parse_windows_client_area_animation(1));

        assert!(parse_macos_reduce_motion("1\n"));
        assert!(parse_macos_reduce_motion("true"));
        assert!(!parse_macos_reduce_motion("0\n"));
        assert!(!parse_macos_reduce_motion(""));

        assert_eq!(parse_gnome_enable_animations("false\n"), Some(true));
        assert_eq!(parse_gnome_enable_animations("true\n"), Some(false));
        assert_eq!(parse_gnome_enable_animations("invalid"), None);

        let kde_off = "[General]\nFont=Sans\n[KDE]\nAnimationDurationFactor=0\n";
        assert_eq!(parse_kde_animation_duration_factor(kde_off), Some(true));

        let kde_on = "[KDE]\nAnimationDurationFactor=0.5\n";
        assert_eq!(parse_kde_animation_duration_factor(kde_on), Some(false));

        let kde_missing = "[General]\nAnimationDurationFactor=0\n";
        assert_eq!(parse_kde_animation_duration_factor(kde_missing), None);
    }

    #[test]
    fn detect_os_reduce_motion_runs_without_panicking() {
        let live = detect_os_reduce_motion();
        assert_eq!(detect_os_reduce_motion_cached(), live);
        assert_eq!(refresh_os_reduce_motion_cache(), live);
    }
}
