//! Cross-platform OS Input Method (IME) auto-switch to English / ASCII mode when focusing the
//! terminal area.
//!
//! Pure-Rust system integration with zero external crate dependencies:
//! - **macOS**: Carbon / HIToolbox Text Input Source Services (`TISCopyCurrentKeyboardInputSource`,
//!   `TISCopyCurrentASCIICapableKeyboardLayoutInputSource`, `TISSelectInputSource`) dispatched on
//!   the main thread via GPUI's foreground executor (off `AppCell` borrows and after AppKit window
//!   activation completes). Preserves the user's preferred ASCII-capable keyboard layout (ABC,
//!   U.S., British, German, Colemak, Dvorak, etc.) and is an instant no-op when already ASCII-capable.
//! - **Windows**: Win32 `imm32.dll` + `user32.dll` (`ImmGetDefaultIMEWnd` + non-blocking
//!   `SendMessageTimeoutW(WM_IME_CONTROL, IMC_SETCONVERSIONMODE / IMC_SETOPENSTATUS)` with
//!   `SMTO_ABORTIFHUNG` plus `ImmSetConversionStatus` fallback for legacy IMM32 IMEs, and
//!   `WM_INPUTLANGCHANGEREQUEST` for non-IME non-Latin keyboard layouts when an English layout is
//!   installed). Never hangs the UI thread and preserves Western Latin layouts.
//! - **Linux**: Background-thread (non-blocking) integration with `fcitx5-remote`, `fcitx-remote`,
//!   or `ibus` — detected once from `GTK_IM_MODULE`/`QT_IM_MODULE`/`XMODIFIERS` + `PATH` and
//!   coalesced with an in-flight guard so rapid focus changes never spawn overlapping processes.

use gpui_kit::{App, Window};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
#[cfg(not(test))]
use std::sync::atomic::Ordering;

/// Win32 `IME_CMODE_NATIVE` (CJK native input).
#[cfg(any(target_os = "windows", test))]
const IME_CMODE_NATIVE: u32 = 0x0001;
/// Win32 `IME_CMODE_KATAKANA`.
#[cfg(any(target_os = "windows", test))]
const IME_CMODE_KATAKANA: u32 = 0x0002;
/// Win32 `IME_CMODE_FULLSHAPE` (full-width characters).
#[cfg(any(target_os = "windows", test))]
const IME_CMODE_FULLSHAPE: u32 = 0x0008;
/// Win32 `IME_CMODE_SYMBOL` (full-width / CJK punctuation).
#[cfg(any(target_os = "windows", test))]
const IME_CMODE_SYMBOL: u32 = 0x0400;

/// Bitmask of Win32 IME conversion flags that produce non-ASCII or full-width terminal input.
#[cfg(any(target_os = "windows", test))]
const NON_ASCII_CMODE_MASK: u32 =
    IME_CMODE_NATIVE | IME_CMODE_KATAKANA | IME_CMODE_FULLSHAPE | IME_CMODE_SYMBOL;

/// Win32 primary language ID constants (`PRIMARYLANGID(lang_id) = lang_id & 0x03FF`).
#[cfg(any(target_os = "windows", test))]
const LANG_CHINESE: u16 = 0x04;
#[cfg(any(target_os = "windows", test))]
const LANG_ENGLISH: u16 = 0x09;
#[cfg(any(target_os = "windows", test))]
const LANG_JAPANESE: u16 = 0x11;
#[cfg(any(target_os = "windows", test))]
const LANG_KOREAN: u16 = 0x12;

/// Schedules an asynchronous, non-blocking OS IME switch to English / ASCII mode for `window`.
///
/// Always deferred off GPUI's `AppCell` borrow so OS callbacks can never trigger re-entrant borrow
/// panics. Under `#[cfg(test)]`, this is a strict no-op so headless unit/integration tests never
/// mutate the host machine's live input method.
pub(crate) fn request_switch_ime_to_english(
    window: &Window,
    window_alive: &Arc<AtomicBool>,
    cx: &mut App,
) {
    #[cfg(test)]
    {
        let _ = (window, window_alive, cx);
    }

    #[cfg(all(target_os = "macos", not(test)))]
    {
        let _ = window;
        let alive = Arc::clone(window_alive);
        cx.foreground_executor()
            .spawn(async move {
                if !alive.load(Ordering::Acquire) {
                    return;
                }
                macos::switch_to_ascii_if_active();
            })
            .detach();
    }

    #[cfg(all(target_os = "windows", not(test)))]
    {
        let Some(hwnd) = crate::workbench::window_drag::resolve_window_native_hwnd(window) else {
            return;
        };
        let alive = Arc::clone(window_alive);
        cx.foreground_executor()
            .spawn(async move {
                if !alive.load(Ordering::Acquire) {
                    return;
                }
                windows::switch_hwnd_ime_to_english(hwnd);
            })
            .detach();
    }

    #[cfg(all(unix, not(target_os = "macos"), not(test)))]
    {
        let _ = window;
        let alive = Arc::clone(window_alive);
        linux::schedule_switch_to_english(alive, cx);
    }
}

