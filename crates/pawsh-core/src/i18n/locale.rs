//! Data-driven UI locales backed by Unicode BCP-47 [`unic_langid::LanguageIdentifier`],
//! dynamic BCP-47 fallback chains, folder discovery, CLDR pluralization categories, and native
//! OS / environment locale detection.

use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use std::fmt;
use std::path::Path;
use std::sync::OnceLock;
use unic_langid::LanguageIdentifier;

/// Maximum number of distinct interned locales allowed in a single process to bound leaked
/// static metadata slices cleanly.
const MAX_INTERNED_LOCALES: usize = 512;

/// Maximum byte size accepted for a single external `.ftl` resource file (`2 MiB`).
pub const MAX_FTL_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Maximum number of `.ftl` files accepted inside a single `<lang>/` locale pack folder.
pub const MAX_FTL_FILES_PER_LOCALE: usize = 256;

/// Maximum byte size accepted for a `<lang>/locale.toml` metadata file (`16 KiB`).
pub const MAX_LOCALE_META_BYTES: u64 = 16 * 1024;

/// CLDR-inspired grammatical plural categories used by legacy template pluralization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluralCategory {
    Zero,
    One,
    Other,
}

/// Static/interned metadata describing a registered BCP-47 locale.
#[derive(Clone, Debug)]
struct LocaleEntry {
    tag: &'static str,
    native_name: &'static str,
    badge: &'static str,
    lang_id: LanguageIdentifier,
    available: bool,
}

struct LocaleStore {
    entries: Vec<LocaleEntry>,
    /// Case-folded canonical BCP-47 tag -> dense `Locale(u16)` ID.
    by_lower_tag: FxHashMap<String, u16>,
}

impl LocaleStore {
    fn new() -> Self {
        let en_id: LanguageIdentifier = "en".parse().unwrap_or_default();
        let zh_cn_id: LanguageIdentifier = "zh-CN".parse().unwrap_or_default();
        let mut by_lower_tag = FxHashMap::default();
        by_lower_tag.insert("en".to_string(), 0);
        by_lower_tag.insert("zh-cn".to_string(), 1);
        Self {
            entries: vec![
                LocaleEntry {
                    tag: "en",
                    native_name: "English",
                    badge: "EN",
                    lang_id: en_id,
                    available: true,
                },
                LocaleEntry {
                    tag: "zh-CN",
                    native_name: "简体中文",
                    badge: "中",
                    lang_id: zh_cn_id,
                    available: true,
                },
            ],
            by_lower_tag,
        }
    }

    fn intern(
        &mut self,
        lang_id: LanguageIdentifier,
        custom_native_name: Option<&str>,
        mark_available: bool,
    ) -> Option<Locale> {
        let canonical = lang_id.to_string();
        let lower = canonical.to_ascii_lowercase();

        if let Some(&id) = self.by_lower_tag.get(&lower) {
            if let Some(entry) = self.entries.get_mut(usize::from(id)) {
                if mark_available {
                    entry.available = true;
                }
                if let Some(name) = custom_native_name.map(str::trim).filter(|s| !s.is_empty())
                    && entry.native_name == entry.tag
                {
                    entry.native_name = Box::leak(name.to_string().into_boxed_str());
                }
            }
            return Some(Locale(id));
        }

        if self.entries.len() >= MAX_INTERNED_LOCALES {
            return None;
        }
        let Ok(id) = u16::try_from(self.entries.len()) else {
            return None;
        };

        let (default_name, default_badge) = default_endonym_and_badge(&canonical, &lang_id);
        let tag_static: &'static str = Box::leak(canonical.into_boxed_str());
        let native_static: &'static str =
            match custom_native_name.map(str::trim).filter(|s| !s.is_empty()) {
                Some(custom) => Box::leak(custom.to_string().into_boxed_str()),
                None => default_name.unwrap_or(tag_static),
            };
        let badge_static: &'static str = if let Some(b) = default_badge {
            b
        } else {
            let lang_upper = lang_id.language.as_str().to_ascii_uppercase();
            let short = if lang_upper.len() > 3 {
                lang_upper[..3].to_string()
            } else {
                lang_upper
            };
            Box::leak(short.into_boxed_str())
        };

