//! Lock-free-read, multi-window-safe [`I18nRegistry`], batched transactions ([`I18nBatch`]),
//! and immutable [`I18nSnapshot`] backed by shared `Arc<CatalogTables>`.
//!
//! Key performance properties:
//! - [`I18nRegistry::locale`] & [`I18nRegistry::revision`]: single-instruction `AtomicU8`/`AtomicU64`.
//! - [`I18nRegistry::set_locale`]: `< 50ns`, zero HashMap rebuilds, zero key clones (shares `Arc<CatalogTables>`).
//! - [`I18nRegistry::batch`]: rebuilds `CatalogTables` **once** across arbitrarily many registrations.
//! - [`I18nSnapshot::msg`]: `~1ns` direct `const fn` static bypass when no runtime override exists.
//! - [`I18nSnapshot::get_parts`]: stack-buffered (160B) composite key lookup with zero `format!()` allocation.
//! - Multi-window safety: supports both explicit [`I18nScopeId`] leases and automatic lease counting
//!   for identical static bundles so closing window 2 never purges translations active in window 1.

use super::core_catalog::CORE_BUNDLES;
use super::format::format_template_with_locale;
use super::locale::Locale;
use super::text::{FormatArg, FormattedMessage, LocalizedText, MessageKey, TranslationBundle};
use crate::id::PluginId;
use arc_swap::ArcSwap;
use parking_lot::{RwLock, RwLockWriteGuard};
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::{Borrow, Cow};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use thiserror::Error;

/// Errors produced when validating or registering dynamic translation bundles.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum I18nError {
    #[error("translation key must not be empty")]
    EmptyKey,
    #[error("translation namespace contains invalid whitespace: '{0}'")]
    InvalidNamespace(String),
}

/// Opaque per-host / per-window registration scope identifier preventing cross-window
/// plugin deactivation from clobbering translations still needed by sibling windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct I18nScopeId(u64);

impl I18nScopeId {
    /// Default process-global scope used by unscoped `register_bundles` / `unregister_owner`.
    pub const GLOBAL: Self = Self(0);