/// Computes the cleared Win32 IME conversion mode when any native/katakana/full-width/symbol bit
/// is active; returns `None` when the IME is already in pure alphanumeric/ASCII mode.
#[cfg(any(target_os = "windows", test))]
#[inline]
const fn clear_non_ascii_conversion_mode(conv_mode: u32) -> Option<u32> {
    if (conv_mode & NON_ASCII_CMODE_MASK) != 0 {
        Some(conv_mode & !NON_ASCII_CMODE_MASK)
    } else {
        None
    }
}

/// Returns `true` when a Win32 `PRIMARYLANGID` uses a Latin script keyboard layout capable of
/// direct ASCII terminal entry (so non-English Latin users like German/French/Spanish/Polish are
/// never forcibly switched away from their physical layout).
#[cfg(any(target_os = "windows", test))]
#[inline]
const fn is_latin_script_primary_lang(primary_lang: u16) -> bool {
    matches!(
        primary_lang,
        0x03 // Catalan
            | 0x05 // Czech
            | 0x06 // Danish
            | 0x07 // German
            | 0x09 // English
            | 0x0a // Spanish
            | 0x0b // Finnish
            | 0x0c // French
            | 0x0e // Hungarian
            | 0x0f // Icelandic
            | 0x10 // Italian
            | 0x13 // Dutch
            | 0x14 // Norwegian
            | 0x15 // Polish
            | 0x16 // Portuguese
            | 0x18 // Romanian
            | 0x1a // Croatian / Bosnian / Serbian (Latin)
            | 0x1b // Slovak
            | 0x1c // Albanian
            | 0x1d // Swedish
            | 0x1f // Turkish
            | 0x21 // Indonesian
            | 0x24 // Slovenian
            | 0x25 // Estonian
            | 0x26 // Latvian
            | 0x27 // Lithuanian
            | 0x2a // Vietnamese
            | 0x2d // Basque
            | 0x36 // Afrikaans
            | 0x3a // Maltese
            | 0x3c // Irish
            | 0x3e // Malay
            | 0x41 // Swahili
            | 0x52 // Welsh
            | 0x56 // Galician
            | 0x64 // Filipino
    )
}

/// Returns `true` when a Win32 `PRIMARYLANGID` corresponds to a CJK IME language whose internal
/// conversion/open mode should be controlled directly instead of forcing an `HKL` layout swap.
#[cfg(any(target_os = "windows", test))]
#[inline]
const fn is_cjk_ime_primary_lang(primary_lang: u16) -> bool {
    matches!(primary_lang, LANG_CHINESE | LANG_JAPANESE | LANG_KOREAN)
}

/// Supported Linux IME CLI controllers probed in priority order.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinuxImeBackend {
    Fcitx5,
    Fcitx4,
    IBus,
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
impl LinuxImeBackend {
    #[cfg(all(unix, not(target_os = "macos")))]
    const fn binary_name(self) -> &'static str {
        match self {
            Self::Fcitx5 => "fcitx5-remote",
            Self::Fcitx4 => "fcitx-remote",
            Self::IBus => "ibus",
        }
    }
}