        self.entries.push(LocaleEntry {
            tag: tag_static,
            native_name: native_static,
            badge: badge_static,
            lang_id,
            available: mark_available,
        });
        self.by_lower_tag.insert(lower, id);
        Some(Locale(id))
    }
}

fn default_endonym_and_badge(
    canonical_tag: &str,
    lang_id: &LanguageIdentifier,
) -> (Option<&'static str>, Option<&'static str>) {
    match canonical_tag {
        "en" => (Some("English"), Some("EN")),
        "zh-CN" | "zh-Hans" | "zh-Hans-CN" => (Some("简体中文"), Some("中")),
        "zh-TW" | "zh-Hant" | "zh-Hant-TW" => (Some("繁體中文"), Some("繁")),
        "zh-HK" | "zh-Hant-HK" => (Some("繁體中文（香港）"), Some("繁")),
        "zh" => (Some("中文"), Some("中")),
        "ja" => (Some("日本語"), Some("日")),
        "ko" => (Some("한국어"), Some("한")),
        "de" => (Some("Deutsch"), Some("DE")),
        "fr" => (Some("Français"), Some("FR")),
        "es" => (Some("Español"), Some("ES")),
        "pt-BR" => (Some("Português (Brasil)"), Some("PT")),
        "pt" => (Some("Português"), Some("PT")),
        "it" => (Some("Italiano"), Some("IT")),
        "ru" => (Some("Русский"), Some("RU")),
        "nl" => (Some("Nederlands"), Some("NL")),
        "pl" => (Some("Polski"), Some("PL")),
        "tr" => (Some("Türkçe"), Some("TR")),
        "vi" => (Some("Tiếng Việt"), Some("VI")),
        "uk" => (Some("Українська"), Some("UK")),
        "ar" => (Some("العربية"), Some("AR")),
        "sv" => (Some("Svenska"), Some("SV")),
        _ => match lang_id.language.as_str() {
            "ja" => (Some("日本語"), Some("日")),
            "ko" => (Some("한국어"), Some("한")),
            "de" => (Some("Deutsch"), Some("DE")),
            "fr" => (Some("Français"), Some("FR")),
            "es" => (Some("Español"), Some("ES")),
            "pt" => (Some("Português"), Some("PT")),
            "it" => (Some("Italiano"), Some("IT")),
            "ru" => (Some("Русский"), Some("RU")),
            _ => (None, None),
        },
    }
}

fn locale_store() -> &'static RwLock<LocaleStore> {
    static STORE: OnceLock<RwLock<LocaleStore>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(LocaleStore::new()))
}

/// Data-driven BCP-47 UI locale handle (`Copy`, 2 bytes) backed by a global interned table
/// with [`Locale::En`] (`0`) and [`Locale::ZhCn`] (`1`) always pre-registered.
///
/// Adding a new language requires zero changes to this type — any valid BCP-47 tag (such as
/// `"ja"`, `"ko"`, `"de"`, `"fr"`, `"zh-TW"`) can be discovered from `locales/<lang>/` folders
/// or registered dynamically at runtime.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Locale(u16);

impl Default for Locale {
    #[inline]
    fn default() -> Self {
        Self::En
    }
}

impl fmt::Debug for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::En => f.write_str("Locale::En"),
            Self::ZhCn => f.write_str("Locale::ZhCn"),
            other => write!(f, "Locale({:?})", other.code()),
        }
    }
}

