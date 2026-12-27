//! Pure-Rust Project Fluent runtime built on [`fluent_bundle::concurrent::FluentBundle`]
//! and [`fluent_syntax`].
//!
//! Design invariants:
//! - `set_use_isolating(false)` on every bundle so terminal / UI strings never receive invisible
//!   Unicode FSI/PDI bidi isolate characters (`\u{2068}` / `\u{2069}`) that corrupt display widths
//!   or equality assertions.
//! - Registers a built-in `PLATFORM()` Fluent function returning `"macos"`, `"windows"`,
//!   `"linux"`, or `"other"` for OS-aware UI labels directly in `.ftl` files.
//! - Parses each embedded static `.ftl` resource once and caches its `Arc<FluentResource>` across
//!   registry rebuilds and multi-window hosts.

use super::locale::Locale;
use super::text::FormatArg;
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use fluent_syntax::ast::{self, Entry, Expression, InlineExpression, Pattern, PatternElement};
use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
use unic_langid::LanguageIdentifier;

/// Thread-safe (`Send + Sync`) Fluent bundle storing shared parsed `Arc<FluentResource>` instances.
pub type ConcurrentFluentBundle = FluentBundle<Arc<FluentResource>>;

/// Returns the canonical platform identifier exposed to Fluent `.ftl` messages via `PLATFORM()`.
#[inline]
pub const fn current_platform_tag() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

/// Converts a dot-separated Pawsh translation key (`"core.status.reconnecting"`) to its canonical
/// Fluent message identifier (`"core-status-reconnecting"`).
#[inline]
pub fn key_to_fluent_id(key: &str) -> Cow<'_, str> {
    if key.contains('.') {
        Cow::Owned(key.replace('.', "-"))
    } else {
        Cow::Borrowed(key)
    }
}

/// Converts a Fluent message identifier (`"core-status-reconnecting"`) back to its dot-separated
/// Pawsh key form (`"core.status.reconnecting"`).
#[inline]
pub fn fluent_id_to_key(id: &str) -> Cow<'_, str> {
    if id.contains('-') {
        Cow::Owned(id.replace('-', "."))
    } else {
        Cow::Borrowed(id)
    }
}

/// Constructs a new thread-safe [`ConcurrentFluentBundle`] for `lang_id` with bidi isolating
/// marks disabled (`use_isolating(false)`) and the built-in `PLATFORM()` function registered.
pub fn new_fluent_bundle(lang_id: LanguageIdentifier) -> ConcurrentFluentBundle {
    let mut bundle = ConcurrentFluentBundle::new_concurrent(vec![lang_id]);
    bundle.set_use_isolating(false);
    let _ = bundle.add_function("PLATFORM", |_positional, _named| {
        FluentValue::from(current_platform_tag())
    });
    bundle
}

/// Parses a Fluent `.ftl` string into a shared [`FluentResource`], returning an error summary
/// if any syntax errors occurred.
pub fn parse_fluent_resource(source: &str) -> Result<Arc<FluentResource>, String> {
    match FluentResource::try_new(source.to_string()) {
        Ok(res) => Ok(Arc::new(res)),
        Err((_partial, errs)) => {
            let summary = errs
                .iter()
                .take(4)
                .map(|e| format!("{:?} at {:?}", e.kind, e.pos))
                .collect::<Vec<_>>()
                .join("; ");
            Err(summary)
        }
    }
}

/// Parses an embedded `'static` `.ftl` resource once and caches its `Arc<FluentResource>` by
/// pointer address + byte length so repeated registry builds never re-parse static files.
pub fn cached_static_fluent_resource(source: &'static str) -> Arc<FluentResource> {
    static CACHE: OnceLock<RwLock<FxHashMap<(usize, usize), Arc<FluentResource>>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| RwLock::new(FxHashMap::default()));
    let key = (source.as_ptr() as usize, source.len());

    if let Some(existing) = cache.read().get(&key) {
        return Arc::clone(existing);
    }

    let parsed = match FluentResource::try_new(source.to_string()) {
        Ok(res) | Err((res, _)) => Arc::new(res),
    };
    cache.write().insert(key, Arc::clone(&parsed));
    parsed
}

