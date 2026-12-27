//! Zero-copy translation values (`LocalizedText`), compile-time typed keys (`MessageKey`),
//! stack-allocated formatting arguments (`FormatArg` / `FormattedMessage`), Fluent-backed
//! static bundle descriptors (`TranslationBundle`), and the `define_catalog!` /
//! `define_fluent_catalog!` / `assert_catalog_valid!` macros.

use super::fluent_runtime::{
    cached_static_fluent_resource, format_fluent_message, new_fluent_bundle,
};
use super::format::format_template_with_locale;
use super::locale::Locale;
use std::borrow::{Borrow, Cow};
use std::fmt::{self, Write as _};
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;

/// Zero-copy resolved translation text.
///
/// - [`Self::Static`] backs built-in Core, App, OOBE, A11y, and built-in plugin strings cached
///   inside each catalog's `OnceLock<FluentCatalogRuntime>`, cloning as a plain fat pointer
///   (0 allocations, 0 atomic ops) and converting directly into GPUI's `SharedString::new_static`.
/// - [`Self::Shared`] backs dynamic / runtime-loaded `.ftl` folders and external (WASM/Lua)
///   plugin translations, cloning cheaply via a single `Arc<str>` refcount increment.
#[derive(Clone, Debug)]
pub enum LocalizedText {
    Static(&'static str),
    Shared(Arc<str>),
}

impl PartialEq for LocalizedText {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for LocalizedText {}

impl Hash for LocalizedText {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl Default for LocalizedText {
    #[inline]
    fn default() -> Self {
        Self::Static("")
    }
}

impl LocalizedText {
    /// Returns the underlying `&'static str` when backed by a static catalog entry.
    #[inline]
    pub const fn as_static(&self) -> Option<&'static str> {
        match self {
            Self::Static(s) => Some(s),
            Self::Shared(_) => None,
        }
    }

    /// Borrows this text as a `&str`.
    #[inline]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Static(s) => s,
            Self::Shared(s) => s,
        }
    }

    /// Converts into a `Cow<'static, str>` with zero allocation on static hits.
    #[inline]
    pub fn into_cow(self) -> Cow<'static, str> {
        match self {
            Self::Static(s) => Cow::Borrowed(s),
            Self::Shared(s) => Cow::Owned(s.to_string()),
        }
    }

    /// Converts into an owned `String`.
    #[inline]
    pub fn into_owned(self) -> String {
        match self {
            Self::Static(s) => s.to_string(),
            Self::Shared(s) => s.to_string(),
        }
    }

    /// Converts into an `Arc<str>` without copying when already [`Self::Shared`].
    #[inline]
    pub fn into_arc(self) -> Arc<str> {
        match self {
            Self::Static(s) => Arc::from(s),
            Self::Shared(s) => s,
        }
    }
}

impl Deref for LocalizedText {
    type Target = str;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl AsRef<str> for LocalizedText {
    #[inline]
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for LocalizedText {
    #[inline]
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for LocalizedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&'static str> for LocalizedText {
    #[inline]
    fn from(s: &'static str) -> Self {
        Self::Static(s)
    }
}

impl From<Arc<str>> for LocalizedText {
    #[inline]
    fn from(s: Arc<str>) -> Self {
        Self::Shared(s)
    }
}

impl From<String> for LocalizedText {
    #[inline]
    fn from(s: String) -> Self {
        Self::Shared(Arc::from(s))
    }
}

impl From<Cow<'static, str>> for LocalizedText {
    #[inline]
    fn from(cow: Cow<'static, str>) -> Self {
        match cow {
            Cow::Borrowed(s) => Self::Static(s),
            Cow::Owned(s) => Self::Shared(Arc::from(s)),
        }
    }
}

impl From<LocalizedText> for Cow<'static, str> {
    #[inline]
    fn from(text: LocalizedText) -> Self {
        text.into_cow()
    }
}

impl From<LocalizedText> for String {
    #[inline]
    fn from(text: LocalizedText) -> Self {
        text.into_owned()
    }
}