impl Locale {
    /// Built-in English (`en`) locale (index `0`).
    #[expect(
        non_upper_case_globals,
        reason = "source-compatible associated constant preserving historic Locale::En enum variant name"
    )]
    pub const En: Self = Self(0);

    /// Built-in Simplified Chinese (`zh-CN`) locale (index `1`).
    #[expect(
        non_upper_case_globals,
        reason = "source-compatible associated constant preserving historic Locale::ZhCn enum variant name"
    )]
    pub const ZhCn: Self = Self(1);

    /// Number of built-in locales shipped directly in Pawsh (`en`, `zh-CN`).
    pub const COUNT: usize = 2;

    /// Ordered list of Pawsh's built-in locales (`en`, `zh-CN`).
    ///
    /// UI selectors should iterate [`Locale::available`] so any dynamically discovered or
    /// community-added locale folders appear automatically.
    pub const ALL: [Self; Self::COUNT] = [Self::En, Self::ZhCn];

    /// Zero-based dense array index (`0` = `en`, `1` = `zh-CN`, `2+` = dynamic BCP-47 locales).
    #[inline]
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// Raw `u16` interned identifier stored in lock-free atomic locale cells.
    #[inline]
    pub const fn as_u16(self) -> u16 {
        self.0
    }

    /// Returns `true` for the built-in locales (`en` and `zh-CN`).
    #[inline]
    pub const fn is_builtin(self) -> bool {
        self.0 < 2
    }

    /// Decodes a raw `u16` identifier stored in an atomic locale cell, defaulting cleanly
    /// to [`Self::En`] on out-of-range values.
    #[inline]
    pub fn from_u16(raw: u16) -> Self {
        match raw {
            0 => Self::En,
            1 => Self::ZhCn,
            id => {
                let guard = locale_store().read();
                if usize::from(id) < guard.entries.len() {
                    Self(id)
                } else {
                    Self::En
                }
            }
        }
    }

    /// Decodes a raw `u8` discriminant stored in an atomic locale cell, defaulting cleanly
    /// to [`Self::En`] on out-of-range values.
    #[inline]
    pub fn from_u8(raw: u8) -> Self {
        Self::from_u16(u16::from(raw))
    }

    /// Canonical BCP-47 locale tag (e.g. `"en"`, `"zh-CN"`, `"ja"`, `"zh-TW"`).
    #[inline]
    pub fn code(self) -> &'static str {
        match self.0 {
            0 => "en",
            1 => "zh-CN",
            id => {
                let guard = locale_store().read();
                guard
                    .entries
                    .get(usize::from(id))
                    .map_or("en", |entry| entry.tag)
            }
        }
    }

    /// Endonym shown in the language selector UI (e.g. `"English"`, `"简体中文"`, `"日本語"`).
    #[inline]
    pub fn native_name(self) -> &'static str {
        match self.0 {
            0 => "English",
            1 => "简体中文",
            id => {
                let guard = locale_store().read();
                guard
                    .entries
                    .get(usize::from(id))
                    .map_or("English", |entry| entry.native_name)
            }
        }
    }

    /// Short badge glyph shown in compact language cards (e.g. `"EN"`, `"中"`, `"日"`, `"FR"`).
    #[inline]
    pub fn badge(self) -> &'static str {
        match self.0 {
            0 => "EN",
            1 => "中",
            id => {
                let guard = locale_store().read();
                guard
                    .entries
                    .get(usize::from(id))
                    .map_or("EN", |entry| entry.badge)
            }
        }
    }

    /// Parsed Unicode BCP-47 [`LanguageIdentifier`] for Fluent bundle construction and
    /// language negotiation.
    #[inline]
    pub fn lang_id(self) -> LanguageIdentifier {
        let guard = locale_store().read();
        guard.entries.get(usize::from(self.0)).map_or_else(
            || "en".parse().unwrap_or_default(),
            |entry| entry.lang_id.clone(),
        )
    }

    /// Ordered list of all globally available UI locales (built-in `en` and `zh-CN` plus any
    /// locales registered globally via folder discovery or [`Self::register`]).
    pub fn available() -> Vec<Self> {
        let guard = locale_store().read();
        guard
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.available)
            .filter_map(|(idx, _)| u16::try_from(idx).ok().map(Self))
            .collect()
    }

    /// Parses any valid BCP-47 locale tag (e.g. `"en"`, `"zh-CN"`, `"ja"`, `"fr-CA"`, `"zh-HK"`)
    /// via `unic-langid`, interning it without mutating the global [`Self::available`] list.
    ///
    /// Built-in canonical aliases (`"en"` -> [`Self::En`], `"zh-CN"` / `"zh-Hans"` /
    /// `"zh-Hans-CN"` -> [`Self::ZhCn`]) normalize directly to their built-in constants.
    pub fn from_bcp47(raw: &str) -> Option<Self> {
        Self::intern_with_metadata(raw, None, false)
    }

    /// Registers a valid BCP-47 locale tag as globally available in [`Self::available`] with an
    /// optional custom endonym `native_name`.
    pub fn register(raw: &str, native_name: Option<&str>) -> Option<Self> {
        Self::intern_with_metadata(raw, native_name, true)
    }

    /// Parses and interns a BCP-47 tag with optional custom `native_name` and optional global
    /// availability flag.
    pub fn intern_with_metadata(
        raw: &str,
        native_name: Option<&str>,
        mark_global_available: bool,
    ) -> Option<Self> {
        let normalized = normalize_raw_locale_tag(raw)?;
        let lang_id: LanguageIdentifier = normalized.parse().ok()?;
        let canonical = lang_id.to_string();

        if canonical.eq_ignore_ascii_case("en") {
            return Some(Self::En);
        }
        if canonical.eq_ignore_ascii_case("zh-cn")
            || canonical.eq_ignore_ascii_case("zh-hans")
            || canonical.eq_ignore_ascii_case("zh-hans-cn")
        {
            return Some(Self::ZhCn);
        }

        let mut guard = locale_store().write();
        guard.intern(lang_id, native_name, mark_global_available)
    }

    /// Discovers `<lang>/` locale subdirectories under `locales_dir` containing at least one
    /// regular `.ftl` resource file, rejecting symlinks and bounding `locale.toml` reads.
    ///
    /// Reads optional `<lang>/locale.toml` (`native_name = "..."`) metadata when present and
    /// returns sorted `(canonical_bcp47_tag, optional_native_name)` pairs.
    pub fn discover_tags_in_dir(locales_dir: &Path) -> Vec<(String, Option<String>)> {
        let Ok(root_meta) = std::fs::symlink_metadata(locales_dir) else {
            return Vec::new();
        };
        if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
            return Vec::new();
        }
        let Ok(entries) = std::fs::read_dir(locales_dir) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let Ok(lang_id) = name.replace('_', "-").parse::<LanguageIdentifier>() else {
                continue;
            };
            let has_ftl = std::fs::read_dir(&path)
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .any(|f| {
                    let fp = f.path();
                    fp.extension().is_some_and(|ext| ext == "ftl")
                        && std::fs::symlink_metadata(&fp)
                            .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
                });
            if !has_ftl {
                continue;
            }
            let native_name = read_locale_meta_native_name(&path.join("locale.toml"));
            found.push((lang_id.to_string(), native_name));
        }

        found.sort_by(|(a, _), (b, _)| {
            let rank = |s: &str| match s {
                "en" => 0u8,
                "zh-CN" => 1u8,
                _ => 2u8,
            };
            rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
        });
        found
    }

    /// Ordered BCP-47 fallback chain terminating at [`Self::En`].
    ///
    /// - [`Self::En`] -> `&[Locale::En]` (zero allocation)
    /// - [`Self::ZhCn`] -> `&[Locale::ZhCn, Locale::En]` (zero allocation)
    /// - Any dynamic locale -> progressively strips variants, region, and script via
    ///   [`unic_langid::LanguageIdentifier`] before falling back to [`Self::En`]
    ///   (e.g. `zh-HK` → `zh` → `en`, `zh-Hant-TW` → `zh-Hant` → `zh` → `en`,
    ///   `fr-CA` → `fr` → `en`).
    #[inline]
    pub fn fallback_chain(self) -> Cow<'static, [Self]> {
        const EN_CHAIN: &[Locale] = &[Locale::En];
        const ZH_CN_CHAIN: &[Locale] = &[Locale::ZhCn, Locale::En];

        match self.0 {
            0 => Cow::Borrowed(EN_CHAIN),
            1 => Cow::Borrowed(ZH_CN_CHAIN),
            _ => Cow::Owned(self.compute_bcp47_fallback_chain()),
        }
    }

    /// Computes the dynamic BCP-47 fallback chain using [`LanguageIdentifier`] subtag truncation
    /// (variants → region → script → base language → `en`).
    fn compute_bcp47_fallback_chain(self) -> Vec<Self> {
        let mut chain = vec![self];
        let mut cursor = self.lang_id();

        if cursor.variants().len() > 0 {
            cursor.clear_variants();
            if let Some(loc) = Self::intern_raw_lang_id(cursor.clone())
                && !chain.contains(&loc)
            {
                chain.push(loc);
            }
        }

        if cursor.script.is_some() && cursor.region.is_some() {
            cursor.region = None;
            if let Some(loc) = Self::intern_raw_lang_id(cursor.clone())
                && !chain.contains(&loc)
            {
                chain.push(loc);
            }
        }

        if cursor.script.is_some() || cursor.region.is_some() {
            cursor.script = None;
            cursor.region = None;
            if let Some(loc) = Self::intern_raw_lang_id(cursor)
                && !chain.contains(&loc)
            {
                chain.push(loc);
            }
        }

        if !chain.contains(&Self::En) {
            chain.push(Self::En);
        }
        chain
    }

    /// Interns a `LanguageIdentifier` preserving its exact tag (e.g. `"zh"` stays `"zh"` for
    /// `zh-HK -> zh -> en` intermediate lookup, while `"en"` normalizes to [`Self::En`]).
    fn intern_raw_lang_id(lang_id: LanguageIdentifier) -> Option<Self> {
        let canonical = lang_id.to_string();
        if canonical.eq_ignore_ascii_case("en") {
            return Some(Self::En);
        }
        if canonical.eq_ignore_ascii_case("zh-cn") {
            return Some(Self::ZhCn);
        }
        let mut guard = locale_store().write();
        guard.intern(lang_id, None, false)
    }

    /// Maps an unsigned integer cardinal `count` to this locale's [`PluralCategory`].
    ///
    /// Note: Fluent `.ftl` messages evaluate full Unicode CLDR plural rules directly via
    /// `fluent-bundle` / `intl_pluralrules`; this helper backs legacy `{count, plural, ...}`
    /// dynamic templates.
    #[inline]
    pub fn plural_category(self, count: u64) -> PluralCategory {
        match self.0 {
            0 => {
                if count == 1 {
                    PluralCategory::One
                } else {
                    PluralCategory::Other
                }
            }
            1 => PluralCategory::Other,
            _ => match self.lang_id().language.as_str() {
                "zh" | "ja" | "ko" | "vi" | "th" | "id" | "ms" => PluralCategory::Other,
                _ => {
                    if count == 1 {
                        PluralCategory::One
                    } else {
                        PluralCategory::Other
                    }
                }
            },
        }
    }

    /// Leniently matches a locale string (e.g. `"en"`, `"en_US.UTF-8"`, `"zh-CN"`, `"zh_CN"`,
    /// `"zh-Hans"`) against the currently available locales ([`Self::available`]).
    pub fn parse(raw: &str) -> Option<Self> {
        let available = Self::available();
        Self::parse_against(raw, &available)
    }

    /// Leniently matches a locale string against an explicit slice of `available` locales using
    /// BCP-47 subtag matching (exact tag → language+script/region → primary language subtag).
    pub fn parse_against(raw: &str, available: &[Self]) -> Option<Self> {
        let normalized = normalize_raw_locale_tag(raw)?;
        let requested: LanguageIdentifier = normalized.parse().ok()?;
        let req_lower = requested.to_string().to_ascii_lowercase();

        // 1. Exact canonical match against available locales.
        if let Some(&exact) = available
            .iter()
            .find(|loc| loc.code().eq_ignore_ascii_case(&req_lower))
        {
            return Some(exact);
        }

        // 2. Same language + region match (e.g. `zh-Hans-CN` -> `zh-CN`, `zh-Hant-TW` -> `zh-TW`).
        if requested.region.is_some()
            && let Some(&matched) = available.iter().find(|loc| {
                let id = loc.lang_id();
                id.language == requested.language && id.region == requested.region
            })
        {
            return Some(matched);
        }

        // 3. Same language + script match.
        if requested.script.is_some()
            && let Some(&matched) = available.iter().find(|loc| {
                let id = loc.lang_id();
                id.language == requested.language && id.script == requested.script
            })
        {
            return Some(matched);
        }

        // 4. Primary language subtag match (e.g. `en-GB` -> `en`, `zh-Hans` -> `zh-CN`).
        available
            .iter()
            .copied()
            .find(|loc| loc.lang_id().language == requested.language)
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

/// Normalizes a raw locale string (stripping POSIX `.UTF-8` / `@modifier` suffixes and
/// replacing `_` with `-`). Returns `None` when empty or POSIX `"C"`/`"POSIX"`.
fn normalize_raw_locale_tag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed.split(['.', '@']).next().unwrap_or(trimmed).trim();
    if base.is_empty() || base.eq_ignore_ascii_case("c") || base.eq_ignore_ascii_case("posix") {
        return None;
    }
    Some(base.replace('_', "-"))
}