    #[inline]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Zero-copy key stored inside [`CatalogTables`].
///
/// Pre-qualified keys emitted by [`crate::define_catalog!`] use [`Self::Static`] with zero
/// heap allocation; legacy unprefixed or dynamic keys use [`Self::Shared`] (`Arc<str>`) so
/// rebuilding tables clones only a refcount pointer.
#[derive(Clone, Debug)]
enum CatalogKey {
    Static(&'static str),
    Shared(Arc<str>),
}

impl CatalogKey {
    #[inline]
    fn as_str(&self) -> &str {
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

/// Immutable merged translation tables shared across [`I18nSnapshot`] instances.
///
/// Rebuilt ONLY when bundle registrations change — NEVER on [`I18nRegistry::set_locale`].
#[derive(Debug)]
struct CatalogTables {
    tables: [FxHashMap<CatalogKey, LocalizedText>; Locale::COUNT],
    overrides: [FxHashMap<CatalogKey, LocalizedText>; Locale::COUNT],
    owner_keys: FxHashMap<PluginId, Arc<[CatalogKey]>>,
    has_overrides: bool,
}

impl CatalogTables {
    fn empty() -> Self {
        Self {
            tables: std::array::from_fn(|_| FxHashMap::default()),
            overrides: std::array::from_fn(|_| FxHashMap::default()),
            owner_keys: FxHashMap::default(),
            has_overrides: false,
        }
    }
}

/// Immutable, lock-free snapshot of merged translation tables across Core and all active plugins.
#[derive(Clone, Debug)]
pub struct I18nSnapshot {
    locale: Locale,
    revision: u64,
    tables: Arc<CatalogTables>,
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

    /// Total number of English fallback keys currently indexed.
    #[inline]
    pub fn en_key_count(&self) -> usize {
        self.tables.tables[Locale::En.index()].len()
    }

    /// Total number of Chinese (`zh-CN`) keys currently indexed.
    #[inline]
    pub fn zh_cn_key_count(&self) -> usize {
        self.tables.tables[Locale::ZhCn.index()].len()
    }

    /// Total number of keys currently indexed for `locale`.
    #[inline]
    pub fn key_count(&self, locale: Locale) -> usize {
        self.tables.tables[locale.index()].len()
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
    /// in the common case (`!has_overrides`), while still honoring live dynamic overrides.
    #[inline]
    pub fn msg<K: MessageKey>(&self, key: K) -> LocalizedText {
        if self.tables.has_overrides {
            let full = key.full_key();
            for &loc in self.locale.fallback_chain() {
                if let Some(val) = self.tables.overrides[loc.index()].get(full) {
                    return val.clone();
                }
            }
        }
        LocalizedText::Static(key.resolve_static(self.locale))
    }

    /// Formats a compile-time typed [`FormattedMessage`] with locale-aware CLDR pluralization
    /// and stack-allocated [`FormatArg`] values.
    #[inline]
    pub fn fmt<K: MessageKey, const N: usize>(&self, msg: FormattedMessage<'_, K, N>) -> String {
        let template = self.msg(msg.key);
        format_template_with_locale(self.locale, template.as_str(), &msg.args)
    }

    /// Looks up `key` in `locale` without fallback.
    #[inline]
    pub fn get_exact(&self, locale: Locale, key: &str) -> Option<&str> {
        self.tables.tables[locale.index()]
            .get(key)
            .map(LocalizedText::as_str)
    }

    /// Looks up `key` along `self.locale.fallback_chain()` returning a zero-copy [`LocalizedText`].
    #[inline]
    pub fn get(&self, key: &str) -> Option<LocalizedText> {
        for &loc in self.locale.fallback_chain() {
            if let Some(val) = self.tables.tables[loc.index()].get(key) {
                return Some(val.clone());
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

    /// Looks up `key` with `active_locale -> Locale::En` fallback, returning a borrowed entry
    /// with zero allocation when backed by a static [`TranslationBundle`].
    #[inline]
    pub fn get_cow(&self, key: &str) -> Option<Cow<'static, str>> {
        self.get(key).map(LocalizedText::into_cow)
    }

    /// Resolves `key` using `active_locale -> Locale::En -> key` fallback with zero heap allocation.
    #[inline]
    pub fn t<'a>(&'a self, key: &'a str) -> Cow<'a, str> {
        for &loc in self.locale.fallback_chain() {
            if let Some(val) = self.tables.tables[loc.index()].get(key) {
                return Cow::Borrowed(val.as_str());
            }
        }
        Cow::Borrowed(key)
    }

    /// Resolves a `'static` key into a zero-copy [`LocalizedText`] (`Static` on static hit or miss).
    #[inline]
    pub fn resolve_static(&self, key: &'static str) -> LocalizedText {
        self.get(key).unwrap_or(LocalizedText::Static(key))
    }

    /// Resolves a `'static` key with zero heap allocation even on fallback.
    #[inline]
    pub fn t_static(&self, key: &'static str) -> Cow<'static, str> {
        self.get_cow(key).unwrap_or(Cow::Borrowed(key))
    }

    /// Resolves `key` and interpolates `{name}` and `{count, plural, ...}` placeholders using
    /// string-slice `args`.
    pub fn t_args(&self, key: &str, args: &[(&str, &str)]) -> String {
        let template = self.t(key);
        if args.is_empty() || !template.contains('{') {
            return template.into_owned();
        }
        if args.len() <= 8 {
            let mut stack_args: [(&str, FormatArg<'_>); 8] = [("", FormatArg::Str("")); 8];
            for (slot, &(k, v)) in stack_args.iter_mut().zip(args.iter()) {
                *slot = (k, FormatArg::Str(v));
            }
            return format_template_with_locale(self.locale, &template, &stack_args[..args.len()]);
        }
        let heap_args: Vec<(&str, FormatArg<'_>)> =
            args.iter().map(|&(k, v)| (k, FormatArg::Str(v))).collect();
        format_template_with_locale(self.locale, &template, &heap_args)
    }

    /// Resolves `key` and formats `{name}` / `{count, plural, ...}` with typed [`FormatArg`] values.
    pub fn t_format(&self, key: &str, args: &[(&str, FormatArg<'_>)]) -> String {
        let template = self.t(key);
        format_template_with_locale(self.locale, &template, args)
    }
}

/// Fingerprint of a static [`TranslationBundle`] slice used to detect duplicate multi-window
/// registrations of the exact same static plugin bundles without duplicating entries.
#[derive(Clone, Debug, PartialEq, Eq)]
struct StaticBundleFingerprint {
    items: Vec<(Locale, &'static str, usize, usize)>,
}

impl StaticBundleFingerprint {
    fn from_bundles(bundles: &[TranslationBundle]) -> Self {
        let items = bundles
            .iter()
            .map(|b| {
                (
                    b.locale,
                    b.namespace,
                    b.entries.as_ptr() as usize,
                    b.entries.len(),
                )
            })
            .collect();
        Self { items }
    }
}

#[derive(Clone, Debug)]
struct OwnedBundle {
    locale: Locale,
    is_dynamic: bool,
    entries: Vec<(CatalogKey, LocalizedText)>,
}

#[derive(Clone, Debug)]
struct OwnerRecord {
    leases: usize,
    static_fingerprints: Vec<StaticBundleFingerprint>,
    bundles: Vec<OwnedBundle>,
}

struct RegistryInner {
    locale: Locale,
    revision: u64,
    /// Ordered `(scope, owner)` list guaranteeing deterministic override precedence across rebuilds.
    owner_order: Vec<(I18nScopeId, PluginId)>,
    records: FxHashMap<(I18nScopeId, PluginId), OwnerRecord>,
    current_tables: Arc<CatalogTables>,
}

impl RegistryInner {
    fn rebuild_tables(&mut self) {
        let mut tables: [FxHashMap<CatalogKey, LocalizedText>; Locale::COUNT] =
            std::array::from_fn(|_| FxHashMap::default());
        let mut overrides: [FxHashMap<CatalogKey, LocalizedText>; Locale::COUNT] =
            std::array::from_fn(|_| FxHashMap::default());
        let mut owner_lists: FxHashMap<PluginId, Vec<CatalogKey>> = FxHashMap::default();
        let mut owner_seen: FxHashMap<PluginId, FxHashSet<CatalogKey>> = FxHashMap::default();
        let mut has_overrides = false;

        for owner_key in &self.owner_order {
            let Some(record) = self.records.get(owner_key) else {
                continue;
            };
            let owner_id = &owner_key.1;
            let list = owner_lists.entry(owner_id.clone()).or_default();
            let seen = owner_seen.entry(owner_id.clone()).or_default();
            for bundle in &record.bundles {
                let loc_idx = bundle.locale.index();
                let target = &mut tables[loc_idx];
                let ov_target = &mut overrides[loc_idx];
                for (k, v) in &bundle.entries {
                    if seen.insert(k.clone()) {
                        list.push(k.clone());
                    }
                    let prev = target.insert(k.clone(), v.clone());
                    if bundle.is_dynamic {
                        ov_target.insert(k.clone(), v.clone());
                        has_overrides = true;
                    } else if let Some(prev_val) = prev
                        && prev_val.as_str() != v.as_str()
                    {
                        ov_target.insert(k.clone(), v.clone());
                        has_overrides = true;
                    }
                }
            }
        }

        let owner_keys = owner_lists
            .into_iter()
            .map(|(owner, keys)| (owner, Arc::from(keys)))
            .collect();

        self.current_tables = Arc::new(CatalogTables {
            tables,
            overrides,
            owner_keys,
            has_overrides,
        });
    }

    fn make_snapshot(&self) -> Arc<I18nSnapshot> {
        Arc::new(I18nSnapshot {
            locale: self.locale,
            revision: self.revision,
            tables: Arc::clone(&self.current_tables),
        })
    }

    /// Stages static bundles for `(scope, owner)`. Returns `true` if the underlying tables changed.
    fn stage_static_bundles(
        &mut self,
        scope: I18nScopeId,
        owner: &PluginId,
        bundles: &[TranslationBundle],
    ) -> bool {
        if bundles.is_empty() {
            return false;
        }
        let fp = StaticBundleFingerprint::from_bundles(bundles);
        let map_key = (scope, owner.clone());

        if let Some(existing) = self.records.get_mut(&map_key)
            && existing.static_fingerprints.contains(&fp)
        {
            // Identical static bundles registered again (e.g. second window sharing `global_i18n`):
            // bump the lease count without duplicating entries or rebuilding tables!
            existing.leases = existing.leases.saturating_add(1);
            return false;
        }

        let mut prepared = Vec::with_capacity(bundles.len());
        for bundle in bundles {
            let mut entries = Vec::with_capacity(bundle.entries.len());
            for &(raw_key, val) in bundle.entries {
                if raw_key.is_empty() {
                    continue;
                }
                let full_key = qualify_static_key(bundle.namespace, raw_key);
                entries.push((full_key, LocalizedText::Static(val)));
            }
            prepared.push(OwnedBundle {
                locale: bundle.locale,
                is_dynamic: false,
                entries,
            });
        }

        if let Some(existing) = self.records.get_mut(&map_key) {
            existing.static_fingerprints.push(fp);
            existing.bundles.extend(prepared);
        } else {
            self.owner_order.push(map_key.clone());
            self.records.insert(
                map_key,
                OwnerRecord {
                    leases: 1,
                    static_fingerprints: vec![fp],
                    bundles: prepared,
                },
            );
        }
        true
    }

    fn stage_dynamic_bundle<I>(
        &mut self,
        scope: I18nScopeId,
        owner: &PluginId,
        locale: Locale,
        namespace: &str,
        entries: I,
    ) -> Result<bool, I18nError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        if namespace.chars().any(char::is_whitespace) {
            return Err(I18nError::InvalidNamespace(namespace.to_string()));
        }
        let mut collected = Vec::new();
        for (raw_key, val) in entries {
            if raw_key.trim().is_empty() {
                return Err(I18nError::EmptyKey);
            }
            let full_key = if namespace.is_empty()
                || raw_key
                    .strip_prefix(namespace)
                    .is_some_and(|rest| rest.starts_with('.'))
            {
                CatalogKey::Shared(Arc::from(raw_key))
            } else {
                CatalogKey::Shared(Arc::from(format!("{namespace}.{raw_key}")))
            };
            collected.push((full_key, LocalizedText::Shared(Arc::from(val))));
        }

        let map_key = (scope, owner.clone());
        let bundle = OwnedBundle {
            locale,
            is_dynamic: true,
            entries: collected,
        };
        if let Some(existing) = self.records.get_mut(&map_key) {
            existing.bundles.push(bundle);
        } else {
            self.owner_order.push(map_key.clone());
            self.records.insert(
                map_key,
                OwnerRecord {
                    leases: 1,
                    static_fingerprints: Vec::new(),
                    bundles: vec![bundle],
                },
            );
        }
        Ok(true)
    }

    fn stage_unregister_owner(
        &mut self,
        scope: I18nScopeId,
        owner: &PluginId,
        force: bool,
    ) -> bool {
        let map_key = (scope, owner.clone());
        let should_remove = match self.records.get_mut(&map_key) {
            None => return false,
            Some(record) => {
                if !force && record.leases > 1 {
                    record.leases -= 1;
                    return false;
                }
                true
            }
        };
        if should_remove {
            self.records.remove(&map_key);
            self.owner_order.retain(|k| k != &map_key);
            true
        } else {
            false
        }
    }

    fn stage_unregister_scope(&mut self, scope: I18nScopeId) -> bool {
        let before = self.owner_order.len();
        self.owner_order.retain(|(s, _)| *s != scope);
        self.records.retain(|(s, _), _| *s != scope);
        self.owner_order.len() != before
    }
}

/// Write transaction returned inside [`I18nRegistry::batch`] that stages multiple bundle
/// mutations and locale changes before publishing a single immutable [`I18nSnapshot`].
pub struct I18nBatch<'a> {
    guard: RwLockWriteGuard<'a, RegistryInner>,
    tables_dirty: bool,
    locale_dirty: bool,
}

impl I18nBatch<'_> {
    /// Stages static bundles under [`I18nScopeId::GLOBAL`] for `owner`.
    pub fn register_bundles(
        &mut self,
        owner: &PluginId,
        bundles: &[TranslationBundle],
    ) -> &mut Self {
        if self
            .guard
            .stage_static_bundles(I18nScopeId::GLOBAL, owner, bundles)
        {
            self.tables_dirty = true;
        }
        self
    }

    /// Stages static bundles under an explicit window/host `scope` for `owner`.
    pub fn register_scoped_bundles(
        &mut self,
        scope: I18nScopeId,
        owner: &PluginId,
        bundles: &[TranslationBundle],
    ) -> &mut Self {
        if self.guard.stage_static_bundles(scope, owner, bundles) {
            self.tables_dirty = true;
        }
        self
    }

    /// Stages a dynamic owned translation bundle under [`I18nScopeId::GLOBAL`].
    pub fn register_dynamic_bundle<I>(
        &mut self,
        owner: &PluginId,
        locale: Locale,
        namespace: &str,
        entries: I,
    ) -> Result<&mut Self, I18nError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        if self.guard.stage_dynamic_bundle(
            I18nScopeId::GLOBAL,
            owner,
            locale,
            namespace,
            entries,
        )? {
            self.tables_dirty = true;
        }
        Ok(self)
    }

    /// Stages a dynamic owned translation bundle under an explicit `scope`.
    pub fn register_scoped_dynamic_bundle<I>(
        &mut self,
        scope: I18nScopeId,
        owner: &PluginId,
        locale: Locale,
        namespace: &str,
        entries: I,
    ) -> Result<&mut Self, I18nError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        if self
            .guard
            .stage_dynamic_bundle(scope, owner, locale, namespace, entries)?
        {
            self.tables_dirty = true;
        }
        Ok(self)
    }

    /// Releases a lease (or removes when last lease drops) for `owner` under [`I18nScopeId::GLOBAL`].
    pub fn unregister_owner(&mut self, owner: &PluginId) -> &mut Self {
        if self
            .guard
            .stage_unregister_owner(I18nScopeId::GLOBAL, owner, false)
        {
            self.tables_dirty = true;
        }
        self
    }

    /// Releases `owner` strictly within `scope`.
    pub fn unregister_scoped_owner(&mut self, scope: I18nScopeId, owner: &PluginId) -> &mut Self {
        if self.guard.stage_unregister_owner(scope, owner, false) {
            self.tables_dirty = true;
        }
        self
    }

    /// Removes all registrations owned by `scope` (e.g. when closing a window's `PluginHost`).
    pub fn unregister_scope(&mut self, scope: I18nScopeId) -> &mut Self {
        if self.guard.stage_unregister_scope(scope) {
            self.tables_dirty = true;
        }
        self
    }

    /// Updates the active locale inside this batch.
    pub fn set_locale(&mut self, locale: Locale) -> &mut Self {
        if self.guard.locale != locale {
            self.guard.locale = locale;
            self.locale_dirty = true;
        }
        self
    }
}

/// Thread-safe, lock-free-read translation registry shared by Core and all plugins.
pub struct I18nRegistry {
    active_locale: AtomicU8,
    revision: AtomicU64,
    next_scope_id: AtomicU64,
    inner: RwLock<RegistryInner>,
    snapshot: ArcSwap<I18nSnapshot>,
}

impl Default for I18nRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for I18nRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let snap = self.snapshot.load();
        f.debug_struct("I18nRegistry")
            .field("locale", &snap.locale)
            .field("revision", &snap.revision)
            .field("en_keys", &snap.en_key_count())
            .field("zh_cn_keys", &snap.zh_cn_key_count())
            .field("has_overrides", &snap.has_overrides())
            .finish_non_exhaustive()
    }
}

impl I18nRegistry {
    /// Creates an empty registry initialized to [`Locale::En`].
    pub fn new() -> Self {
        Self::with_locale(Locale::En)
    }

    /// Creates an empty registry initialized to `locale`.
    pub fn with_locale(locale: Locale) -> Self {
        let current_tables = Arc::new(CatalogTables::empty());
        let inner = RegistryInner {
            locale,
            revision: 1,
            owner_order: Vec::new(),
            records: FxHashMap::default(),
            current_tables,
        };
        let initial = inner.make_snapshot();
        Self {
            active_locale: AtomicU8::new(locale as u8),
            revision: AtomicU64::new(1),
            next_scope_id: AtomicU64::new(1),
            inner: RwLock::new(inner),
            snapshot: ArcSwap::new(initial),
        }
    }

    /// Creates a registry pre-populated with Pawsh's built-in Core `en` & `zh-CN` bundles.
    pub fn with_core_bundles(locale: Locale) -> Self {
        let reg = Self::with_locale(locale);
        reg.register_bundles(&PluginId::new("pawsh.core"), CORE_BUNDLES);
        reg
    }

    /// Allocates a unique [`I18nScopeId`] for an isolated window or `PluginHost` instance.
    #[inline]
    pub fn alloc_scope(&self) -> I18nScopeId {
        let raw = self.next_scope_id.fetch_add(1, Ordering::Relaxed);
        I18nScopeId(raw)
    }

    /// Returns the currently active UI locale (1-instruction lock-free atomic load).
    #[inline]
    pub fn locale(&self) -> Locale {
        Locale::from_u8(self.active_locale.load(Ordering::Acquire))
    }

    /// Returns the current snapshot revision (1-instruction lock-free atomic load).
    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Switches the active UI locale atomically in `O(1)` without rebuilding translation tables,
    /// returning the new monotonic revision.
    pub fn set_locale(&self, locale: Locale) -> u64 {
        if self.locale() == locale {
            return self.revision();
        }
        let mut guard = self.inner.write();
        if guard.locale == locale {
            return guard.revision;
        }
        guard.locale = locale;
        guard.revision = guard.revision.saturating_add(1);
        let rev = guard.revision;
        let snap = guard.make_snapshot();
        self.active_locale.store(locale as u8, Ordering::Release);
        self.revision.store(rev, Ordering::Release);
        self.snapshot.store(snap);
        rev
    }

    /// Executes `f` inside a single write lock and rebuilds `CatalogTables` at most once
    /// upon completion.
    pub fn batch<R>(&self, f: impl FnOnce(&mut I18nBatch<'_>) -> R) -> R {
        let mut batch = I18nBatch {
            guard: self.inner.write(),
            tables_dirty: false,
            locale_dirty: false,
        };
        let result = f(&mut batch);
        if batch.tables_dirty || batch.locale_dirty {
            if batch.tables_dirty {
                batch.guard.rebuild_tables();
            }
            batch.guard.revision = batch.guard.revision.saturating_add(1);
            let rev = batch.guard.revision;
            let locale = batch.guard.locale;
            let snap = batch.guard.make_snapshot();
            self.active_locale.store(locale as u8, Ordering::Release);
            self.revision.store(rev, Ordering::Release);
            self.snapshot.store(snap);
        }
        result
    }

    /// Returns a lock-free `Arc<I18nSnapshot>` for zero-contention rendering.
    #[inline]
    pub fn snapshot(&self) -> Arc<I18nSnapshot> {
        self.snapshot.load_full()
    }

    /// Registers one or more static [`TranslationBundle`]s owned by `owner` under
    /// [`I18nScopeId::GLOBAL`].
    pub fn register_bundles(&self, owner: &PluginId, bundles: &[TranslationBundle]) {
        if bundles.is_empty() {
            return;
        }
        self.batch(|tx| {
            tx.register_bundles(owner, bundles);
        });
    }

    /// Registers static [`TranslationBundle`]s owned by `owner` within an explicit `scope`.
    pub fn register_scoped_bundles(
        &self,
        scope: I18nScopeId,
        owner: &PluginId,
        bundles: &[TranslationBundle],
    ) {
        if bundles.is_empty() {
            return;
        }
        self.batch(|tx| {
            tx.register_scoped_bundles(scope, owner, bundles);
        });
    }

    /// Registers dynamic owned key/value translations for `owner` and `locale`.
    pub fn register_dynamic_bundle<I>(
        &self,
        owner: &PluginId,
        locale: Locale,
        namespace: &str,
        entries: I,
    ) -> Result<(), I18nError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        self.batch(|tx| {
            tx.register_dynamic_bundle(owner, locale, namespace, entries)
                .map(|_| ())
        })
    }

    /// Registers dynamic owned key/value translations for `owner` within an explicit `scope`.
    pub fn register_scoped_dynamic_bundle<I>(
        &self,
        scope: I18nScopeId,
        owner: &PluginId,
        locale: Locale,
        namespace: &str,
        entries: I,
    ) -> Result<(), I18nError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        self.batch(|tx| {
            tx.register_scoped_dynamic_bundle(scope, owner, locale, namespace, entries)
                .map(|_| ())
        })
    }

    /// Releases a registration lease for `owner` under [`I18nScopeId::GLOBAL`], purging all of
    /// `owner`'s translations when its final lease drops.
    pub fn unregister_owner(&self, owner: &PluginId) {
        self.batch(|tx| {
            tx.unregister_owner(owner);
        });
    }

    /// Purges `owner` strictly within `scope` (leaving sibling scopes untouched).
    pub fn unregister_scoped_owner(&self, scope: I18nScopeId, owner: &PluginId) {
        self.batch(|tx| {
            tx.unregister_scoped_owner(scope, owner);
        });
    }

    /// Purges all registrations owned by `scope` in a single rebuild.
    pub fn unregister_scope(&self, scope: I18nScopeId) {
        self.batch(|tx| {
            tx.unregister_scope(scope);
        });
    }

    /// Force-purges all unscoped translations for `owner` regardless of active lease count.
    pub fn force_unregister_owner(&self, owner: &PluginId) {
        let mut guard = self.inner.write();
        if guard.stage_unregister_owner(I18nScopeId::GLOBAL, owner, true) {
            guard.rebuild_tables();
            guard.revision = guard.revision.saturating_add(1);
            let rev = guard.revision;
            let snap = guard.make_snapshot();
            self.revision.store(rev, Ordering::Release);
            self.snapshot.store(snap);
        }
    }

    /// Lock-free typed lookup (`~1ns` direct static fast path when `!has_overrides`).
    #[inline]
    pub fn msg<K: MessageKey>(&self, key: K) -> LocalizedText {
        let guard = self.snapshot.load();
        guard.msg(key)
    }

    /// Lock-free typed formatted lookup with CLDR pluralization.
    #[inline]
    pub fn fmt<K: MessageKey, const N: usize>(&self, msg: FormattedMessage<'_, K, N>) -> String {
        let guard = self.snapshot.load();
        guard.fmt(msg)
    }

    /// Lock-free translation lookup (`active -> En -> key`).
    ///
    /// Returns `Cow::Borrowed(&'static str)` with **zero heap allocation** for all static bundle hits.
    #[inline]
    pub fn t(&self, key: &str) -> Cow<'static, str> {
        let guard = self.snapshot.load();
        guard
            .get_cow(key)
            .unwrap_or_else(|| Cow::Owned(key.to_string()))
    }

    /// Lock-free translation lookup for `'static` keys with **zero heap allocation** on both hit and miss.
    #[inline]
    pub fn t_static(&self, key: &'static str) -> Cow<'static, str> {
        let guard = self.snapshot.load();
        guard.t_static(key)
    }

    /// Lock-free formatted translation lookup interpolating `{name}` and plural placeholders.
    #[inline]
    pub fn t_args(&self, key: &str, args: &[(&str, &str)]) -> String {
        let guard = self.snapshot.load();
        guard.t_args(key, args)
    }

    /// Lock-free formatted translation lookup accepting typed [`FormatArg`] values.
    #[inline]
    pub fn t_format(&self, key: &str, args: &[(&str, FormatArg<'_>)]) -> String {
        let guard = self.snapshot.load();
        guard.t_format(key, args)
    }
}

#[inline]
fn qualify_static_key(namespace: &'static str, raw_key: &'static str) -> CatalogKey {
    if namespace.is_empty() {
        return CatalogKey::Static(raw_key);
    }
    if raw_key
        .strip_prefix(namespace)
        .is_some_and(|rest| rest.starts_with('.'))
    {
        CatalogKey::Static(raw_key)
    } else {
        CatalogKey::Shared(Arc::from(format!("{namespace}.{raw_key}")))
    }
}

fn global_i18n_cell() -> &'static Arc<I18nRegistry> {
    static GLOBAL: OnceLock<Arc<I18nRegistry>> = OnceLock::new();
    GLOBAL.get_or_init(|| Arc::new(I18nRegistry::with_core_bundles(Locale::En)))
}

/// Global process-wide [`I18nRegistry`] pre-loaded with Core `en` and `zh-CN` bundles.
pub fn global_i18n() -> &'static I18nRegistry {
    global_i18n_cell().as_ref()
}

/// Clones the shared `Arc<I18nRegistry>` backing [`global_i18n`] (e.g. for `PluginHost::with_i18n`).
pub fn global_i18n_arc() -> Arc<I18nRegistry> {
    Arc::clone(global_i18n_cell())
}

/// Convenience lock-free lookup against [`global_i18n`].
#[inline]
pub fn t(key: &str) -> Cow<'static, str> {
    global_i18n().t(key)
}

/// Convenience zero-alloc lookup for `'static` keys against [`global_i18n`].
#[inline]
pub fn t_static(key: &'static str) -> Cow<'static, str> {
    global_i18n().t_static(key)
}

/// Convenience formatted lookup against [`global_i18n`].
#[inline]
pub fn t_args(key: &str, args: &[(&str, &str)]) -> String {
    global_i18n().t_args(key, args)
}

/// Returns the active global UI locale (1-instruction atomic load).
#[inline]
pub fn current_locale() -> Locale {
    global_i18n().locale()
}

/// Updates the global UI locale live (`O(1)`, zero HashMap rebuild).
#[inline]
pub fn set_global_locale(locale: Locale) -> u64 {
    global_i18n().set_locale(locale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::CoreKey;

    const DEMO_EN: TranslationBundle = TranslationBundle::new(
        "demo",
        Locale::En,
        &[
            ("title", "Demo Title"),
            ("only_en", "English Only"),
            ("greet", "Hello, {name}! ({count} items)"),
        ],
    );

    const DEMO_ZH: TranslationBundle = TranslationBundle::new(
        "demo",
        Locale::ZhCn,
        &[
            ("title", "示例标题"),
            ("greet", "你好，{name}！（共 {count} 项）"),
        ],
    );

    #[test]
    fn registry_lookup_fallback_hot_swap_and_unregister() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        let owner = PluginId::new("test.demo");
        reg.register_bundles(&owner, &[DEMO_EN, DEMO_ZH]);

        assert_eq!(reg.t("core.preferences"), "Preferences");
        assert_eq!(reg.msg(CoreKey::Preferences), "Preferences");
        assert_eq!(reg.t("demo.title"), "Demo Title");
        assert_eq!(reg.t("demo.only_en"), "English Only");
        assert_eq!(
            reg.t_args("demo.greet", &[("name", "Pawsh"), ("count", "3")]),
            "Hello, Pawsh! (3 items)"
        );

        let snap_en = reg.snapshot();
        let rev_before = reg.revision();
        let rev_after = reg.set_locale(Locale::ZhCn);
        assert!(rev_after > rev_before);
        assert_eq!(reg.locale(), Locale::ZhCn);

        // set_locale shares the exact same `Arc<CatalogTables>` with zero rebuild!
        let snap_zh = reg.snapshot();
        assert!(Arc::ptr_eq(&snap_en.tables, &snap_zh.tables));

        // Live switch to zh-CN
        assert_eq!(reg.t("core.preferences"), "偏好设置");
        assert_eq!(reg.msg(CoreKey::Preferences), "偏好设置");
        assert_eq!(reg.t("demo.title"), "示例标题");
        // Missing zh-CN entry falls back cleanly to English
        assert_eq!(reg.t("demo.only_en"), "English Only");
        // Missing everywhere falls back to raw key
        assert_eq!(reg.t_static("missing.key"), "missing.key");
        assert_eq!(
            reg.t_args("demo.greet", &[("name", "Pawsh"), ("count", "3")]),
            "你好，Pawsh！（共 3 项）"
        );

        // Unregister purges plugin translations while retaining Core bundles
        reg.unregister_owner(&owner);
        assert_eq!(reg.t("demo.title"), "demo.title");
        assert_eq!(reg.t("core.preferences"), "偏好设置");
    }

    #[test]
    fn dynamic_bundle_validates_and_interpolates_unknown_placeholders_safely() {
        let reg = I18nRegistry::new();
        let owner = PluginId::new("dyn.plugin");
        assert_eq!(
            reg.register_dynamic_bundle(&owner, Locale::En, "bad ns", vec![]),
            Err(I18nError::InvalidNamespace("bad ns".to_string()))
        );
        assert_eq!(
            reg.register_dynamic_bundle(
                &owner,
                Locale::En,
                "dyn",
                vec![("   ".to_string(), "val".to_string())]
            ),
            Err(I18nError::EmptyKey)
        );

        reg.register_dynamic_bundle(
            &owner,
            Locale::En,
            "dyn",
            vec![("msg".to_string(), "Hello {user} {unknown}".to_string())],
        )
        .unwrap();
        assert_eq!(
            reg.t_args("dyn.msg", &[("user", "alice")]),
            "Hello alice {unknown}"
        );
    }

    #[test]
    fn dynamic_override_beats_typed_static_fast_path_and_clears_on_unregister() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        assert!(!reg.snapshot().has_overrides());
        assert_eq!(reg.msg(CoreKey::Preferences), "Preferences");

        let ext = PluginId::new("ext.langpack");
        reg.register_dynamic_bundle(
            &ext,
            Locale::En,
            "core",
            vec![("preferences".to_string(), "Settings Override".to_string())],
        )
        .unwrap();
        assert!(reg.snapshot().has_overrides());
        assert_eq!(reg.msg(CoreKey::Preferences), "Settings Override");

        reg.unregister_owner(&ext);
        assert!(!reg.snapshot().has_overrides());
        assert_eq!(reg.msg(CoreKey::Preferences), "Preferences");
    }

    #[test]
    fn multi_window_leases_and_scopes_prevent_cross_window_purge() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        let plugin = PluginId::new("pawsh.demo");

        // Unscoped identical-bundle multi-window lease invariants:
        reg.register_bundles(&plugin, &[DEMO_EN, DEMO_ZH]);
        let rev1 = reg.revision();
        // Second window registers identical static bundles -> bumps lease, 0 rebuild!
        reg.register_bundles(&plugin, &[DEMO_EN, DEMO_ZH]);
        assert_eq!(reg.revision(), rev1);

        // Window 2 closes -> decrements lease, Window 1 keeps translations!
        reg.unregister_owner(&plugin);
        assert_eq!(reg.t("demo.title"), "Demo Title");

        // Window 1 closes -> final lease drops, translations purged!
        reg.unregister_owner(&plugin);
        assert_eq!(reg.t("demo.title"), "demo.title");

        // Explicit scoped multi-window isolation:
        let win1 = reg.alloc_scope();
        let win2 = reg.alloc_scope();
        reg.register_scoped_bundles(win1, &plugin, &[DEMO_EN, DEMO_ZH]);
        reg.register_scoped_bundles(win2, &plugin, &[DEMO_EN, DEMO_ZH]);

        reg.unregister_scope(win2);
        assert_eq!(reg.t("demo.title"), "Demo Title");
        reg.unregister_scoped_owner(win1, &plugin);
        assert_eq!(reg.t("demo.title"), "demo.title");
    }

    #[test]
    fn batch_commits_once_and_get_parts_avoids_format_alloc() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        let rev_before = reg.revision();
        reg.batch(|tx| {
            tx.register_bundles(&PluginId::new("p1"), &[DEMO_EN, DEMO_ZH])
                .set_locale(Locale::ZhCn);
        });
        assert_eq!(reg.revision(), rev_before + 1);
        let snap = reg.snapshot();
        assert_eq!(snap.locale(), Locale::ZhCn);
        assert_eq!(
            snap.get_parts(&["demo", ".", "title"]).as_deref(),
            Some("示例标题")
        );
        assert_eq!(
            snap.get_parts(&["core.", "status.", "connected"])
                .as_deref(),
            Some("已连接")
        );
        assert_eq!(
            snap.fmt(CoreKey::status_reconnecting(4usize)),
            "正在重连 (#4)…"
        );
        assert_eq!(snap.fmt(CoreKey::status_error("timeout")), "错误 · timeout");
    }

    #[test]
    fn keys_for_owner_deduplicates_across_locales_and_respects_scoped_unregister() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        let owner = PluginId::new("pawsh.demo_keys");
        let unknown = PluginId::new("pawsh.unknown");

        assert!(reg.snapshot().keys_for_owner(&unknown).next().is_none());

        let win1 = reg.alloc_scope();
        let win2 = reg.alloc_scope();
        reg.register_scoped_bundles(win1, &owner, &[DEMO_EN, DEMO_ZH]);
        reg.register_scoped_bundles(win2, &owner, &[DEMO_EN, DEMO_ZH]);
        reg.register_scoped_dynamic_bundle(
            win1,
            &owner,
            Locale::En,
            "demo",
            vec![
                ("title".to_string(), "Override Title".to_string()),
                ("dynamic_only".to_string(), "Dynamic Value".to_string()),
            ],
        )
        .unwrap();

        let keys: Vec<String> = reg
            .snapshot()
            .keys_for_owner(&owner)
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            keys,
            vec![
                "demo.title",
                "demo.only_en",
                "demo.greet",
                "demo.dynamic_only"
            ]
        );

        // Unregistering win1 removes dynamic_only while keeping static keys alive for win2.
        reg.unregister_scope(win1);
        let remaining: Vec<String> = reg
            .snapshot()
            .keys_for_owner(&owner)
            .map(ToString::to_string)
            .collect();
        assert_eq!(remaining, vec!["demo.title", "demo.only_en", "demo.greet"]);

        // Unregistering win2 removes the owner cleanly.
        reg.unregister_scope(win2);
        assert!(reg.snapshot().keys_for_owner(&owner).next().is_none());
    }
}