impl PartialEq<str> for LocalizedText {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for LocalizedText {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for LocalizedText {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<Cow<'_, str>> for LocalizedText {
    #[inline]
    fn eq(&self, other: &Cow<'_, str>) -> bool {
        self.as_str() == other.as_ref()
    }
}

impl PartialEq<LocalizedText> for &str {
    #[inline]
    fn eq(&self, other: &LocalizedText) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<LocalizedText> for String {
    #[inline]
    fn eq(&self, other: &LocalizedText) -> bool {
        self.as_str() == other.as_str()
    }
}

/// Compile-time typed translation key implemented by Fluent catalogs generated via
/// [`crate::define_catalog!`] / [`crate::define_fluent_catalog!`].
///
/// Enables direct `O(1)` Fluent-cached static resolution (zero hashing, zero heap allocation)
/// while carrying both the canonical qualified key (`"core.preferences"`) and Fluent message ID
/// (`"core-preferences"`) for runtime overrides, dynamic `.ftl` packs, and formatting.
pub trait MessageKey: Copy + Eq + fmt::Debug + 'static {
    /// Full qualified dot-separated key string (e.g. `"core.preferences"`).
    fn full_key(self) -> &'static str;

    /// Canonical Fluent `.ftl` message ID (e.g. `"core-preferences"`).
    fn fluent_id(self) -> &'static str;

    /// Direct compile-time verified, Fluent-cached lookup for `locale`.
    fn resolve_static(self, locale: Locale) -> &'static str;

    /// Direct Fluent-cached lookup strictly in `locale` (no fallback to `en`).
    #[inline]
    fn resolve_static_exact(self, locale: Locale) -> Option<&'static str> {
        if locale == Locale::En {
            Some(self.resolve_static(Locale::En))
        } else {
            None
        }
    }

    /// Formats this message via `fluent_bundle::FluentBundle` with named `FormatArg` arguments
    /// and automatic BCP-47 fallback to `en`.
    fn format_static_args(self, locale: Locale, args: &[(&str, FormatArg<'_>)]) -> String {
        format_template_with_locale(locale, self.resolve_static(locale), args)
    }

    /// Formats this message strictly in `locale`'s embedded Fluent bundle (no fallback to `en`).
    #[inline]
    fn format_static_exact_args(
        self,
        locale: Locale,
        args: &[(&str, FormatArg<'_>)],
    ) -> Option<String> {
        if locale == Locale::En {
            Some(self.format_static_args(Locale::En, args))
        } else {
            None
        }
    }
}

/// Stack-allocated interpolation argument avoiding intermediate `String` allocations
/// (e.g. `count.to_string()`) when formatting localized messages.
#[derive(Clone, Copy, Debug)]
pub enum FormatArg<'a> {
    Str(&'a str),
    Int(i64),
    UInt(u64),
    Float(f64),
    Locale(Locale),
}

impl FormatArg<'_> {
    /// Appends this argument's formatted text directly into `out`.
    #[inline]
    pub fn write_to(&self, out: &mut String) {
        match *self {
            Self::Str(s) => out.push_str(s),
            Self::Int(n) => {
                let _ = write!(out, "{n}");
            }
            Self::UInt(n) => {
                let _ = write!(out, "{n}");
            }
            Self::Float(n) => {
                let _ = write!(out, "{n}");
            }
            Self::Locale(loc) => out.push_str(loc.native_name()),
        }
    }

    /// Extracts an unsigned integer count when evaluating legacy `{var, plural, ...}` expressions.
    #[inline]
    pub fn as_plural_count(&self) -> Option<u64> {
        match *self {
            Self::UInt(n) => Some(n),
            Self::Int(n) => Some(n.unsigned_abs()),
            Self::Str(s) => s.trim().parse::<u64>().ok(),
            Self::Float(n) if n.is_finite() && n >= 0.0 => {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "plural count truncates finite non-negative float; values above u64::MAX saturate via Rust float-to-int cast"
                )]
                let count = n as u64;
                Some(count)
            }
            Self::Float(_) | Self::Locale(_) => None,
        }
    }

    /// Rough byte-length estimate for single-allocation output buffer sizing.
    #[inline]
    pub fn estimated_len(&self) -> usize {
        match *self {
            Self::Str(s) => s.len(),
            Self::Int(_) | Self::UInt(_) => 8,
            Self::Float(_) => 12,
            Self::Locale(loc) => loc.native_name().len(),
        }
    }
}

impl<'a> From<&'a str> for FormatArg<'a> {
    #[inline]
    fn from(s: &'a str) -> Self {
        Self::Str(s)
    }
}

impl<'a> From<&'a String> for FormatArg<'a> {
    #[inline]
    fn from(s: &'a String) -> Self {
        Self::Str(s.as_str())
    }
}

