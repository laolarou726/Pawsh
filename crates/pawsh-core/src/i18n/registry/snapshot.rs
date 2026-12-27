//! Immutable [`I18nSnapshot`] and merged [`CatalogTables`] backing lock-free i18n lookups.

use crate::i18n::fluent_runtime::{
    ConcurrentFluentBundle, format_fluent_message, format_fluent_message_str_args,
    key_to_fluent_id, new_fluent_bundle,
};
use crate::i18n::format::format_template_with_locale;
use crate::i18n::locale::Locale;
use crate::i18n::text::{FormatArg, FormattedMessage, LocalizedText, MessageKey};
use crate::id::PluginId;
use rustc_hash::FxHashMap;
use std::borrow::{Borrow, Cow};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Zero-copy key stored inside [`CatalogTables`].
#[derive(Clone, Debug)]
pub(super) enum CatalogKey {
    Static(&'static str),
    Shared(Arc<str>),
}

impl CatalogKey {
    #[inline]
    pub(super) fn as_str(&self) -> &str {
        match self {
            Self::Static(s) => s,
            Self::Shared(s) => s,
        }
    }
}

impl PartialEq for CatalogKey {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for CatalogKey {}

impl Hash for CatalogKey {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl Borrow<str> for CatalogKey {
    #[inline]
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

/// Per-locale merged Fluent bundle and pre-indexed key lookup tables.
pub(super) struct LocaleTable {
    pub(super) fluent_bundle: Option<ConcurrentFluentBundle>,
    pub(super) entries: FxHashMap<CatalogKey, LocalizedText>,
    pub(super) fluent_ids: FxHashMap<CatalogKey, Arc<str>>,
    pub(super) overrides: FxHashMap<CatalogKey, LocalizedText>,
    pub(super) fluent_override_ids: FxHashMap<CatalogKey, Arc<str>>,
}

impl fmt::Debug for LocaleTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocaleTable")
            .field("has_fluent_bundle", &self.fluent_bundle.is_some())
            .field("entries", &self.entries.len())
            .field("fluent_ids", &self.fluent_ids.len())
            .field("overrides", &self.overrides.len())
            .field("fluent_override_ids", &self.fluent_override_ids.len())
            .finish()
    }
}

impl LocaleTable {
    pub(super) fn new() -> Self {
        Self {
            fluent_bundle: None,
            entries: FxHashMap::default(),
            fluent_ids: FxHashMap::default(),
            overrides: FxHashMap::default(),
            fluent_override_ids: FxHashMap::default(),
        }
    }

    pub(super) fn ensure_fluent_bundle(&mut self, locale: Locale) -> &mut ConcurrentFluentBundle {
        self.fluent_bundle
            .get_or_insert_with(|| new_fluent_bundle(locale.lang_id()))
    }
}

/// Immutable merged translation tables shared across [`I18nSnapshot`] instances.
///
/// Rebuilt ONLY when bundle registrations change — NEVER on [`I18nRegistry::set_locale`].
#[derive(Debug)]
pub(super) struct CatalogTables {
    /// Dense locale-indexed table (`tables[locale.index()]`) growing dynamically as new BCP-47
    /// locales are registered.
    pub(super) locales: Vec<Option<LocaleTable>>,
    /// Ordered list of locales known to this registry (always starts with `en`, `zh-CN`, followed
    /// by any dynamically registered locales).
    pub(super) registered_locales: Vec<Locale>,
    pub(super) owner_keys: FxHashMap<PluginId, Arc<[CatalogKey]>>,
    pub(super) has_overrides: bool,
}

impl CatalogTables {
    pub(super) fn empty() -> Self {
        Self {
            locales: Vec::new(),
            registered_locales: vec![Locale::En, Locale::ZhCn],
            owner_keys: FxHashMap::default(),
            has_overrides: false,
        }
    }

    #[inline]
    fn table_for(&self, locale: Locale) -> Option<&LocaleTable> {
        self.locales.get(locale.index()).and_then(Option::as_ref)
    }
}

/// Immutable, lock-free snapshot of merged translation tables across Core and all active plugins.
#[derive(Clone, Debug)]
pub struct I18nSnapshot {
    pub(super) locale: Locale,
    pub(super) revision: u64,
    pub(super) tables: Arc<CatalogTables>,
}

impl I18nSnapshot {
    /// Active UI locale represented by this snapshot.
    #[inline]
    pub const fn locale(&self) -> Locale {
        self.locale
    }