/// Determines Linux IME backend probe order from standard environment hints
/// (`GTK_IM_MODULE`, `QT_IM_MODULE`, `XMODIFIERS`).
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn linux_ime_probe_order(
    gtk_im: Option<&str>,
    qt_im: Option<&str>,
    xmodifiers: Option<&str>,
) -> [LinuxImeBackend; 3] {
    for raw in [gtk_im, qt_im, xmodifiers].into_iter().flatten() {
        let lower = raw.to_ascii_lowercase();
        if lower.contains("fcitx5") {
            return [
                LinuxImeBackend::Fcitx5,
                LinuxImeBackend::Fcitx4,
                LinuxImeBackend::IBus,
            ];
        }
        if lower.contains("fcitx") {
            return [
                LinuxImeBackend::Fcitx5,
                LinuxImeBackend::Fcitx4,
                LinuxImeBackend::IBus,
            ];
        }
        if lower.contains("ibus") {
            return [
                LinuxImeBackend::IBus,
                LinuxImeBackend::Fcitx5,
                LinuxImeBackend::Fcitx4,
            ];
        }
    }
    [
        LinuxImeBackend::Fcitx5,
        LinuxImeBackend::Fcitx4,
        LinuxImeBackend::IBus,
    ]
}

/// Parses `fcitx5-remote` / `fcitx-remote` stdout (`"2"` = active CJK/IME, `"1"` = inactive EN,
/// `"0"` = closed). Returns `true` only when the IME is actively engaged and needs deactivation.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
#[inline]
fn parse_fcitx_is_active(stdout: &str) -> bool {
    stdout.trim() == "2"
}

/// Selects the best XKB keyboard engine from `ibus list-engine` output (preferring `xkb:us::eng`,
/// then any `xkb:*::eng`, then any `xkb:*` engine, falling back to `"xkb:us::eng"`).
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn pick_ibus_xkb_engine(list_engine_stdout: &str) -> String {
    let mut first_eng: Option<&str> = None;
    let mut first_xkb: Option<&str> = None;
    for line in list_engine_stdout.lines() {
        let trimmed = line.trim();
        let Some(token) = trimmed.split_whitespace().next() else {
            continue;
        };
        if !token.starts_with("xkb:") {
            continue;
        }
        if token == "xkb:us::eng" {
            return token.to_string();
        }
        if first_eng.is_none() && token.ends_with(":eng") {
            first_eng = Some(token);
        }
        if first_xkb.is_none() {
            first_xkb = Some(token);
        }
    }
    first_eng.or(first_xkb).unwrap_or("xkb:us::eng").to_string()
}