impl<'a> From<&'a Cow<'_, str>> for FormatArg<'a> {
    #[inline]
    fn from(s: &'a Cow<'_, str>) -> Self {
        Self::Str(s.as_ref())
    }
}

impl<'a> From<&'a LocalizedText> for FormatArg<'a> {
    #[inline]
    fn from(s: &'a LocalizedText) -> Self {
        Self::Str(s.as_str())
    }
}

impl From<usize> for FormatArg<'_> {
    #[inline]
    fn from(n: usize) -> Self {
        Self::UInt(n as u64)
    }
}

impl From<u8> for FormatArg<'_> {
    #[inline]
    fn from(n: u8) -> Self {
        Self::UInt(u64::from(n))
    }
}

impl From<u16> for FormatArg<'_> {
    #[inline]
    fn from(n: u16) -> Self {
        Self::UInt(u64::from(n))
    }
}

impl From<u32> for FormatArg<'_> {
    #[inline]
    fn from(n: u32) -> Self {
        Self::UInt(u64::from(n))
    }
}

impl From<u64> for FormatArg<'_> {
    #[inline]
    fn from(n: u64) -> Self {
        Self::UInt(n)
    }
}

impl From<isize> for FormatArg<'_> {
    #[inline]
    fn from(n: isize) -> Self {
        Self::Int(n as i64)
    }
}

impl From<i8> for FormatArg<'_> {
    #[inline]
    fn from(n: i8) -> Self {
        Self::Int(i64::from(n))
    }
}

impl From<i16> for FormatArg<'_> {
    #[inline]
    fn from(n: i16) -> Self {
        Self::Int(i64::from(n))
    }
}

impl From<i32> for FormatArg<'_> {
    #[inline]
    fn from(n: i32) -> Self {
        Self::Int(i64::from(n))
    }
}

impl From<i64> for FormatArg<'_> {
    #[inline]
    fn from(n: i64) -> Self {
        Self::Int(n)
    }
}

impl From<f32> for FormatArg<'_> {
    #[inline]
    fn from(n: f32) -> Self {
        Self::Float(f64::from(n))
    }
}

impl From<f64> for FormatArg<'_> {
    #[inline]
    fn from(n: f64) -> Self {
        Self::Float(n)
    }
}

impl From<Locale> for FormatArg<'_> {
    #[inline]
    fn from(loc: Locale) -> Self {
        Self::Locale(loc)
    }
}

/// Compile-time typed formatted message bundling a [`MessageKey`] with its stack-allocated
/// named [`FormatArg`] arguments.
#[derive(Clone, Copy, Debug)]
pub struct FormattedMessage<'a, K: MessageKey, const N: usize> {
    pub key: K,
    pub args: [(&'static str, FormatArg<'a>); N],
}

impl<'a, K: MessageKey, const N: usize> FormattedMessage<'a, K, N> {
    /// Creates a new formatted message payload with zero heap allocation.
    #[inline]
    pub const fn new(key: K, args: [(&'static str, FormatArg<'a>); N]) -> Self {
        Self { key, args }
    }

    /// Formats this message directly via `fluent_bundle::FluentBundle` for `locale` without
    /// requiring a registry snapshot (falling back along `locale.fallback_chain()` to `en`).
    #[inline]
    pub fn format_static(&self, locale: Locale) -> String {
        self.key.format_static_args(locale, &self.args)
    }
}