/// Reads a regular non-symlink UTF-8 file strictly bounded to `max_bytes` using `Read::take`
/// (preventing symlink escapes, special-file blocks, and OOM reads).
pub(crate) fn read_bounded_regular_file(path: &Path, max_bytes: u64) -> Result<String, String> {
    use std::io::Read as _;

    let sym_meta = std::fs::symlink_metadata(path).map_err(|err| err.to_string())?;
    if sym_meta.file_type().is_symlink() {
        return Err("symlinks are not permitted in locale packs".to_string());
    }
    if !sym_meta.file_type().is_file() {
        return Err("locale resource must be a regular file".to_string());
    }

    let file = std::fs::File::open(path).map_err(|err| err.to_string())?;
    let opened_meta = file.metadata().map_err(|err| err.to_string())?;
    if !opened_meta.file_type().is_file() {
        return Err("locale resource must be a regular file".to_string());
    }

    let cap_hint = usize::try_from(opened_meta.len().min(max_bytes)).unwrap_or(0);
    let mut buf = Vec::with_capacity(cap_hint);
    let limit = max_bytes.saturating_add(1);
    file.take(limit)
        .read_to_end(&mut buf)
        .map_err(|err| err.to_string())?;
    if (buf.len() as u64) > max_bytes {
        return Err(format!(
            "file exceeds maximum allowed size of {max_bytes} bytes"
        ));
    }

    String::from_utf8(buf).map_err(|err| format!("invalid UTF-8: {err}"))
}

