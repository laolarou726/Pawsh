//! Supported UI locales, CLDR pluralization categories, fallback negotiation chains,
//! and native OS / environment locale detection.

use serde::{Deserialize, Serialize};
use std::fmt;

/// CLDR-inspired grammatical plural categories used by template pluralization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluralCategory {
    Zero,
    One,
    Other,
}

/// Supported UI locales in Pawsh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Locale {
    #[default]
    #[serde(rename = "en", alias = "en-US", alias = "en_US")]
    En = 0,
    #[serde(
        rename = "zh-CN",
        alias = "zh_CN",
        alias = "zh",
        alias = "zh-Hans",
        alias = "zh-cn"
    )]
    ZhCn = 1,
}

impl Locale {
    /// Total number of supported UI locales.
    pub const COUNT: usize = 2;

    /// Ordered list of all supported UI locales.
    pub const ALL: [Self; Self::COUNT] = [Self::En, Self::ZhCn];

    /// Zero-based dense array index (`0..Self::COUNT`) for table indexing.
    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Decodes a raw `u8` discriminant stored in an atomic locale cell, defaulting cleanly
    /// to [`Self::En`] on out-of-range values.
    #[inline]
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::ZhCn,
            _ => Self::En,
        }
    }

    /// Canonical BCP-47 locale tag (`"en"` or `"zh-CN"`).
    #[inline]
    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhCn => "zh-CN",
        }
    }

    /// Endonym shown in the language selector UI.
    #[inline]
    pub const fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::ZhCn => "简体中文",
        }
    }

    /// Ordered locale fallback chain terminating at [`Self::En`].
    #[inline]
    pub const fn fallback_chain(self) -> &'static [Self] {
        match self {
            Self::En => &[Self::En],
            Self::ZhCn => &[Self::ZhCn, Self::En],
        }
    }

    /// Maps an unsigned integer cardinal `count` to this locale's [`PluralCategory`].
    #[inline]
    pub const fn plural_category(self, count: u64) -> PluralCategory {
        match self {
            Self::En => {
                if count == 1 {
                    PluralCategory::One
                } else {
                    PluralCategory::Other
                }
            }
            Self::ZhCn => PluralCategory::Other,
        }
    }

    /// Leniently parses a locale string (e.g. `"en"`, `"en_US.UTF-8"`, `"zh-CN"`, `"zh_CN"`, `"zh-Hans"`).
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        // Strip encoding/modifier suffixes such as `.UTF-8` or `@euro`.
        let base = trimmed
            .split(['.', '@'])
            .next()
            .unwrap_or(trimmed)
            .to_ascii_lowercase();
        let normalized = base.replace('_', "-");
        if normalized == "en" || normalized.starts_with("en-") {
            Some(Self::En)
        } else if normalized == "zh" || normalized.starts_with("zh-") {
            Some(Self::ZhCn)
        } else {
            None
        }
    }

    /// Best-effort OS / environment locale detection, falling back cleanly to [`Locale::En`].
    pub fn detect_system() -> Self {
        #[cfg(target_os = "macos")]
        let macos_native = detect_macos_system_locale;
        #[cfg(not(target_os = "macos"))]
        let macos_native = || None;

        #[cfg(target_os = "windows")]
        let windows_native = detect_windows_system_locale;
        #[cfg(not(target_os = "windows"))]
        let windows_native = || None;

        detect_system_with(|var| std::env::var(var).ok(), macos_native, windows_native)
    }
}

fn detect_system_with<E, M, W>(get_env: E, macos_native: M, windows_native: W) -> Locale
where
    E: Fn(&str) -> Option<String>,
    M: FnOnce() -> Option<Locale>,
    W: FnOnce() -> Option<Locale>,
{
    // 1. Explicit Pawsh override always wins on every platform.
    if let Some(val) = get_env("PAWSH_LOCALE")
        && let Some(locale) = Locale::parse(&val)
    {
        return locale;
    }

    // 2. On macOS, query the system preferred display languages BEFORE POSIX env vars so GUI
    //    launches (no `LANG`) and Terminal launches (where shell profiles often set `LANG=en_US`
    //    or region-derived `LANG=zh_CN` contradicting Display Language) both match System Settings.
    if let Some(locale) = macos_native() {
        return locale;
    }

    // 3. Standard POSIX locale env vars.
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(val) = get_env(var)
            && let Some(locale) = Locale::parse(&val)
        {
            return locale;
        }
    }

    // 4. Native Win32 UI language detection on Windows.
    if let Some(locale) = windows_native() {
        return locale;
    }

    Locale::En
}