    /// Monotonic revision counter bumped on every locale switch or bundle registration change.
    #[inline]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Ordered list of all locales registered in this snapshot (built-ins + dynamically loaded).
    #[inline]
    pub fn available_locales(&self) -> &[Locale] {
        &self.tables.registered_locales
    }

    /// Total number of English fallback keys currently indexed.
    #[inline]
    pub fn en_key_count(&self) -> usize {
        self.key_count(Locale::En)
    }

    /// Total number of Chinese (`zh-CN`) keys currently indexed.
    #[inline]
    pub fn zh_cn_key_count(&self) -> usize {
        self.key_count(Locale::ZhCn)
    }

    /// Total number of keys currently indexed for `locale`.
    #[inline]
    pub fn key_count(&self, locale: Locale) -> usize {
        self.tables.table_for(locale).map_or(0, |t| t.entries.len())
    }

    /// Returns `true` if any dynamic or conflicting override bundle is currently active.
    #[inline]
    pub fn has_overrides(&self) -> bool {
        self.tables.has_overrides
    }

    /// Iterates all unique qualified translation keys registered under `owner` in deterministic
    /// registration order (across all locales, static and dynamic bundles).
    pub fn keys_for_owner(&self, owner: &PluginId) -> impl Iterator<Item = &str> {
        self.tables
            .owner_keys
            .get(owner)
            .map_or(&[][..], Arc::as_ref)
            .iter()
            .map(CatalogKey::as_str)
    }

    /// Resolves a compile-time typed [`MessageKey`] with zero hashing and zero heap allocation
    /// in the common case (`!has_overrides && locale.is_builtin()`), while honoring live dynamic
    /// overrides, external `.ftl` packs, and full BCP-47 fallback chains.
    #[inline]
    pub fn msg<K: MessageKey>(&self, key: K) -> LocalizedText {
        if self.tables.has_overrides || !self.locale.is_builtin() {
            let full = key.full_key();
            let ftl_id = key.fluent_id();
            for &loc in self.locale.fallback_chain().as_ref() {
                if let Some(table) = self.tables.table_for(loc) {
                    if let Some(val) = table.overrides.get(full) {
                        return val.clone();
                    }
                    if let Some(override_ftl_id) = table.fluent_override_ids.get(full)
                        && let Some(bundle) = table.fluent_bundle.as_ref()
                        && let Some(rendered) = format_fluent_message(bundle, override_ftl_id, None)
                    {
                        return LocalizedText::Shared(Arc::from(rendered));
                    }
                    if let Some(val) = table.entries.get(full) {
                        return val.clone();
                    }
                    if let Some(bundle) = table.fluent_bundle.as_ref()
                        && let Some(rendered) = format_fluent_message(bundle, ftl_id, None)
                    {
                        return LocalizedText::Shared(Arc::from(rendered));
                    }
                }
                if !loc.is_builtin()
                    && let Some(embedded) = key.resolve_static_exact(loc)
                {
                    return LocalizedText::Static(embedded);
                }
            }
        }
        LocalizedText::Static(key.resolve_static(self.locale))
    }

    /// Formats a compile-time typed [`FormattedMessage`] via `fluent_bundle::FluentBundle`
    /// (with CLDR pluralization, `use_isolating(false)`, and full BCP-47 fallback).
    #[inline]
    pub fn fmt<K: MessageKey, const N: usize>(&self, msg: FormattedMessage<'_, K, N>) -> String {
        if !self.tables.has_overrides && self.locale.is_builtin() {
            return msg.key.format_static_args(self.locale, &msg.args);
        }

        let full = msg.key.full_key();
        let ftl_id = msg.key.fluent_id();
        for &loc in self.locale.fallback_chain().as_ref() {
            if let Some(table) = self.tables.table_for(loc) {
                if let Some(override_ftl_id) = table.fluent_override_ids.get(full)
                    && let Some(bundle) = table.fluent_bundle.as_ref()
                    && let Some(rendered) =
                        format_fluent_message(bundle, override_ftl_id, Some(&msg.args))
                {
                    return rendered;
                }
                if let Some(val) = table.overrides.get(full) {
                    return format_template_with_locale(loc, val.as_str(), &msg.args);
                }
                if let Some(mapped_id) = table.fluent_ids.get(full)
                    && let Some(bundle) = table.fluent_bundle.as_ref()
                    && let Some(rendered) =
                        format_fluent_message(bundle, mapped_id, Some(&msg.args))
                {
                    return rendered;
                }
                if let Some(bundle) = table.fluent_bundle.as_ref()
                    && let Some(rendered) = format_fluent_message(bundle, ftl_id, Some(&msg.args))
                {
                    return rendered;
                }
                if let Some(val) = table.entries.get(full) {
                    return format_template_with_locale(loc, val.as_str(), &msg.args);
                }
            }
            if !loc.is_builtin()
                && let Some(embedded) = msg.key.format_static_exact_args(loc, &msg.args)
            {
                return embedded;
            }
        }
        msg.key.format_static_args(self.locale, &msg.args)
    }