/// Converts a stack-allocated [`FormatArg`] into a [`FluentValue`] suitable for Fluent
/// interpolation and CLDR plural selection.
#[inline]
pub fn format_arg_to_fluent_value(arg: FormatArg<'_>) -> FluentValue<'_> {
    const MAX_EXACT_F64_U64: u64 = 1u64 << 53;
    const MAX_EXACT_F64_I64: i64 = 1i64 << 53;

    match arg {
        FormatArg::Str(s) => FluentValue::String(Cow::Borrowed(s)),
        FormatArg::UInt(n) if n <= MAX_EXACT_F64_U64 => FluentValue::from(n),
        FormatArg::UInt(n) => FluentValue::String(Cow::Owned(n.to_string())),
        FormatArg::Int(n) if (-MAX_EXACT_F64_I64..=MAX_EXACT_F64_I64).contains(&n) => {
            FluentValue::from(n)
        }
        FormatArg::Int(n) => FluentValue::String(Cow::Owned(n.to_string())),
        FormatArg::Float(n) if n.is_finite() => FluentValue::from(n),
        FormatArg::Float(n) => FluentValue::String(Cow::Owned(n.to_string())),
        FormatArg::Locale(loc) => FluentValue::String(Cow::Borrowed(loc.native_name())),
    }
}

/// Formats `fluent_id` from `bundle` with optional typed [`FormatArg`] arguments.
pub fn format_fluent_message(
    bundle: &ConcurrentFluentBundle,
    fluent_id: &str,
    args: Option<&[(&str, FormatArg<'_>)]>,
) -> Option<String> {
    let msg = bundle.get_message(fluent_id)?;
    let pattern = msg.value()?;
    let mut errors = Vec::new();
    match args {
        Some(slice) if !slice.is_empty() => {
            let mut fluent_args = FluentArgs::with_capacity(slice.len());
            for &(name, val) in slice {
                fluent_args.set(name, format_arg_to_fluent_value(val));
            }
            Some(
                bundle
                    .format_pattern(pattern, Some(&fluent_args), &mut errors)
                    .into_owned(),
            )
        }
        _ => Some(
            bundle
                .format_pattern(pattern, None, &mut errors)
                .into_owned(),
        ),
    }
}

/// Formats `fluent_id` from `bundle` with string-slice arguments (`t_args`), automatically
/// coercing pure integer selector arguments into [`FluentValue::Number`] so CLDR plural
/// selectors work seamlessly even when called via string-only FFI / script APIs.
pub fn format_fluent_message_str_args(
    bundle: &ConcurrentFluentBundle,
    fluent_id: &str,
    args: &[(&str, &str)],
) -> Option<String> {
    let msg = bundle.get_message(fluent_id)?;
    let pattern = msg.value()?;
    let mut errors = Vec::new();
    if args.is_empty() {
        return Some(
            bundle
                .format_pattern(pattern, None, &mut errors)
                .into_owned(),
        );
    }

    let mut selector_vars = BTreeSet::new();
    collect_selector_vars(pattern, &mut selector_vars);

    let mut fluent_args = FluentArgs::with_capacity(args.len());
    for &(name, val) in args {
        if selector_vars.contains(name)
            && is_plain_decimal_number(val)
            && let Ok(num) = val.parse::<f64>()
            && num.is_finite()
        {
            fluent_args.set(name, FluentValue::from(num));
        } else {
            fluent_args.set(name, FluentValue::String(Cow::Borrowed(val)));
        }
    }

    Some(
        bundle
            .format_pattern(pattern, Some(&fluent_args), &mut errors)
            .into_owned(),
    )
}

fn is_plain_decimal_number(raw: &str) -> bool {
    let s = raw.strip_prefix('-').unwrap_or(raw);
    if s.is_empty() {
        return false;
    }
    if s.len() > 1 && s.starts_with('0') && !s.starts_with("0.") {
        return false;
    }
    let mut seen_dot = false;
    for b in s.bytes() {
        if b == b'.' && !seen_dot {
            seen_dot = true;
        } else if !b.is_ascii_digit() {
            return false;
        }
    }
    true
}

/// Parses a Fluent `.ftl` source and returns a map of `message_id -> referenced $variable names`,
/// rejecting syntax errors, empty values, and duplicate IDs.
pub fn parse_ftl_message_variables(
    source: &str,
) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let resource = match fluent_syntax::parser::parse(source) {
        Ok(res) => res,
        Err((_partial, errs)) => {
            let details = errs
                .iter()
                .take(4)
                .map(|e| format!("{:?} at {:?}", e.kind, e.pos))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("Fluent syntax error: {details}"));
        }
    };

    let mut out = BTreeMap::new();
    for entry in &resource.body {
        match entry {
            Entry::Message(ast::Message { id, value, .. }) => {
                let Some(pattern) = value else {
                    return Err(format!("Fluent message `{}` has no value pattern", id.name));
                };
                let mut vars = BTreeSet::new();
                collect_pattern_vars(pattern, &mut vars);
                if out.insert(id.name.to_string(), vars).is_some() {
                    return Err(format!("duplicate Fluent message ID `{}`", id.name));
                }
            }
            Entry::Junk { content } => {
                return Err(format!("unparseable Fluent entry `{content}`"));
            }
            Entry::Term(_)
            | Entry::Comment(_)
            | Entry::GroupComment(_)
            | Entry::ResourceComment(_) => {}
        }
    }
    Ok(out)
}

/// Extracts all message IDs and whether each message references any `$var` placeholder from an
/// already-parsed [`FluentResource`].
pub fn extract_resource_messages(resource: &FluentResource) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for entry in resource.entries() {
        if let Entry::Message(ast::Message {
            id,
            value: Some(pattern),
            ..
        }) = entry
        {
            let mut vars = BTreeSet::new();
            collect_pattern_vars(pattern, &mut vars);
            out.push((id.name.to_string(), !vars.is_empty()));
        }
    }
    out
}