/// Static translation bundle contributed by Core or any plugin.
///
/// Supports both:
/// - **Fluent `.ftl` bundles** ([`Self::from_fluent`] / [`Self::from_fluent_tag`]) emitted by
///   [`crate::define_catalog!`] embedding `locales/<lang>/<catalog>.ftl` via `include_str!`.
/// - **Key-value bundles** ([`Self::new`]) used by structured metadata tables and tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TranslationBundle {
    pub namespace: &'static str,
    pub locale: Locale,
    /// Optional BCP-47 tag override for non-built-in discovered locale folders (e.g. `"ja"`).
    pub locale_tag: Option<&'static str>,
    /// Optional custom endonym read from `<lang>/locale.toml` (`native_name = "..."`).
    pub locale_native_name: Option<&'static str>,
    /// Legacy static `(key, value)` entries (empty for Fluent `.ftl` bundles).
    pub entries: &'static [(&'static str, &'static str)],
    /// Embedded Fluent `.ftl` resource text when backed by Fluent (`Some(include_str!(...))`).
    pub ftl_source: Option<&'static str>,
    /// Pre-declared `(full_dot_key, fluent_id)` index mapping emitted by [`crate::define_catalog!`].
    pub fluent_keys: &'static [(&'static str, &'static str)],
}

/// Sentinel empty [`TranslationBundle`] used internally by [`crate::concat_bundles!`] during
/// compile-time slice concatenation.
#[doc(hidden)]
pub const EMPTY_TRANSLATION_BUNDLE: TranslationBundle = TranslationBundle::new("", Locale::En, &[]);

impl TranslationBundle {
    /// Creates a legacy static key-value translation bundle.
    pub const fn new(
        namespace: &'static str,
        locale: Locale,
        entries: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            namespace,
            locale,
            locale_tag: None,
            locale_native_name: None,
            entries,
            ftl_source: None,
            fluent_keys: &[],
        }
    }

    /// Creates a Fluent `.ftl`-backed static translation bundle for a built-in [`Locale`].
    pub const fn from_fluent(
        namespace: &'static str,
        locale: Locale,
        ftl_source: &'static str,
        fluent_keys: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            namespace,
            locale,
            locale_tag: None,
            locale_native_name: None,
            entries: &[],
            ftl_source: Some(ftl_source),
            fluent_keys,
        }
    }

    /// Creates a Fluent `.ftl`-backed static translation bundle for any discovered BCP-47 tag
    /// (e.g. `"ja"`, `"fr"`, `"zh-TW"`).
    pub const fn from_fluent_tag(
        namespace: &'static str,
        locale_tag: &'static str,
        ftl_source: &'static str,
        fluent_keys: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self::from_fluent_tag_with_name(namespace, locale_tag, None, ftl_source, fluent_keys)
    }

    /// Creates a Fluent `.ftl`-backed static translation bundle for any discovered BCP-47 tag
    /// carrying an optional custom `native_name` read from `<lang>/locale.toml`.
    pub const fn from_fluent_tag_with_name(
        namespace: &'static str,
        locale_tag: &'static str,
        locale_native_name: Option<&'static str>,
        ftl_source: &'static str,
        fluent_keys: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            namespace,
            locale: Locale::En,
            locale_tag: Some(locale_tag),
            locale_native_name,
            entries: &[],
            ftl_source: Some(ftl_source),
            fluent_keys,
        }
    }

    /// Resolves the effective [`Locale`] for this bundle (interning `locale_tag` and its
    /// optional `locale_native_name` without mutating global [`Locale::available`]).
    #[inline]
    pub fn resolved_locale(&self) -> Locale {
        self.resolve_and_register_locale(false)
    }

    /// Resolves the effective [`Locale`] for this bundle, optionally registering any non-builtin
    /// `locale_tag` (with its `locale_native_name`) into [`Locale::available`].
    #[inline]
    pub fn resolve_and_register_locale(&self, register_globally: bool) -> Locale {
        self.locale_tag
            .and_then(|tag| {
                Locale::intern_with_metadata(tag, self.locale_native_name, register_globally)
            })
            .unwrap_or(self.locale)
    }

    /// Materializes `(full_key, rendered_text)` pairs for both legacy key-value bundles and
    /// Fluent `.ftl` bundles (used by integrity tests and diagnostics).
    pub fn collect_entries(&self) -> Vec<(String, String)> {
        if let Some(ftl) = self.ftl_source {
            let loc = self.resolved_locale();
            let res = cached_static_fluent_resource(ftl);
            let mut bundle = new_fluent_bundle(loc.lang_id());
            bundle.add_resource_overriding(res);
            let mut out = Vec::with_capacity(self.fluent_keys.len());
            for &(full_key, fluent_id) in self.fluent_keys {
                if let Some(rendered) = format_fluent_message(&bundle, fluent_id, None) {
                    out.push((full_key.to_string(), rendered));
                }
            }
            return out;
        }
        self.entries
            .iter()
            .map(|&(k, v)| {
                let full = if self.namespace.is_empty()
                    || k.strip_prefix(self.namespace)
                        .is_some_and(|rest| rest.starts_with('.'))
                {
                    k.to_string()
                } else {
                    format!("{}.{k}", self.namespace)
                };
                (full, v.to_string())
            })
            .collect()
    }
}