    /// Looks up `key` in `locale` without fallback.
    #[inline]
    pub fn get_exact(&self, locale: Locale, key: &str) -> Option<&str> {
        let table = self.tables.table_for(locale)?;
        table
            .overrides
            .get(key)
            .or_else(|| table.entries.get(key))
            .map(LocalizedText::as_str)
    }

    /// Looks up `key` along `self.locale.fallback_chain()` returning a zero-copy [`LocalizedText`].
    #[inline]
    pub fn get(&self, key: &str) -> Option<LocalizedText> {
        for &loc in self.locale.fallback_chain().as_ref() {
            if let Some(table) = self.tables.table_for(loc) {
                if let Some(val) = table.overrides.get(key) {
                    return Some(val.clone());
                }
                if let Some(val) = table.entries.get(key) {
                    return Some(val.clone());
                }
                if let Some(bundle) = table.fluent_bundle.as_ref() {
                    let ftl_id = key_to_fluent_id(key);
                    if let Some(rendered) = format_fluent_message(bundle, ftl_id.as_ref(), None) {
                        return Some(LocalizedText::Shared(Arc::from(rendered)));
                    }
                }
            }
        }
        None
    }

    /// Zero-allocation composite key lookup concatenating `parts` on a 160-byte stack buffer
    /// (e.g. `snap.get_parts(&["cmd.", id, ".title"])`).
    pub fn get_parts(&self, parts: &[&str]) -> Option<LocalizedText> {
        let total_len: usize = parts.iter().map(|p| p.len()).sum();
        if total_len <= 160 {
            let mut buf = [0u8; 160];
            let mut pos = 0usize;
            for part in parts {
                let bytes = part.as_bytes();
                buf[pos..pos + bytes.len()].copy_from_slice(bytes);
                pos += bytes.len();
            }
            let joined = std::str::from_utf8(&buf[..pos]).ok()?;
            self.get(joined)
        } else {
            let mut owned = String::with_capacity(total_len);
            for part in parts {
                owned.push_str(part);
            }
            self.get(&owned)
        }
    }

    /// Looks up `key` with BCP-47 fallback chain to `Locale::En`, returning a borrowed entry
    /// with zero allocation when backed by a static string.
    #[inline]
    pub fn get_cow(&self, key: &str) -> Option<Cow<'static, str>> {
        self.get(key).map(LocalizedText::into_cow)
    }

    /// Resolves `key` using `active_locale -> ... -> Locale::En -> key` fallback.
    #[inline]
    pub fn t<'a>(&'a self, key: &'a str) -> Cow<'a, str> {
        for &loc in self.locale.fallback_chain().as_ref() {
            if let Some(table) = self.tables.table_for(loc) {
                if let Some(val) = table.overrides.get(key) {
                    return Cow::Borrowed(val.as_str());
                }
                if let Some(val) = table.entries.get(key) {
                    return Cow::Borrowed(val.as_str());
                }
                if let Some(bundle) = table.fluent_bundle.as_ref() {
                    let ftl_id = key_to_fluent_id(key);
                    if let Some(rendered) = format_fluent_message(bundle, ftl_id.as_ref(), None) {
                        return Cow::Owned(rendered);
                    }
                }
            }
        }
        Cow::Borrowed(key)
    }