/// Evaluates the current `ibus engine` output: returns `Ok(None)` when already on an XKB keyboard
/// layout (updating `preferred_xkb` with that layout), or `Ok(Some(target))` when a non-XKB IME
/// engine is active and should be switched to an XKB engine.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn plan_ibus_switch<'a>(
    current_engine: &str,
    preferred_xkb: &'a mut Option<String>,
) -> Option<&'a str> {
    let trimmed = current_engine.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("xkb:") {
        if preferred_xkb.as_deref() != Some(trimmed) {
            *preferred_xkb = Some(trimmed.to_string());
        }
        return None;
    }
    preferred_xkb.as_deref().or(Some("xkb:us::eng"))
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{c_char, c_void};

    type ObjcId = *mut c_void;
    type ObjcClass = *mut c_void;
    type ObjcSel = *mut c_void;
    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFBooleanRef = *const c_void;
    type TISInputSourceRef = *const c_void;
    type OSStatus = i32;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> ObjcClass;
        fn sel_registerName(name: *const c_char) -> ObjcSel;
        fn objc_msgSend();
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFGetTypeID(cf: CFTypeRef) -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFBooleanGetValue(boolean: CFBooleanRef) -> u8;
    }

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        static kTISPropertyInputSourceIsASCIICapable: CFStringRef;
        fn TISCopyCurrentKeyboardInputSource() -> TISInputSourceRef;
        fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> TISInputSourceRef;
        fn TISCopyCurrentASCIICapableKeyboardInputSource() -> TISInputSourceRef;
        fn TISGetInputSourceProperty(
            input_source: TISInputSourceRef,
            property_key: CFStringRef,
        ) -> CFTypeRef;
        fn TISSelectInputSource(input_source: TISInputSourceRef) -> OSStatus;
    }

    /// RAII owner for retained CoreFoundation objects returned by `TISCopy*` (Create Rule).
    struct CfGuard(CFTypeRef);

    impl CfGuard {
        fn new(ptr: CFTypeRef) -> Option<Self> {
            (!ptr.is_null()).then_some(Self(ptr))
        }

        const fn as_ptr(&self) -> CFTypeRef {
            self.0
        }
    }

    impl Drop for CfGuard {
        fn drop(&mut self) {
            // SAFETY: `CfGuard` owns a non-null retained CoreFoundation object returned by a
            // `TISCopy*` function and releases it exactly once upon drop.
            unsafe { CFRelease(self.0) };
        }
    }

    /// Returns `true` when Pawsh's `NSApplication` is currently the active macOS application.
    /// Must only be invoked on the AppKit main thread.
    fn is_macos_app_active() -> bool {
        // SAFETY: Called exclusively on the main thread via GPUI's foreground executor; uses the
        // exact non-variadic `objc_msgSend` signatures for `sharedApplication` and `isActive`.
        unsafe {
            let app_cls = objc_getClass(c"NSApplication".as_ptr());
            if app_cls.is_null() {
                return false;
            }
            let sel_shared = sel_registerName(c"sharedApplication".as_ptr());
            let sel_is_active = sel_registerName(c"isActive".as_ptr());
            let raw: unsafe extern "C" fn() = objc_msgSend;
            let msg_id = std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId,
            >(raw);
            let msg_bool = std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> i8,
            >(raw);
            let app = msg_id(app_cls, sel_shared);
            !app.is_null() && msg_bool(app, sel_is_active) != 0
        }
    }

    /// Switches the macOS keyboard input source to the user's preferred ASCII-capable keyboard
    /// layout if Pawsh is still active and the current input source is non-ASCII-capable.
    ///
    /// Must be called on the main thread.
    #[cfg_attr(
        test,
        allow(
            dead_code,
            reason = "compiled under test builds to verify Carbon/CoreFoundation FFI linkage without mutating host IME"
        )
    )]
    pub(super) fn switch_to_ascii_if_active() {
        if !is_macos_app_active() {
            return;
        }
        // SAFETY: Called on the macOS main thread. `TISCopyCurrentKeyboardInputSource` returns a
        // retained `TISInputSourceRef` (or NULL) owned by `CfGuard`.
        let Some(current) = CfGuard::new(unsafe { TISCopyCurrentKeyboardInputSource() }) else {
            return;
        };

        // Fast no-op when the active input source is already ASCII-capable (ABC, U.S., German,
        // Colemak, Dvorak, Japanese Romaji, etc.).
        // SAFETY: `current` is a live `TISInputSourceRef`; `kTISPropertyInputSourceIsASCIICapable`
        // is an immutable Carbon framework constant; `TISGetInputSourceProperty` returns a
        // borrowed (unretained) `CFTypeRef` valid for the lifetime of `current`.
        let is_ascii = unsafe {
            let prop =
                TISGetInputSourceProperty(current.as_ptr(), kTISPropertyInputSourceIsASCIICapable);
            !prop.is_null()
                && CFGetTypeID(prop) == CFBooleanGetTypeID()
                && CFBooleanGetValue(prop) != 0
        };
        if is_ascii {
            return;
        }

        // Prefer the user's most-recently-used ASCII-capable keyboard layout (e.g. ABC / U.S. /
        // British / Colemak), falling back to any ASCII-capable keyboard input source if needed.
        // SAFETY: Both `TISCopyCurrentASCIICapable*` calls run on the main thread and return a
        // retained `TISInputSourceRef` (or NULL) owned by `CfGuard`.
        let target = CfGuard::new(unsafe { TISCopyCurrentASCIICapableKeyboardLayoutInputSource() })
            .or_else(|| {
                // SAFETY: Called on the main thread; returns a retained `TISInputSourceRef` (or NULL)
                // owned by `CfGuard`.
                CfGuard::new(unsafe { TISCopyCurrentASCIICapableKeyboardInputSource() })
            });
        let Some(target) = target else {
            tracing::debug!("no ASCII-capable macOS input source available for auto IME switch");
            return;
        };

        // SAFETY: `target` is a live `TISInputSourceRef` selected on the macOS main thread.
        let status = unsafe { TISSelectInputSource(target.as_ptr()) };
        if status != 0 {
            tracing::debug!(
                status,
                "TISSelectInputSource returned non-zero status while switching to ASCII input source"
            );
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::{
        LANG_ENGLISH, LANG_JAPANESE, LANG_KOREAN, clear_non_ascii_conversion_mode,
        is_cjk_ime_primary_lang, is_latin_script_primary_lang,
    };

    const WM_INPUTLANGCHANGEREQUEST: u32 = 0x0050;
    const WM_IME_CONTROL: u32 = 0x0283;
    const IMC_GETCONVERSIONMODE: usize = 0x0001;
    const IMC_SETCONVERSIONMODE: usize = 0x0002;
    const IMC_GETOPENSTATUS: usize = 0x0005;
    const IMC_SETOPENSTATUS: usize = 0x0006;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;
    const IME_CONTROL_TIMEOUT_MS: u32 = 50;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsWindow(hwnd: isize) -> i32;
        fn GetForegroundWindow() -> isize;
        fn GetKeyboardLayout(id_thread: u32) -> isize;
        fn GetKeyboardLayoutList(n_buff: i32, lp_list: *mut isize) -> i32;
        fn SendMessageTimeoutW(
            hwnd: isize,
            msg: u32,
            wparam: usize,
            lparam: isize,
            fu_flags: u32,
            u_timeout: u32,
            lpdw_result: *mut usize,
        ) -> isize;
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    }

    #[link(name = "imm32")]
    unsafe extern "system" {
        fn ImmIsIME(hkl: isize) -> i32;
        fn ImmGetDefaultIMEWnd(hwnd: isize) -> isize;
        fn ImmGetContext(hwnd: isize) -> isize;
        fn ImmReleaseContext(hwnd: isize, himc: isize) -> i32;
        fn ImmGetOpenStatus(himc: isize) -> i32;
        fn ImmSetOpenStatus(himc: isize, f_open: i32) -> i32;
        fn ImmGetConversionStatus(
            himc: isize,
            lpfdw_conversion: *mut u32,
            lpfdw_sentence: *mut u32,
        ) -> i32;
        fn ImmSetConversionStatus(himc: isize, fdw_conversion: u32, fdw_sentence: u32) -> i32;
    }

    #[inline]
    fn send_ime_control(ime_hwnd: isize, command: usize, lparam: isize) -> Option<usize> {
        let mut result = 0usize;
        // SAFETY: `ime_hwnd` is the valid IME window returned by `ImmGetDefaultIMEWnd`;
        // `SMTO_ABORTIFHUNG` with a 50ms timeout prevents a stalled third-party IME from hanging
        // the UI thread.
        let ok = unsafe {
            SendMessageTimeoutW(
                ime_hwnd,
                WM_IME_CONTROL,
                command,
                lparam,
                SMTO_ABORTIFHUNG,
                IME_CONTROL_TIMEOUT_MS,
                &raw mut result,
            )
        };
        (ok != 0).then_some(result)
    }

    #[inline]
    fn primary_lang_of_hkl(hkl: isize) -> u16 {
        let lang_id = (hkl.cast_unsigned() & 0xFFFF) as u16;
        lang_id & 0x03FF
    }

    /// Switches the active Win32 IME (both modern TSF IMEs like Windows 11 Microsoft Pinyin and
    /// legacy IMM32 IMEs like Sogou/Rime) or non-Latin keyboard layout on `hwnd` to English /
    /// alphanumeric mode.
    #[cfg_attr(
        test,
        allow(
            dead_code,
            reason = "compiled under test builds to verify Win32 imm32/user32 FFI linkage without mutating host IME"
        )
    )]
    pub(super) fn switch_hwnd_ime_to_english(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        // SAFETY: Pure Win32 window-state queries taking scalar handle arguments only.
        let is_active_target = unsafe { IsWindow(hwnd) != 0 && GetForegroundWindow() == hwnd };
        if !is_active_target {
            return;
        }

        // SAFETY: `GetKeyboardLayout(0)` queries the current UI thread's active `HKL`.
        let hkl = unsafe { GetKeyboardLayout(0) };
        let primary_lang = primary_lang_of_hkl(hkl);
        // SAFETY: `ImmIsIME` accepts any Win32 `HKL`.
        let is_legacy_ime = unsafe { ImmIsIME(hkl) != 0 };

        let mut handled_ime = false;

        // 1. Modern TSF + IMM32 IME path via the default IME window (`WM_IME_CONTROL`).
        //    Works reliably on Windows 10/11 Microsoft Pinyin (where `ImmIsIME` can return 0),
        //    Sogou, WeType, Rime/Weasel, Japanese MS-IME, and Korean MS-IME.
        // SAFETY: `hwnd` was verified live via `IsWindow`.
        let ime_hwnd = unsafe { ImmGetDefaultIMEWnd(hwnd) };
        if ime_hwnd != 0 {
            if let Some(raw_conv) = send_ime_control(ime_hwnd, IMC_GETCONVERSIONMODE, 0) {
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "Win32 IME conversion mode flags are 32-bit DWORD values"
                )]
                let conv = raw_conv as u32;
                if let Some(next_conv) = clear_non_ascii_conversion_mode(conv) {
                    let _ = send_ime_control(
                        ime_hwnd,
                        IMC_SETCONVERSIONMODE,
                        isize::try_from(next_conv).unwrap_or(0),
                    );
                    handled_ime = true;
                }
            }
            if matches!(primary_lang, LANG_JAPANESE | LANG_KOREAN)
                && send_ime_control(ime_hwnd, IMC_GETOPENSTATUS, 0).is_some_and(|open| open != 0)
            {
                let _ = send_ime_control(ime_hwnd, IMC_SETOPENSTATUS, 0);
                handled_ime = true;
            }
        }

        // 2. Direct IMM32 context fallback for third-party IMM32 IMEs that track conversion/open
        //    state directly on the window's `HIMC`.
        // SAFETY: `ImmGetContext` / `ImmReleaseContext` are balanced on the live `hwnd`.
        let himc = unsafe { ImmGetContext(hwnd) };
        if himc != 0 {
            let mut conv = 0u32;
            let mut sent = 0u32;
            // SAFETY: Stack-local `u32` out-parameters with a live `HIMC`.
            let got_conv = unsafe { ImmGetConversionStatus(himc, &raw mut conv, &raw mut sent) };
            if got_conv != 0
                && let Some(next_conv) = clear_non_ascii_conversion_mode(conv)
            {
                // SAFETY: `himc` is live; writes cleared alphanumeric conversion flags.
                unsafe {
                    let _ = ImmSetConversionStatus(himc, next_conv, sent);
                }
                handled_ime = true;
            }
            if matches!(primary_lang, LANG_JAPANESE | LANG_KOREAN) {
                // SAFETY: `himc` is live.
                let is_open = unsafe { ImmGetOpenStatus(himc) != 0 };
                if is_open {
                    // SAFETY: `himc` is live.
                    unsafe {
                        let _ = ImmSetOpenStatus(himc, 0);
                    }
                    handled_ime = true;
                }
            }
            // SAFETY: Balances `ImmGetContext(hwnd)` above.
            unsafe {
                let _ = ImmReleaseContext(hwnd, himc);
            }
        }

        if handled_ime || is_legacy_ime || is_cjk_ime_primary_lang(primary_lang) {
            return;
        }

        // 3. Non-IME non-Latin keyboard layouts (e.g. Russian, Greek, Hebrew, Arabic, Thai):
        //    switch to an installed English layout if present, leaving Western Latin layouts
        //    (German, French, Spanish, Dvorak, etc.) untouched.
        if is_latin_script_primary_lang(primary_lang) {
            return;
        }
        // SAFETY: Passing `(0, NULL)` queries the number of installed keyboard layouts.
        let count = unsafe { GetKeyboardLayoutList(0, std::ptr::null_mut()) };
        if count <= 0 {
            return;
        }
        let Ok(len) = usize::try_from(count) else {
            return;
        };
        let mut layouts = vec![0isize; len];
        // SAFETY: `layouts` has capacity `len == count`.
        let filled = unsafe { GetKeyboardLayoutList(count, layouts.as_mut_ptr()) };
        if filled <= 0 {
            return;
        }
        let filled_len = usize::try_from(filled).unwrap_or(0).min(layouts.len());
        if let Some(&en_hkl) = layouts[..filled_len]
            .iter()
            .find(|&&layout| primary_lang_of_hkl(layout) == LANG_ENGLISH)
        {
            // SAFETY: `PostMessageW` posts an asynchronous input-language change request to `hwnd`.
            unsafe {
                let _ = PostMessageW(hwnd, WM_INPUTLANGCHANGEREQUEST, 0, en_hkl);
            }
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod linux {
    use super::{
        LinuxImeBackend, linux_ime_probe_order, parse_fcitx_is_active, pick_ibus_xkb_engine,
        plan_ibus_switch,
    };
    use gpui_kit::App;
    use parking_lot::Mutex;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, OnceLock};

    static DETECTED_BACKEND: OnceLock<Option<LinuxImeBackend>> = OnceLock::new();
    static PREFERRED_IBUS_XKB: Mutex<Option<String>> = Mutex::new(None);
    static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

    struct InFlightGuard;
    impl Drop for InFlightGuard {
        fn drop(&mut self) {
            IN_FLIGHT.store(false, Ordering::Release);
        }
    }

    fn binary_exists_in_path(name: &str) -> bool {
        let Some(path_var) = std::env::var_os("PATH") else {
            return false;
        };
        std::env::split_paths(&path_var).any(|dir| {
            let candidate = dir.join(name);
            is_executable_file(&candidate)
        })
    }

    fn is_executable_file(path: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
    }

    fn detect_backend() -> Option<LinuxImeBackend> {
        *DETECTED_BACKEND.get_or_init(|| {
            let gtk_im = std::env::var("GTK_IM_MODULE").ok();
            let qt_im = std::env::var("QT_IM_MODULE").ok();
            let xmod = std::env::var("XMODIFIERS").ok();
            let order = linux_ime_probe_order(gtk_im.as_deref(), qt_im.as_deref(), xmod.as_deref());
            order
                .into_iter()
                .find(|backend| binary_exists_in_path(backend.binary_name()))
        })
    }

    fn run_capture(program: &str, args: &[&str]) -> Option<String> {
        let output = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn switch_now_blocking() {
        let Some(backend) = detect_backend() else {
            return;
        };
        match backend {
            LinuxImeBackend::Fcitx5 | LinuxImeBackend::Fcitx4 => {
                let bin = backend.binary_name();
                if let Some(status) = run_capture(bin, &[])
                    && parse_fcitx_is_active(&status)
                {
                    let _ = Command::new(bin)
                        .arg("-c")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
            }
            LinuxImeBackend::IBus => {
                let Some(current) = run_capture("ibus", &["engine"]) else {
                    return;
                };
                let target = {
                    let mut pref = PREFERRED_IBUS_XKB.lock();
                    if pref.is_none()
                        && !current.trim().is_empty()
                        && !current.trim().starts_with("xkb:")
                        && let Some(list) = run_capture("ibus", &["list-engine"])
                    {
                        *pref = Some(pick_ibus_xkb_engine(&list));
                    }
                    plan_ibus_switch(&current, &mut pref).map(str::to_string)
                };
                if let Some(engine) = target {
                    let _ = Command::new("ibus")
                        .args(["engine", &engine])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
            }
        }
    }

    #[cfg_attr(
        test,
        allow(
            dead_code,
            reason = "compiled under test builds to verify Linux IME integration without mutating host IME"
        )
    )]
    pub(super) fn schedule_switch_to_english(alive: Arc<AtomicBool>, cx: &mut App) {
        // Fast check before even touching the background executor when no IME CLI is installed.
        if let Some(None) = DETECTED_BACKEND.get() {
            return;
        }
        if IN_FLIGHT
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        cx.background_executor()
            .spawn(async move {
                let _guard = InFlightGuard;
                if !alive.load(Ordering::Acquire) {
                    return;
                }
                switch_now_blocking();
            })
            .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_conversion_mode_clears_native_fullshape_katakana_and_symbol_bits() {
        // Microsoft Pinyin Chinese mode (`IME_CMODE_NATIVE | IME_CMODE_SYMBOL = 0x0401`).
        assert_eq!(
            clear_non_ascii_conversion_mode(IME_CMODE_NATIVE | IME_CMODE_SYMBOL),
            Some(0)
        );
        // Japanese Hiragana (`IME_CMODE_NATIVE | IME_CMODE_FULLSHAPE`).
        assert_eq!(
            clear_non_ascii_conversion_mode(IME_CMODE_NATIVE | IME_CMODE_FULLSHAPE),
            Some(0)
        );
        // Katakana with extra unrelated bit preserved.
        assert_eq!(
            clear_non_ascii_conversion_mode(IME_CMODE_KATAKANA | 0x0010),
            Some(0x0010)
        );
        // Pure alphanumeric/ASCII mode is a fast no-op.
        assert_eq!(clear_non_ascii_conversion_mode(0), None);
        assert_eq!(clear_non_ascii_conversion_mode(0x0010), None);
    }

    #[test]
    fn windows_primary_lang_classification_preserves_latin_and_cjk_semantics() {
        // Western Latin layouts stay untouched.
        assert!(is_latin_script_primary_lang(LANG_ENGLISH));
        assert!(is_latin_script_primary_lang(0x07)); // German
        assert!(is_latin_script_primary_lang(0x0c)); // French
        assert!(is_latin_script_primary_lang(0x0a)); // Spanish
        assert!(is_latin_script_primary_lang(0x15)); // Polish

        // Non-Latin layouts are recognized as needing English fallback when no IME owns them.
        assert!(!is_latin_script_primary_lang(0x19)); // Russian
        assert!(!is_latin_script_primary_lang(0x01)); // Arabic
        assert!(!is_latin_script_primary_lang(0x0d)); // Hebrew
        assert!(!is_latin_script_primary_lang(0x08)); // Greek
        assert!(!is_latin_script_primary_lang(0x1e)); // Thai

        // CJK IME languages are classified explicitly.
        assert!(is_cjk_ime_primary_lang(LANG_CHINESE));
        assert!(is_cjk_ime_primary_lang(LANG_JAPANESE));
        assert!(is_cjk_ime_primary_lang(LANG_KOREAN));
        assert!(!is_cjk_ime_primary_lang(LANG_ENGLISH));
    }

    #[test]
    fn linux_ime_probe_order_respects_env_hints() {
        assert_eq!(
            linux_ime_probe_order(Some("ibus"), None, None),
            [
                LinuxImeBackend::IBus,
                LinuxImeBackend::Fcitx5,
                LinuxImeBackend::Fcitx4
            ]
        );
        assert_eq!(
            linux_ime_probe_order(None, None, Some("@im=fcitx")),
            [
                LinuxImeBackend::Fcitx5,
                LinuxImeBackend::Fcitx4,
                LinuxImeBackend::IBus
            ]
        );
        assert_eq!(
            linux_ime_probe_order(None, Some("fcitx5"), None),
            [
                LinuxImeBackend::Fcitx5,
                LinuxImeBackend::Fcitx4,
                LinuxImeBackend::IBus
            ]
        );
        assert_eq!(
            linux_ime_probe_order(None, None, None),
            [
                LinuxImeBackend::Fcitx5,
                LinuxImeBackend::Fcitx4,
                LinuxImeBackend::IBus
            ]
        );
    }

    #[test]
    fn fcitx_active_status_parsing_is_strict() {
        assert!(parse_fcitx_is_active("2\n"));
        assert!(parse_fcitx_is_active(" 2 "));
        assert!(!parse_fcitx_is_active("1\n"));
        assert!(!parse_fcitx_is_active("0\n"));
        assert!(!parse_fcitx_is_active(""));
    }

    #[test]
    fn ibus_engine_planning_remembers_user_xkb_layout_and_switches_from_cjk() {
        let mut preferred = None;
        // Already on an XKB layout (e.g. UK English): no-op, remembers preferred layout.
        assert_eq!(plan_ibus_switch("xkb:gb::eng\n", &mut preferred), None);
        assert_eq!(preferred.as_deref(), Some("xkb:gb::eng"));

        // Switched to Chinese libpinyin: switches back to remembered UK XKB layout.
        assert_eq!(
            plan_ibus_switch("libpinyin\n", &mut preferred),
            Some("xkb:gb::eng")
        );

        // Fresh state without prior XKB observation falls back to US English.
        let mut fresh = None;
        assert_eq!(plan_ibus_switch("rime\n", &mut fresh), Some("xkb:us::eng"));
        assert_eq!(plan_ibus_switch("   ", &mut fresh), None);
    }

    #[test]
    fn ibus_list_engine_picker_prefers_us_eng_then_eng_then_first_xkb() {
        let sample = "\
language: Chinese
  libpinyin - Intelligent Pinyin
language: English
  xkb:gb::eng - English (UK)
  xkb:us::eng - English (US)
";
        assert_eq!(pick_ibus_xkb_engine(sample), "xkb:us::eng");

        let uk_only = "\
language: German
  xkb:de::ger - German
language: English
  xkb:gb::eng - English (UK)
";
        assert_eq!(pick_ibus_xkb_engine(uk_only), "xkb:gb::eng");

        let de_only = "  xkb:de::ger - German\n";
        assert_eq!(pick_ibus_xkb_engine(de_only), "xkb:de::ger");

        assert_eq!(pick_ibus_xkb_engine("libpinyin\n"), "xkb:us::eng");
    }
}