/// Returns the first supported [`Locale`] from an ordered list of preferred language tags
/// (e.g. from macOS `CFLocaleCopyPreferredLanguages()`).
#[cfg(any(target_os = "macos", test))]
fn parse_preferred_languages<S: AsRef<str>>(languages: &[S]) -> Option<Locale> {
    languages.iter().find_map(|tag| Locale::parse(tag.as_ref()))
}

#[cfg(target_os = "macos")]
fn detect_macos_system_locale() -> Option<Locale> {
    use std::ffi::{CStr, c_char, c_void};

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFLocaleCopyPreferredLanguages() -> *const c_void;
        fn CFArrayGetCount(the_array: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(the_array: *const c_void, idx: isize) -> *const c_void;
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFStringGetCStringPtr(the_string: *const c_void, encoding: u32) -> *const c_char;
        fn CFStringGetLength(the_string: *const c_void) -> isize;
        fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
        fn CFStringGetCString(
            the_string: *const c_void,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(cf: *const c_void);
    }

    struct CfRef(*const c_void);

    impl Drop for CfRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `CfRef` owns a +1 retained CoreFoundation object returned by a Copy API.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    // SAFETY: `CFLocaleCopyPreferredLanguages` takes no arguments and returns a +1 retained
    // `CFArrayRef` of `CFStringRef` items (or NULL).
    let raw_array = unsafe { CFLocaleCopyPreferredLanguages() };
    if raw_array.is_null() {
        return None;
    }
    let array = CfRef(raw_array);

    // SAFETY: `CFStringGetTypeID` returns the immutable type ID for `CFString`.
    let string_type_id = unsafe { CFStringGetTypeID() };
    // SAFETY: `array.0` is a valid non-null `CFArrayRef` owned by `array`.
    let count = unsafe { CFArrayGetCount(array.0) };
    if count <= 0 {
        return None;
    }

    let mut languages = Vec::with_capacity(count.cast_unsigned());
    for idx in 0..count {
        // SAFETY: `idx` is within `0..count` for the non-null `CFArrayRef`.
        let item = unsafe { CFArrayGetValueAtIndex(array.0, idx) };
        // SAFETY: `item` is null-checked before querying its CoreFoundation type ID.
        if item.is_null() || unsafe { CFGetTypeID(item) } != string_type_id {
            continue;
        }

        // Fast path: direct UTF-8 pointer when the CFString stores UTF-8 internally.
        // SAFETY: `item` has been verified to be a non-null `CFStringRef`.
        let c_ptr = unsafe { CFStringGetCStringPtr(item, K_CF_STRING_ENCODING_UTF8) };
        if !c_ptr.is_null() {
            // SAFETY: Non-null pointer returned by `CFStringGetCStringPtr` is NUL-terminated
            // UTF-8 valid for the lifetime of `array`.
            let c_str = unsafe { CStr::from_ptr(c_ptr) };
            languages.push(c_str.to_string_lossy().into_owned());
            continue;
        }

        // Fallback path: required for UTF-16-backed CFStrings where `CFStringGetCStringPtr` returns NULL.
        // SAFETY: `item` has been verified to be a non-null `CFStringRef`.
        let len = unsafe { CFStringGetLength(item) };
        // SAFETY: `len` is the UTF-16 code unit length of `item`.
        let max_bytes =
            unsafe { CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) };
        let Some(buf_size) = max_bytes.checked_add(1).filter(|&n| n > 0) else {
            continue;
        };
        let mut buf = vec![0u8; buf_size.cast_unsigned()];
        // SAFETY: `buf` has capacity `buf_size` bytes for the NUL-terminated UTF-8 output.
        let ok = unsafe {
            CFStringGetCString(
                item,
                buf.as_mut_ptr().cast::<c_char>(),
                buf_size,
                K_CF_STRING_ENCODING_UTF8,
            )
        };
        if ok != 0
            && let Ok(c_str) = CStr::from_bytes_until_nul(&buf)
        {
            languages.push(c_str.to_string_lossy().into_owned());
        }
    }

    parse_preferred_languages(&languages)
}