/// Defines a compile-time verified, Fluent (`.ftl`)-backed translation catalog.
///
/// At compile time, `pawsh-i18n-macros` parses every discovered `locales/<lang>/<catalog>.ftl`
/// file via pure-Rust `fluent-syntax`, verifying that:
/// - Every `.ftl` resource has valid Fluent syntax and zero duplicate message IDs.
/// - Every Rust key variant exists in `locales/en/<catalog>.ftl` with a non-empty value.
/// - Every parameterized constructor `(fn foo(arg1, arg2))` matches the exact set of `$var`
///   placeholders referenced in `locales/en/<catalog>.ftl`.
///
/// Generates:
/// - A `Copy` enum implementing [`crate::i18n::MessageKey`] with `key()`, `fluent_id()`,
///   `resolve(locale)` (cached `O(1)` `&'static str`), and `format_args(locale, args)`.
/// - Associated `NAMESPACE`, `CATALOG_NAME`, `ALL`, `FLUENT_KEYS`, `FLUENT_SOURCES`,
///   `BUNDLE_EN`, `BUNDLE_ZH_CN`, and `BUNDLES` constants.
/// - Typed zero-allocation constructor methods for parameterized messages.
///
/// # Example
/// ```
/// use pawsh_core::{I18nRegistry, Locale};
///
/// pawsh_core::define_catalog! {
///     pub catalog DemoKey (
///         namespace = "demo",
///         en_ftl = "demo-title = Demo Title\ndemo-greeting = Hello, { $name }! ({ $count ->\n    [one] { $count } item\n   *[other] { $count } items\n})\n",
///         zh_cn_ftl = "demo-title = 示例标题\ndemo-greeting = 你好，{ $name }！（共 { $count } 项）\n",
///     ) {
///         Title => "title",
///         Greeting => "greeting" (fn greeting(name, count)),
///     }
/// }
///
/// let reg = I18nRegistry::with_locale(Locale::En);
/// let snap = reg.snapshot();
/// assert_eq!(snap.msg(DemoKey::Title), "Demo Title");
/// assert_eq!(snap.fmt(DemoKey::greeting("Pawsh", 1usize)), "Hello, Pawsh! (1 item)");
/// assert_eq!(snap.fmt(DemoKey::greeting("Pawsh", 3usize)), "Hello, Pawsh! (3 items)");
/// ```
///
/// Missing English keys fail to compile:
/// ```compile_fail
/// pawsh_core::define_catalog! {
///     pub catalog BrokenKey (
///         namespace = "broken",
///         en_ftl = "broken-existing = Present\n",
///     ) {
///         Missing => "nonexistent",
///     }
/// }
/// ```
///
/// Mismatched `$variable` placeholders between Rust and `.ftl` also fail to compile:
/// ```compile_fail
/// pawsh_core::define_catalog! {
///     pub catalog BadPlaceholderKey (
///         namespace = "bad",
///         en_ftl = "bad-greet = Hello, { $name }!\n",
///     ) {
///         Greet => "greet" (fn greet(wrong_arg)),
///     }
/// }
/// ```
#[macro_export]
macro_rules! define_catalog {
    ($($tt:tt)*) => {
        $crate::__define_fluent_catalog_impl! {
            @crate_path ($crate)
            $($tt)*
        }
    };
}