fn collect_inline_vars<S: AsRef<str>>(expr: &InlineExpression<S>, out: &mut BTreeSet<String>) {
    match expr {
        InlineExpression::VariableReference { id } => {
            out.insert(id.name.as_ref().to_string());
        }
        InlineExpression::FunctionReference { arguments, .. }
        | InlineExpression::TermReference {
            arguments: Some(arguments),
            ..
        } => {
            for pos in &arguments.positional {
                collect_inline_vars(pos, out);
            }
            for named in &arguments.named {
                collect_inline_vars(&named.value, out);
            }
        }
        InlineExpression::Placeable { expression } => {
            collect_expr_vars(expression, out);
        }
        InlineExpression::StringLiteral { .. }
        | InlineExpression::NumberLiteral { .. }
        | InlineExpression::MessageReference { .. }
        | InlineExpression::TermReference {
            arguments: None, ..
        } => {}
    }
}

fn collect_expr_vars<S: AsRef<str>>(expr: &Expression<S>, out: &mut BTreeSet<String>) {
    match expr {
        Expression::Inline(inline) => collect_inline_vars(inline, out),
        Expression::Select { selector, variants } => {
            collect_inline_vars(selector, out);
            for variant in variants {
                collect_pattern_vars(&variant.value, out);
            }
        }
    }
}

fn collect_pattern_vars<S: AsRef<str>>(pattern: &Pattern<S>, out: &mut BTreeSet<String>) {
    for element in &pattern.elements {
        if let PatternElement::Placeable { expression } = element {
            collect_expr_vars(expression, out);
        }
    }
}

fn collect_selector_vars<S: AsRef<str>>(pattern: &Pattern<S>, out: &mut BTreeSet<String>) {
    for element in &pattern.elements {
        if let PatternElement::Placeable { expression } = element {
            collect_expr_selector_vars(expression, out);
        }
    }
}

fn collect_expr_selector_vars<S: AsRef<str>>(expr: &Expression<S>, out: &mut BTreeSet<String>) {
    match expr {
        Expression::Select { selector, variants } => {
            if let InlineExpression::VariableReference { id } = selector {
                out.insert(id.name.as_ref().to_string());
            }
            for variant in variants {
                collect_selector_vars(&variant.value, out);
            }
        }
        Expression::Inline(InlineExpression::Placeable { expression }) => {
            collect_expr_selector_vars(expression, out);
        }
        Expression::Inline(_) => {}
    }
}

/// Process-cached Fluent runtime backing a single compile-time typed catalog generated by
/// [`crate::define_catalog!`].
///
/// Stored inside a `static OnceLock<FluentCatalogRuntime>` per catalog enum:
/// - Builds a real [`ConcurrentFluentBundle`] per embedded locale (with `use_isolating(false)` and
///   `PLATFORM()`).
/// - Pre-formats parameterless messages once at initialization so [`Self::resolve_cached`] returns
///   `&'static str` in `O(1)` with zero heap allocation and zero lock contention.
/// - Formats parameterized and pluralized messages live via `FluentBundle::format_pattern` with
///   automatic BCP-47 fallback to English (`en`).
pub struct FluentCatalogRuntime {
    bundles: FxHashMap<Locale, ConcurrentFluentBundle>,
    en_cached: Box<[Box<str>]>,
    zh_cn_cached: Option<Box<[Option<Box<str>>]>>,
    extra_cached: FxHashMap<Locale, Box<[Option<Box<str>>]>>,
    fallback_keys: &'static [(&'static str, &'static str)],
}

impl FluentCatalogRuntime {
    /// Initializes a catalog runtime from embedded `(bcp47_tag, ftl_source)` slices and
    /// `(full_dot_key, fluent_id)` variant metadata.
    pub fn from_embedded(
        sources: &'static [(&'static str, &'static str)],
        fluent_keys: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self::from_embedded_with_meta(sources, &[], fluent_keys)
    }

