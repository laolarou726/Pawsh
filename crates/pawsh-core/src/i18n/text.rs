//! Zero-copy translation values (`LocalizedText`), compile-time typed keys (`MessageKey`),
//! stack-allocated formatting arguments (`FormatArg` / `FormattedMessage`), static bundle
//! descriptors (`TranslationBundle`), and the `define_catalog!` / `assert_catalog_valid!` macros.

use super::format::format_template_with_locale;
use super::locale::Locale;
use std::borrow::{Borrow, Cow};
use std::fmt::{self, Write as _};
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;

/// Zero-copy resolved translation text.
///
/// - [`Self::Static`] backs 100% of built-in Core, App, OOBE, A11y, and built-in plugin strings,
///   cloning as a plain fat pointer (0 allocations, 0 atomic ops) and converting directly into
///   GPUI's `SharedString::new_static` in `pawsh-ui`.
/// - [`Self::Shared`] backs dynamic / external (WASM/Lua) plugin translations, cloning cheaply
///   via a single `Arc<str>` refcount increment without copying bytes.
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

/// Compile-time typed translation key implemented by catalogs generated via [`crate::define_catalog!`].
///
/// Enables direct `O(1)` static resolution (`~1ns`, zero hashing, zero heap allocation) while
/// still carrying the canonical qualified key string for runtime overrides and dynamic lookup.
pub trait MessageKey: Copy + Eq + fmt::Debug + 'static {
    /// Full qualified dot-separated key string (e.g. `"core.preferences"`).
    fn full_key(self) -> &'static str;

    /// Direct compile-time static lookup for `locale`.
    fn resolve_static(self, locale: Locale) -> &'static str;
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

    /// Extracts an unsigned integer count when evaluating `{var, plural, ...}` expressions.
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
    pub const fn estimated_len(&self) -> usize {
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

    /// Formats this message directly against `key.resolve_static(locale)` without a registry.
    #[inline]
    pub fn format_static(&self, locale: Locale) -> String {
        format_template_with_locale(locale, self.key.resolve_static(locale), &self.args)
    }
}

/// Zero-allocation static translation bundle contributed by Core or any plugin.
///
/// Keys are indexed as `"<namespace>.<entry_key>"` when `namespace` is non-empty and
/// `entry_key` does not already begin with `"<namespace>."`, or verbatim as `entry_key`
/// when `namespace` is empty or already qualified (as produced by [`crate::define_catalog!`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TranslationBundle {
    pub namespace: &'static str,
    pub locale: Locale,
    pub entries: &'static [(&'static str, &'static str)],
}