/// Parses optional `native_name = "..."` from `locale.toml` content.
pub(crate) fn parse_locale_meta_native_name(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim() != "native_name" {
            continue;
        }
        let val = raw_val.trim();
        let unquoted = val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(val)
            .trim();
        if !unquoted.is_empty() {
            return Some(unquoted.to_string());
        }
    }
    None
}

/// Reads optional `native_name = "..."` from a `locales/<lang>/locale.toml` metadata file
/// (skipping symlinks and files exceeding [`MAX_LOCALE_META_BYTES`]).
fn read_locale_meta_native_name(path: &Path) -> Option<String> {
    let text = read_bounded_regular_file(path, MAX_LOCALE_META_BYTES).ok()?;
    parse_locale_meta_native_name(&text)
}

impl Serialize for Locale {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for Locale {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        let normalized = normalize_raw_locale_tag(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!("invalid BCP-47 locale tag `{raw}`"))
        })?;
        let lower = normalized.to_ascii_lowercase();
        match lower.as_str() {
            "en" | "en-us" => Ok(Self::En),
            "zh" | "zh-cn" | "zh-hans" | "zh-hans-cn" => Ok(Self::ZhCn),
            _ => Self::from_bcp47(&normalized).ok_or_else(|| {
                serde::de::Error::custom(format!("invalid BCP-47 locale tag `{raw}`"))
            }),
        }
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
        assert_eq!(Locale::En.fallback_chain().as_ref(), &[Locale::En]);
        assert_eq!(
            Locale::ZhCn.fallback_chain().as_ref(),
            &[Locale::ZhCn, Locale::En]
        );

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
        assert_eq!(
            serde_json::from_str::<Locale>("\"zh-Hans\"").unwrap(),
            Locale::ZhCn
        );
    }

    #[test]
    fn data_driven_bcp47_serde_fallback_chains_and_dir_discovery() {
        // Arbitrary valid BCP-47 tags round-trip cleanly through serde without enum changes.
        let ja: Locale = serde_json::from_str("\"ja\"").unwrap();
        assert_eq!(ja.code(), "ja");
        assert_eq!(ja.native_name(), "日本語");
        assert_eq!(ja.badge(), "日");
        assert_eq!(serde_json::to_string(&ja).unwrap(), "\"ja\"");

        let fr: Locale = serde_json::from_str("\"fr\"").unwrap();
        assert_eq!(fr.code(), "fr");
        assert_eq!(fr.native_name(), "Français");
        assert_eq!(serde_json::to_string(&fr).unwrap(), "\"fr\"");

        // Invalid tags are rejected cleanly.
        let _ = serde_json::from_str::<Locale>("\"\"").unwrap_err();
        let _ = serde_json::from_str::<Locale>("\"not a valid tag!!!\"").unwrap_err();

        // BCP-47 fallback chains via unic-langid: zh-HK -> zh -> en, zh-Hant-TW -> zh-Hant -> zh -> en.
        let zh_hk = Locale::from_bcp47("zh-HK").unwrap();
        let zh_hk_chain: Vec<&str> = zh_hk.fallback_chain().iter().map(|l| l.code()).collect();
        assert_eq!(zh_hk_chain, vec!["zh-HK", "zh", "en"]);

        let zh_hant_tw = Locale::from_bcp47("zh-Hant-TW").unwrap();
        let tw_chain: Vec<&str> = zh_hant_tw
            .fallback_chain()
            .iter()
            .map(|l| l.code())
            .collect();
        assert_eq!(tw_chain, vec!["zh-Hant-TW", "zh-Hant", "zh", "en"]);

        let fr_ca = Locale::from_bcp47("fr-CA").unwrap();
        let fr_chain: Vec<&str> = fr_ca.fallback_chain().iter().map(|l| l.code()).collect();
        assert_eq!(fr_chain, vec!["fr-CA", "fr", "en"]);

        // Matching against custom available sets prefers exact region match before base language.
        let zh_tw = Locale::from_bcp47("zh-TW").unwrap();
        let avail = [Locale::En, Locale::ZhCn, zh_tw, fr];
        assert_eq!(Locale::parse_against("zh-Hant-TW", &avail), Some(zh_tw));
        assert_eq!(Locale::parse_against("fr-CA", &avail), Some(fr));
        assert_eq!(Locale::parse_against("de-DE", &avail), None);

        // Folder discovery scans `<lang>/*.ftl` and optional `locale.toml`.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("en")).unwrap();
        std::fs::write(
            tmp.path().join("en/core.ftl"),
            "core-preferences = Preferences\n",
        )
        .unwrap();
        std::fs::create_dir_all(tmp.path().join("ja")).unwrap();
        std::fs::write(
            tmp.path().join("ja/core.ftl"),
            "core-preferences = 環境設定\n",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("ja/locale.toml"),
            "native_name = \"日本語\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(tmp.path().join("empty-dir")).unwrap();

        let discovered = Locale::discover_tags_in_dir(tmp.path());
        assert_eq!(
            discovered,
            vec![
                ("en".to_string(), None),
                ("ja".to_string(), Some("日本語".to_string())),
            ]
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