    /// Resolves a `'static` key into a zero-copy [`LocalizedText`] (`Static` on static hit or miss).
    #[inline]
    pub fn resolve_static(&self, key: &'static str) -> LocalizedText {
        self.get(key).unwrap_or(LocalizedText::Static(key))
    }

    /// Resolves a `'static` key with zero heap allocation on static hit or miss.
    #[inline]
    pub fn t_static(&self, key: &'static str) -> Cow<'static, str> {
        self.get_cow(key).unwrap_or(Cow::Borrowed(key))
    }

    /// Resolves `key` and interpolates Fluent `{$name}` / plural selectors (or legacy `{name}`
    /// dynamic templates) using string-slice `args`.
    pub fn t_args(&self, key: &str, args: &[(&str, &str)]) -> String {
        for &loc in self.locale.fallback_chain().as_ref() {
            if let Some(table) = self.tables.table_for(loc) {
                if let Some(override_ftl_id) = table.fluent_override_ids.get(key)
                    && let Some(bundle) = table.fluent_bundle.as_ref()
                    && let Some(rendered) =
                        format_fluent_message_str_args(bundle, override_ftl_id, args)
                {
                    return rendered;
                }
                if let Some(val) = table.overrides.get(key) {
                    return format_str_args_legacy(loc, val.as_str(), args);
                }
                if let Some(mapped_id) = table.fluent_ids.get(key)
                    && let Some(bundle) = table.fluent_bundle.as_ref()
                    && let Some(rendered) = format_fluent_message_str_args(bundle, mapped_id, args)
                {
                    return rendered;
                }
                if let Some(bundle) = table.fluent_bundle.as_ref() {
                    let ftl_id = key_to_fluent_id(key);
                    if let Some(rendered) =
                        format_fluent_message_str_args(bundle, ftl_id.as_ref(), args)
                    {
                        return rendered;
                    }
                }
                if let Some(val) = table.entries.get(key) {
                    return format_str_args_legacy(loc, val.as_str(), args);
                }
            }
        }
        key.to_string()
    }

    /// Resolves `key` and formats Fluent `{$name}` / plural selectors (or legacy `{name}` dynamic
    /// templates) with typed [`FormatArg`] values.
    pub fn t_format(&self, key: &str, args: &[(&str, FormatArg<'_>)]) -> String {
        for &loc in self.locale.fallback_chain().as_ref() {
            if let Some(table) = self.tables.table_for(loc) {
                if let Some(override_ftl_id) = table.fluent_override_ids.get(key)
                    && let Some(bundle) = table.fluent_bundle.as_ref()
                    && let Some(rendered) =
                        format_fluent_message(bundle, override_ftl_id, Some(args))
                {
                    return rendered;
                }
                if let Some(val) = table.overrides.get(key) {
                    return format_template_with_locale(loc, val.as_str(), args);
                }
                if let Some(mapped_id) = table.fluent_ids.get(key)
                    && let Some(bundle) = table.fluent_bundle.as_ref()
                    && let Some(rendered) = format_fluent_message(bundle, mapped_id, Some(args))
                {
                    return rendered;
                }
                if let Some(bundle) = table.fluent_bundle.as_ref() {
                    let ftl_id = key_to_fluent_id(key);
                    if let Some(rendered) =
                        format_fluent_message(bundle, ftl_id.as_ref(), Some(args))
                    {
                        return rendered;
                    }
                }
                if let Some(val) = table.entries.get(key) {
                    return format_template_with_locale(loc, val.as_str(), args);
                }
            }
        }
        key.to_string()
    }
}

fn format_str_args_legacy(locale: Locale, template: &str, args: &[(&str, &str)]) -> String {
    if args.is_empty() || !template.contains('{') {
        return template.to_string();
    }
    if args.len() <= 8 {
        let mut stack_args: [(&str, FormatArg<'_>); 8] = [("", FormatArg::Str("")); 8];
        for (slot, &(k, v)) in stack_args.iter_mut().zip(args.iter()) {
            *slot = (k, FormatArg::Str(v));
        }
        return format_template_with_locale(locale, template, &stack_args[..args.len()]);
    }
    let heap_args: Vec<(&str, FormatArg<'_>)> =
        args.iter().map(|&(k, v)| (k, FormatArg::Str(v))).collect();
    format_template_with_locale(locale, template, &heap_args)
}