#[cfg(target_os = "windows")]
fn detect_windows_system_locale() -> Option<Locale> {
    const MUI_LANGUAGE_NAME: u32 = 0x8;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
        fn GetUserPreferredUILanguages(
            dw_flags: u32,
            pul_num_languages: *mut u32,
            pwsz_languages_buffer: *mut u16,
            pcch_languages_buffer: *mut u32,
        ) -> i32;
    }

    // Honor explicit Windows locale env hints first (e.g. tests or launcher overrides).
    for var in ["LANGUAGE", "VSLANG"] {
        if let Ok(val) = std::env::var(var) {
            if val == "2052" || val.eq_ignore_ascii_case("zh-cn") {
                return Some(Locale::ZhCn);
            }
            if let Some(loc) = Locale::parse(&val) {
                return Some(loc);
            }
        }
    }

    // SAFETY: `GetUserDefaultUILanguage` takes no pointers and always succeeds.
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    if let Some(loc) = parse_windows_lang_id(lang_id) {
        return Some(loc);
    }

    // Fallback: inspect the ordered MUI preferred UI language multi-string list.
    let mut num_langs: u32 = 0;
    let mut buf_len: u32 = 0;
    // SAFETY: Null buffer queries the required UTF-16 code-unit length into `buf_len`.
    let ok = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &raw mut num_langs,
            std::ptr::null_mut(),
            &raw mut buf_len,
        )
    };
    if ok != 0 && buf_len > 0 {
        let mut buf = vec![0u16; buf_len as usize];
        // SAFETY: `buf` has capacity `buf_len` UTF-16 code units as reported above.
        let ok = unsafe {
            GetUserPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &raw mut num_langs,
                buf.as_mut_ptr(),
                &raw mut buf_len,
            )
        };
        if ok != 0 {
            let valid_len = (buf_len as usize).min(buf.len());
            if let Some(loc) = parse_windows_ui_languages(&buf[..valid_len]) {
                return Some(loc);
            }
        }
    }

    None
}

/// Maps a Win32 `LANGID` primary language sub-field (`lang_id & 0x03FF`) to a supported [`Locale`].
#[cfg(any(target_os = "windows", test))]
fn parse_windows_lang_id(lang_id: u16) -> Option<Locale> {
    match lang_id & 0x03FF {
        0x04 => Some(Locale::ZhCn), // LANG_CHINESE (zh-CN, zh-SG, zh-TW, zh-HK, ...)
        0x09 => Some(Locale::En),   // LANG_ENGLISH (en-US, en-GB, ...)
        _ => None,
    }
}