    /// Initializes a catalog runtime from embedded `(bcp47_tag, ftl_source)` slices, optional
    /// `(bcp47_tag, native_name)` metadata from `locale.toml`, and `(full_dot_key, fluent_id)`
    /// variant metadata.
    pub fn from_embedded_with_meta(
        sources: &'static [(&'static str, &'static str)],
        locale_meta: &'static [(&'static str, Option<&'static str>)],
        fluent_keys: &'static [(&'static str, &'static str)],
    ) -> Self {
        let mut bundles = FxHashMap::default();
        let mut zh_cn_cached = None;
        let mut extra_cached = FxHashMap::default();
        let mut en_slots: Vec<Box<str>> = fluent_keys
            .iter()
            .map(|&(full_key, _)| full_key.into())
            .collect();

        for &(tag, src) in sources {
            let native_name = locale_meta
                .iter()
                .find(|&&(t, _)| t == tag)
                .and_then(|&(_, name)| name);
            let Some(locale) = Locale::intern_with_metadata(tag, native_name, false) else {
                continue;
            };
            let resource = cached_static_fluent_resource(src);
            let mut bundle = new_fluent_bundle(locale.lang_id());
            bundle.add_resource_overriding(Arc::clone(&resource));

            if locale == Locale::En {
                for (slot, &(_, fluent_id)) in en_slots.iter_mut().zip(fluent_keys.iter()) {
                    if let Some(rendered) = format_fluent_message(&bundle, fluent_id, None) {
                        *slot = rendered.into_boxed_str();
                    }
                }
            } else {
                let slots: Box<[Option<Box<str>>]> = fluent_keys
                    .iter()
                    .map(|&(_, fluent_id)| {
                        format_fluent_message(&bundle, fluent_id, None).map(String::into_boxed_str)
                    })
                    .collect();
                if locale == Locale::ZhCn {
                    zh_cn_cached = Some(slots);
                } else {
                    extra_cached.insert(locale, slots);
                }
            }

            bundles.insert(locale, bundle);
        }

        Self {
            bundles,
            en_cached: en_slots.into_boxed_slice(),
            zh_cn_cached,
            extra_cached,
            fallback_keys: fluent_keys,
        }
    }

    /// Returns the pre-formatted cached string for `variant_idx` in `locale`, automatically
    /// walking `locale.fallback_chain()` down to English (`en`).
    #[inline]
    pub fn resolve_cached(&self, locale: Locale, variant_idx: usize) -> &str {
        if locale == Locale::En {
            return self
                .en_cached
                .get(variant_idx)
                .map_or_else(|| self.fallback_key(variant_idx), Box::as_ref);
        }
        if locale == Locale::ZhCn {
            if let Some(val) = self
                .zh_cn_cached
                .as_ref()
                .and_then(|slots| slots.get(variant_idx))
                .and_then(Option::as_deref)
            {
                return val;
            }
            return self
                .en_cached
                .get(variant_idx)
                .map_or_else(|| self.fallback_key(variant_idx), Box::as_ref);
        }

        for &candidate in self_chain_or_en(locale).as_ref() {
            if candidate == Locale::En {
                break;
            }
            if candidate == Locale::ZhCn {
                if let Some(val) = self
                    .zh_cn_cached
                    .as_ref()
                    .and_then(|slots| slots.get(variant_idx))
                    .and_then(Option::as_deref)
                {
                    return val;
                }
            } else if let Some(val) = self
                .extra_cached
                .get(&candidate)
                .and_then(|slots| slots.get(variant_idx))
                .and_then(Option::as_deref)
            {
                return val;
            }
        }

        self.en_cached
            .get(variant_idx)
            .map_or_else(|| self.fallback_key(variant_idx), Box::as_ref)
    }

    /// Returns the pre-formatted cached string for `variant_idx` strictly in `locale` (without
    /// falling back to `en`), or `None` if `locale` does not bundle this variant.
    #[inline]
    pub fn resolve_exact_cached(&self, locale: Locale, variant_idx: usize) -> Option<&str> {
        if locale == Locale::En {
            return self.en_cached.get(variant_idx).map(Box::as_ref);
        }
        if locale == Locale::ZhCn {
            return self
                .zh_cn_cached
                .as_ref()
                .and_then(|slots| slots.get(variant_idx))
                .and_then(Option::as_deref);
        }
        self.extra_cached
            .get(&locale)
            .and_then(|slots| slots.get(variant_idx))
            .and_then(Option::as_deref)
    }