/// Concatenates one or more `&'static [TranslationBundle]` slices into a single `const` slice
/// at compile time so crate/plugin `BUNDLES` exports automatically include every compile-time
/// discovered `locales/<lang>/*.ftl` resource without hardcoding `[BUNDLE_EN, BUNDLE_ZH_CN]`.
#[macro_export]
macro_rules! concat_bundles {
    ($($slice:expr),+ $(,)?) => {{
        const TOTAL: usize = 0 $(+ $slice.len())+;
        const COMBINED: [$crate::i18n::TranslationBundle; TOTAL] = {
            let mut out = [$crate::i18n::EMPTY_TRANSLATION_BUNDLE; TOTAL];
            let mut idx = 0usize;
            $(
                {
                    let s: &[$crate::i18n::TranslationBundle] = $slice;
                    let mut i = 0usize;
                    while i < s.len() {
                        out[idx] = s[i];
                        idx += 1;
                        i += 1;
                    }
                }
            )+
            out
        };
        &COMBINED
    }};
}

/// Alias for [`crate::define_catalog!`] emphasizing Fluent `.ftl`-backed catalog declarations.
#[macro_export]
macro_rules! define_fluent_catalog {
    ($($tt:tt)*) => {
        $crate::__define_fluent_catalog_impl! {
            @crate_path ($crate)
            $($tt)*
        }
    };
}

/// Runtime test assertion validating a [`crate::define_catalog!`] Fluent catalog's integrity:
/// - Every embedded `.ftl` resource parses cleanly with zero syntax errors and zero duplicate IDs.
/// - Every variant key exists in every embedded locale (`en`, `zh-CN`, and any added locale)
///   with a non-empty value.
/// - Exact Fluent `$var` placeholder parity across all embedded locales AND with each variant's
///   declared `expected_args()`.
#[macro_export]
macro_rules! assert_catalog_valid {
    ($catalog:ty) => {{
        let mut seen_keys = ::std::collections::BTreeSet::new();
        for &variant in <$catalog>::ALL {
            let full_key = variant.key();
            assert!(
                !full_key.trim().is_empty(),
                "empty key in catalog {}",
                stringify!($catalog)
            );
            assert!(
                seen_keys.insert(full_key),
                "duplicate key `{full_key}` in catalog {}",
                stringify!($catalog)
            );
        }

        let mut parsed_locales = ::std::vec::Vec::new();
        for &(tag, src) in <$catalog>::FLUENT_SOURCES {
            let vars_map = $crate::i18n::parse_ftl_message_variables(src).unwrap_or_else(|err| {
                panic!(
                    "invalid Fluent .ftl resource for catalog {} locale `{tag}`: {err}",
                    stringify!($catalog)
                )
            });
            parsed_locales.push((tag, vars_map));
        }
        assert!(
            !parsed_locales.is_empty(),
            "catalog {} has no embedded Fluent sources",
            stringify!($catalog)
        );

        for &variant in <$catalog>::ALL {
            let full_key = variant.key();
            let fluent_id = variant.fluent_id();
            let declared: ::std::collections::BTreeSet<::std::string::String> = variant
                .expected_args()
                .iter()
                .map(|s| (*s).to_string())
                .collect();

            for &(tag, ref vars_map) in &parsed_locales {
                let actual_vars = vars_map.get(fluent_id).unwrap_or_else(|| {
                    panic!(
                        "missing Fluent message `{fluent_id}` (key `{full_key}`) in catalog {} locale `{tag}`",
                        stringify!($catalog)
                    )
                });
                assert_eq!(
                    actual_vars,
                    &declared,
                    "placeholder mismatch for `{full_key}` (`{fluent_id}`) in catalog {} locale `{tag}`",
                    stringify!($catalog)
                );
                if let Some(locale) = $crate::i18n::Locale::from_bcp47(tag) {
                    let text = variant.resolve(locale);
                    assert!(
                        !text.trim().is_empty(),
                        "empty rendered translation for `{full_key}` in locale `{tag}`"
                    );
                }
            }
        }
    }};
}