/// Parses a Win32 double-NUL-terminated UTF-16 `MUI_LANGUAGE_NAME` multi-string buffer.
#[cfg(any(target_os = "windows", test))]
fn parse_windows_ui_languages(multi_sz: &[u16]) -> Option<Locale> {
    for slice in multi_sz.split(|&ch| ch == 0) {
        if slice.is_empty() {
            break;
        }
        let tag = String::from_utf16_lossy(slice);
        if let Some(loc) = Locale::parse(&tag) {
            return Some(loc);
        }
    }
    None
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_parsing_and_serde_roundtrip() {
        assert_eq!(Locale::parse("en"), Some(Locale::En));
        assert_eq!(Locale::parse("en_US.UTF-8"), Some(Locale::En));
        assert_eq!(Locale::parse("zh-CN"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("zh_CN.UTF-8"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("zh-Hans"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("zh-Hans-CN"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("fr-FR"), None);
        assert_eq!(Locale::parse(""), None);

        assert_eq!(Locale::En.index(), 0);
        assert_eq!(Locale::ZhCn.index(), 1);
        assert_eq!(Locale::from_u8(0), Locale::En);
        assert_eq!(Locale::from_u8(1), Locale::ZhCn);
        assert_eq!(Locale::from_u8(99), Locale::En);
        assert_eq!(Locale::En.fallback_chain(), &[Locale::En]);
        assert_eq!(Locale::ZhCn.fallback_chain(), &[Locale::ZhCn, Locale::En]);

        assert_eq!(Locale::En.plural_category(0), PluralCategory::Other);
        assert_eq!(Locale::En.plural_category(1), PluralCategory::One);
        assert_eq!(Locale::En.plural_category(2), PluralCategory::Other);
        assert_eq!(Locale::ZhCn.plural_category(1), PluralCategory::Other);
        assert_eq!(Locale::ZhCn.plural_category(5), PluralCategory::Other);

        assert_eq!(parse_windows_lang_id(0x0804), Some(Locale::ZhCn));
        assert_eq!(parse_windows_lang_id(0x0409), Some(Locale::En));
        assert_eq!(parse_windows_lang_id(0x0411), None);

        let zh_multi: Vec<u16> = "zh-CN\0en-US\0\0".encode_utf16().collect();
        assert_eq!(parse_windows_ui_languages(&zh_multi), Some(Locale::ZhCn));
        let fallback_multi: Vec<u16> = "fr-FR\0zh-Hans-CN\0\0".encode_utf16().collect();
        assert_eq!(
            parse_windows_ui_languages(&fallback_multi),
            Some(Locale::ZhCn)
        );
        let en_multi: Vec<u16> = "en-GB\0\0".encode_utf16().collect();
        assert_eq!(parse_windows_ui_languages(&en_multi), Some(Locale::En));

        let en_json = serde_json::to_string(&Locale::En).unwrap();
        let zh_json = serde_json::to_string(&Locale::ZhCn).unwrap();
        assert_eq!(en_json, "\"en\"");
        assert_eq!(zh_json, "\"zh-CN\"");
        assert_eq!(
            serde_json::from_str::<Locale>("\"zh_CN\"").unwrap(),
            Locale::ZhCn
        );
        assert_eq!(
            serde_json::from_str::<Locale>("\"zh\"").unwrap(),
            Locale::ZhCn
        );
    }

    #[test]
    fn macos_preferred_languages_and_detection_precedence() {
        // BCP-47 tags returned by `CFLocaleCopyPreferredLanguages()` on macOS.
        assert_eq!(
            parse_preferred_languages(&["zh-Hans-CN", "en-CN"]),
            Some(Locale::ZhCn)
        );
        assert_eq!(
            parse_preferred_languages(&["zh-Hans-US", "en-US"]),
            Some(Locale::ZhCn)
        );
        assert_eq!(
            parse_preferred_languages(&["zh-Hans", "en"]),
            Some(Locale::ZhCn)
        );
        assert_eq!(
            parse_preferred_languages(&["zh-Hant-TW", "en-TW"]),
            Some(Locale::ZhCn)
        );
        assert_eq!(
            parse_preferred_languages(&["zh-Hans-CN@calendar=chinese", "en-US"]),
            Some(Locale::ZhCn)
        );
        assert_eq!(
            parse_preferred_languages(&["en-CN", "zh-Hans-CN"]),
            Some(Locale::En)
        );
        assert_eq!(
            parse_preferred_languages(&["en-US", "zh-Hans-CN"]),
            Some(Locale::En)
        );
        assert_eq!(
            parse_preferred_languages(&["ja-JP", "zh-Hans-JP", "en-JP"]),
            Some(Locale::ZhCn)
        );
        assert_eq!(parse_preferred_languages(&["fr-FR", "de-DE"]), None);
        assert_eq!(parse_preferred_languages::<&str>(&[]), None);

        // `PAWSH_LOCALE` overrides macOS native display language and POSIX env vars.
        let env_override = |k: &str| match k {
            "PAWSH_LOCALE" => Some("zh-CN".to_string()),
            "LC_ALL" | "LANG" => Some("en_US.UTF-8".to_string()),
            _ => None,
        };
        assert_eq!(
            detect_system_with(env_override, || Some(Locale::En), || Some(Locale::En)),
            Locale::ZhCn
        );

        // macOS native display language (`ZhCn`) beats conflicting shell `LC_ALL` / `LANG`.
        let en_shell = |k: &str| match k {
            "LC_ALL" | "LANG" => Some("en_US.UTF-8".to_string()),
            _ => None,
        };
        assert_eq!(
            detect_system_with(en_shell, || Some(Locale::ZhCn), || None),
            Locale::ZhCn
        );

        // macOS native display language (`En`, e.g. `en-CN`) beats region-derived `LANG=zh_CN.UTF-8`.
        let zh_region_shell = |k: &str| match k {
            "LANG" => Some("zh_CN.UTF-8".to_string()),
            _ => None,
        };
        assert_eq!(
            detect_system_with(zh_region_shell, || Some(Locale::En), || None),
            Locale::En
        );

        // When macOS native returns None (unsupported preferred languages), fall back to POSIX env, then En.
        let zh_messages = |k: &str| match k {
            "LC_MESSAGES" => Some("zh_CN.UTF-8".to_string()),
            _ => None,
        };
        assert_eq!(
            detect_system_with(zh_messages, || None, || None),
            Locale::ZhCn
        );
        assert_eq!(detect_system_with(|_| None, || None, || None), Locale::En);

        // Windows / Linux path preserves POSIX env -> Windows native -> En precedence.
        assert_eq!(
            detect_system_with(zh_messages, || None, || Some(Locale::En)),
            Locale::ZhCn
        );
        assert_eq!(
            detect_system_with(|_| None, || None, || Some(Locale::ZhCn)),
            Locale::ZhCn
        );
    }
}