    /// Formats `fluent_id` strictly from `locale`'s embedded bundle (without falling back to
    /// `en`), or returns `None` when `locale` does not define `fluent_id`.
    #[inline]
    pub fn format_exact_message(
        &self,
        locale: Locale,
        fluent_id: &str,
        args: &[(&str, FormatArg<'_>)],
    ) -> Option<String> {
        let bundle = self.bundles.get(&locale)?;
        format_fluent_message(bundle, fluent_id, Some(args))
    }

    /// Formats `fluent_id` through `FluentBundle::format_pattern` with named `args`, walking
    /// `locale.fallback_chain()` automatically down to English (`en`).
    pub fn format_message(
        &self,
        locale: Locale,
        fluent_id: &str,
        args: &[(&str, FormatArg<'_>)],
    ) -> String {
        for &candidate in locale.fallback_chain().as_ref() {
            if let Some(bundle) = self.bundles.get(&candidate)
                && let Some(rendered) = format_fluent_message(bundle, fluent_id, Some(args))
            {
                return rendered;
            }
        }
        fluent_id.to_string()
    }

    /// Returns a reference to the underlying [`ConcurrentFluentBundle`] for `locale`, if bundled.
    #[inline]
    pub fn bundle_for(&self, locale: Locale) -> Option<&ConcurrentFluentBundle> {
        self.bundles.get(&locale)
    }

    #[inline]
    fn fallback_key(&self, variant_idx: usize) -> &str {
        self.fallback_keys
            .get(variant_idx)
            .map_or("", |&(full_key, _)| full_key)
    }
}

#[inline]
fn self_chain_or_en(locale: Locale) -> Cow<'static, [Locale]> {
    locale.fallback_chain()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fluent_bundle_formats_plain_args_plurals_and_platform_without_bidi_isolates() {
        let ftl = r#"
demo-hello = Hello, { $name }!
demo-items = { $count ->
    [0] No items
    [one] { $count } item
   *[other] { $count } items
}
demo-braces = Template uses { "{{" }var{ "}}" } syntax
demo-platform = { PLATFORM() ->
    [macos] Cmd+Click
   *[other] Ctrl+Click
}
"#;
        let res = parse_fluent_resource(ftl).unwrap();
        let mut bundle = new_fluent_bundle(Locale::En.lang_id());
        bundle.add_resource_overriding(res);

        let hello = format_fluent_message(
            &bundle,
            "demo-hello",
            Some(&[("name", FormatArg::from("Pawsh"))]),
        )
        .unwrap();
        assert_eq!(hello, "Hello, Pawsh!");
        assert!(!hello.contains('\u{2068}'));
        assert!(!hello.contains('\u{2069}'));

        assert_eq!(
            format_fluent_message(
                &bundle,
                "demo-items",
                Some(&[("count", FormatArg::from(0usize))])
            )
            .unwrap(),
            "No items"
        );
        assert_eq!(
            format_fluent_message(
                &bundle,
                "demo-items",
                Some(&[("count", FormatArg::from(1usize))])
            )
            .unwrap(),
            "1 item"
        );
        assert_eq!(
            format_fluent_message(
                &bundle,
                "demo-items",
                Some(&[("count", FormatArg::from(5usize))])
            )
            .unwrap(),
            "5 items"
        );
        assert_eq!(
            format_fluent_message(&bundle, "demo-braces", None).unwrap(),
            "Template uses {{var}} syntax"
        );

        let expected_platform = if cfg!(target_os = "macos") {
            "Cmd+Click"
        } else {
            "Ctrl+Click"
        };
        assert_eq!(
            format_fluent_message(&bundle, "demo-platform", None).unwrap(),
            expected_platform
        );
    }

    #[test]
    fn fluent_catalog_runtime_falls_back_to_en_when_key_missing_in_locale() {
        static SOURCES: &[(&str, &str)] = &[
            ("en", "demo-a = Alpha\ndemo-b = Beta { $n }\n"),
            ("zh-CN", "demo-a = 阿尔法\n"),
        ];
        static KEYS: &[(&str, &str)] = &[("demo.a", "demo-a"), ("demo.b", "demo-b")];

        let rt = FluentCatalogRuntime::from_embedded(SOURCES, KEYS);
        assert_eq!(rt.resolve_cached(Locale::En, 0), "Alpha");
        assert_eq!(rt.resolve_cached(Locale::ZhCn, 0), "阿尔法");
        // Missing in zh-CN -> falls back cleanly to en!
        assert_eq!(
            rt.format_message(Locale::ZhCn, "demo-b", &[("n", FormatArg::from(7u32))]),
            "Beta 7"
        );
    }
}