impl TranslationBundle {
    pub const fn new(
        namespace: &'static str,
        locale: Locale,
        entries: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            namespace,
            locale,
            entries,
        }
    }
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pawsh_i18n_count {
    () => {
        0usize
    };
    ($head:ident $(, $tail:ident)*) => {
        1usize + $crate::__pawsh_i18n_count!($($tail),*)
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pawsh_i18n_ctor {
    ($enum_name:ident, $variant:ident) => {};
    ($enum_name:ident, $variant:ident, fn $fn_name:ident ( $($arg:ident),+ $(,)? )) => {
        #[inline]
        #[must_use]
        #[allow(
            clippy::needless_lifetimes,
            reason = "macro-generated constructor binds explicit lifetime 'a across variadic FormatArg<'a> parameters"
        )]
        pub fn $fn_name<'a>(
            $($arg: impl Into<$crate::i18n::FormatArg<'a>>),+
        ) -> $crate::i18n::FormattedMessage<'a, Self, { $crate::__pawsh_i18n_count!($($arg),+) }> {
            $crate::i18n::FormattedMessage::new(
                Self::$variant,
                [
                    $((stringify!($arg), $arg.into())),+
                ],
            )
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pawsh_i18n_expected_args {
    () => {
        &[]
    };
    (fn $fn_name:ident ( $($arg:ident),+ $(,)? )) => {
        &[$(stringify!($arg)),+]
    };
}

/// Defines a compile-time checked, co-located bilingual (`en` + `zh-CN`) translation catalog.
///
/// Generates:
/// - A `Copy` enum implementing [`crate::i18n::MessageKey`] with `const fn key(self)` (using
///   compile-time `concat!`) and `const fn resolve(self, locale)` (`O(1)`, zero hashing, zero alloc).
/// - Associated `NAMESPACE`, `ALL`, `BUNDLE_EN`, `BUNDLE_ZH_CN`, and `BUNDLES` constants with
///   pre-qualified `'static` keys (zero `format!()` allocation on registry insertion).
/// - Compile-time checked typed constructor methods for parameterized entries (`(fn foo(arg1, arg2))`).
/// - `const fn expected_args(self)` validated by [`crate::assert_catalog_valid!`].
///
/// # Example
/// ```
/// use pawsh_core::{I18nRegistry, Locale};
///
/// pawsh_core::define_catalog! {
///     pub catalog DemoKey (namespace = "demo") {
///         Title => "title" {
///             en: "Demo Title",
///             zh_cn: "示例标题",
///         },
///         Greeting => "greeting" (fn greeting(name, count)) {
///             en: "Hello, {name}! ({count, plural, one {# item} other {# items}})",
///             zh_cn: "你好，{name}！（共 {count} 项）",
///         },
///     }
/// }
///
/// let reg = I18nRegistry::with_locale(Locale::En);
/// let snap = reg.snapshot();
/// assert_eq!(snap.msg(DemoKey::Title), "Demo Title");
/// assert_eq!(snap.fmt(DemoKey::greeting("Pawsh", 1usize)), "Hello, Pawsh! (1 item)");
/// assert_eq!(snap.fmt(DemoKey::greeting("Pawsh", 3usize)), "Hello, Pawsh! (3 items)");
/// ```
#[macro_export]
macro_rules! define_catalog {
    (
        $(#[$meta:meta])*
        $vis:vis catalog $name:ident (namespace = $ns:literal) {
            $(
                $(#[$vmeta:meta])*
                $variant:ident => $subkey:literal $((fn $fn_name:ident ( $($arg:ident),+ $(,)? )))? {
                    en: $en:expr,
                    zh_cn: $zh_cn:expr $(,)?
                }
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        $vis enum $name {
            $(
                $(#[$vmeta])*
                $variant,
            )*
        }

        impl $name {
            /// Canonical dot-separated namespace for this catalog.
            pub const NAMESPACE: &'static str = $ns;

            /// Ordered slice of every key variant in this catalog.
            pub const ALL: &'static [Self] = &[
                $(Self::$variant),*
            ];

            /// Pre-qualified English (`en`) static [`TranslationBundle`].
            pub const BUNDLE_EN: $crate::i18n::TranslationBundle =
                $crate::i18n::TranslationBundle::new(
                    $ns,
                    $crate::i18n::Locale::En,
                    &[
                        $((concat!($ns, ".", $subkey), $en)),*
                    ],
                );

            /// Pre-qualified Simplified Chinese (`zh-CN`) static [`TranslationBundle`].
            pub const BUNDLE_ZH_CN: $crate::i18n::TranslationBundle =
                $crate::i18n::TranslationBundle::new(
                    $ns,
                    $crate::i18n::Locale::ZhCn,
                    &[
                        $((concat!($ns, ".", $subkey), $zh_cn)),*
                    ],
                );

            /// Combined static translation bundles (`en` + `zh-CN`) for registry registration.
            pub const BUNDLES: &'static [$crate::i18n::TranslationBundle] = &[
                Self::BUNDLE_EN,
                Self::BUNDLE_ZH_CN,
            ];

            /// Full qualified key string (`"<namespace>.<subkey>"`) built at compile time.
            #[inline]
            #[must_use]
            pub const fn key(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!($ns, ".", $subkey),)*
                }
            }

            /// Direct compile-time `O(1)` static translation lookup for `locale`.
            #[inline]
            #[must_use]
            pub const fn resolve(self, locale: $crate::i18n::Locale) -> &'static str {
                match (self, locale) {
                    $(
                        (Self::$variant, $crate::i18n::Locale::En) => $en,
                        (Self::$variant, $crate::i18n::Locale::ZhCn) => $zh_cn,
                    )*
                }
            }

            /// Declared placeholder argument names expected by this message's templates.
            #[inline]
            #[must_use]
            pub const fn expected_args(self) -> &'static [&'static str] {
                match self {
                    $(
                        Self::$variant => $crate::__pawsh_i18n_expected_args!($(fn $fn_name($($arg),+))?),
                    )*
                }
            }

            $(
                $crate::__pawsh_i18n_ctor!($name, $variant $(, fn $fn_name($($arg),+))?);
            )*
        }

        impl $crate::i18n::MessageKey for $name {
            #[inline]
            fn full_key(self) -> &'static str {
                self.key()
            }

            #[inline]
            fn resolve_static(self, locale: $crate::i18n::Locale) -> &'static str {
                self.resolve(locale)
            }
        }
    };
}

/// Runtime test assertion validating a [`crate::define_catalog!`] enum's integrity:
/// - No empty or duplicate full keys.
/// - Non-empty values across every supported [`Locale`].
/// - Valid template / ICU-plural syntax and exact placeholder parity across all locales AND
///   with each variant's declared `expected_args()`.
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

            let declared: ::std::collections::BTreeSet<&str> =
                variant.expected_args().iter().copied().collect();
            let mut baseline_placeholders: Option<::std::collections::BTreeSet<String>> = None;

            for locale in $crate::i18n::Locale::ALL {
                let text = variant.resolve(locale);
                assert!(
                    !text.trim().is_empty(),
                    "empty translation for `{full_key}` in locale `{locale}`"
                );
                let parsed = $crate::i18n::validate_template_placeholders(text).unwrap_or_else(
                    |err| {
                        panic!(
                            "invalid template syntax for `{full_key}` in locale `{locale}` (`{text}`): {err}"
                        )
                    },
                );
                let set: ::std::collections::BTreeSet<String> = parsed.into_iter().collect();
                if let Some(ref expected) = baseline_placeholders {
                    assert_eq!(
                        &set, expected,
                        "placeholder mismatch for `{full_key}` in locale `{locale}` (`{text}`)"
                    );
                } else {
                    baseline_placeholders = Some(set.clone());
                }

                if !declared.is_empty() || !set.is_empty() {
                    let declared_owned: ::std::collections::BTreeSet<String> =
                        declared.iter().map(|s| (*s).to_string()).collect();
                    assert_eq!(
                        set, declared_owned,
                        "declared args {:?} do not match template placeholders {:?} for `{full_key}` in locale `{locale}`",
                        variant.expected_args(),
                        set
                    );
                }
            }
        }
    }};
}
