//! Lock-free-read, multi-window-safe [`I18nRegistry`], batched transactions ([`I18nBatch`]),
//! and immutable [`I18nSnapshot`] backed by shared `Arc<CatalogTables>` and pure-Rust
//! [`fluent_bundle::concurrent::FluentBundle`] resources.
//!
//! Key properties:
//! - [`I18nRegistry::locale`] & [`I18nRegistry::revision`]: single-instruction `AtomicU16`/`AtomicU64`.
//! - [`I18nRegistry::set_locale`]: `< 50ns`, zero table rebuilds, zero key clones (shares `Arc<CatalogTables>`).
//! - [`I18nRegistry::batch`]: rebuilds `CatalogTables` **once** across arbitrarily many registrations.
//! - [`I18nSnapshot::msg`]: `O(1)` Fluent-cached static bypass when no runtime override exists.
//! - [`I18nSnapshot::fmt`] / [`I18nSnapshot::t_args`] / [`I18nSnapshot::t_format`]: formats Fluent
//!   `.ftl` resources via `fluent_bundle::FluentBundle` (`use_isolating(false)` + `PLATFORM()`) with
//!   full BCP-47 fallback chains (`zh-HK` → `zh` → `en`).
//! - Data-driven runtime folder loading via [`I18nRegistry::load_locales_from_dir`].

use super::core_catalog::CORE_BUNDLES;
mod snapshot;
#[cfg(test)]
mod tests;

pub use snapshot::I18nSnapshot;
use snapshot::{CatalogKey, CatalogTables, LocaleTable};

use super::fluent_runtime::{
    cached_static_fluent_resource, extract_resource_messages, fluent_id_to_key,
    format_fluent_message, parse_fluent_resource,
};
use super::locale::{
    Locale, MAX_FTL_FILE_BYTES, MAX_FTL_FILES_PER_LOCALE, MAX_LOCALE_META_BYTES,
    parse_locale_meta_native_name, read_bounded_regular_file,
};
use super::text::{FormatArg, FormattedMessage, LocalizedText, MessageKey, TranslationBundle};
use crate::id::PluginId;
use arc_swap::ArcSwap;
use fluent_bundle::FluentResource;
use parking_lot::{RwLock, RwLockWriteGuard};
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use thiserror::Error;

/// Errors produced when validating or registering dynamic translation bundles or `.ftl` files.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum I18nError {
    #[error("translation key must not be empty")]
    EmptyKey,
    #[error("translation namespace contains invalid whitespace: '{0}'")]
    InvalidNamespace(String),
    #[error("invalid Fluent resource for locale '{locale}': {detail}")]
    InvalidFluentResource { locale: String, detail: String },
    #[error("failed to read locale directory '{path}': {detail}")]
    IoError { path: String, detail: String },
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

/// Fingerprint of a static [`TranslationBundle`] slice used to detect duplicate multi-window
/// registrations of the exact same static plugin bundles without duplicating entries.
#[derive(Clone, Debug, PartialEq, Eq)]
struct StaticBundleFingerprint {
    items: Vec<(Locale, &'static str, usize, usize, usize)>,
}

impl StaticBundleFingerprint {
    fn from_bundles(bundles: &[TranslationBundle]) -> Self {
        let items = bundles
            .iter()
            .map(|b| {
                let ftl_ptr = b.ftl_source.map_or(0, |s| s.as_ptr() as usize);
                (
                    b.resolved_locale(),
                    b.namespace,
                    b.entries.as_ptr() as usize,
                    b.entries.len(),
                    ftl_ptr,
                )
            })
            .collect();
        Self { items }
    }
}

#[derive(Clone)]
enum OwnedBundlePayload {
    KeyValue(Vec<(CatalogKey, LocalizedText)>),
    Fluent {
        resource: Arc<FluentResource>,
        /// `(full_key, fluent_id)` mappings extracted at staging time.
        keys: Vec<(CatalogKey, Arc<str>)>,
    },
}

#[derive(Clone)]
struct OwnedBundle {
    locale: Locale,
    is_dynamic: bool,
    payload: OwnedBundlePayload,
}

#[derive(Clone)]
struct OwnerRecord {
    leases: usize,
    static_fingerprints: Vec<StaticBundleFingerprint>,
    bundles: Vec<OwnedBundle>,
}

struct RegistryInner {
    locale: Locale,
    revision: u64,
    /// When `true` (process-global [`global_i18n`] registry), staging static bundles containing
    /// non-builtin embedded `locales/<lang>/` folders automatically registers those locales into
    /// [`Locale::available`] so UI language selectors expose them.
    register_locales_globally: bool,
    /// Ordered `(scope, owner)` list guaranteeing deterministic override precedence across rebuilds.
    owner_order: Vec<(I18nScopeId, PluginId)>,
    records: FxHashMap<(I18nScopeId, PluginId), OwnerRecord>,
    current_tables: Arc<CatalogTables>,
}

impl RegistryInner {
    fn rebuild_tables(&mut self) {
        let mut locales: Vec<Option<LocaleTable>> = Vec::new();
        let mut registered_locales: Vec<Locale> = vec![Locale::En, Locale::ZhCn];
        let mut owner_lists: FxHashMap<PluginId, Vec<CatalogKey>> = FxHashMap::default();
        let mut owner_seen: FxHashMap<PluginId, FxHashSet<CatalogKey>> = FxHashMap::default();
        let mut has_overrides = false;

        let ensure_locale_table = |locales: &mut Vec<Option<LocaleTable>>,
                                   registered: &mut Vec<Locale>,
                                   loc: Locale|
         -> usize {
            let idx = loc.index();
            if locales.len() <= idx {
                locales.resize_with(idx + 1, || None);
            }
            if locales[idx].is_none() {
                locales[idx] = Some(LocaleTable::new());
            }
            if !registered.contains(&loc) {
                registered.push(loc);
            }
            idx
        };

        for owner_key in &self.owner_order {
            let Some(record) = self.records.get(owner_key) else {
                continue;
            };
            let owner_id = &owner_key.1;
            let list = owner_lists.entry(owner_id.clone()).or_default();
            let seen = owner_seen.entry(owner_id.clone()).or_default();

            for bundle in &record.bundles {
                let idx = ensure_locale_table(&mut locales, &mut registered_locales, bundle.locale);
                let Some(table) = locales[idx].as_mut() else {
                    continue;
                };

                match &bundle.payload {
                    OwnedBundlePayload::KeyValue(entries) => {
                        for (k, v) in entries {
                            if seen.insert(k.clone()) {
                                list.push(k.clone());
                            }
                            let prev = table.entries.insert(k.clone(), v.clone());
                            table.fluent_ids.remove(k.as_str());
                            if bundle.is_dynamic {
                                table.overrides.insert(k.clone(), v.clone());
                                table.fluent_override_ids.remove(k.as_str());
                                has_overrides = true;
                            } else if let Some(prev_val) = prev
                                && prev_val.as_str() != v.as_str()
                            {
                                table.overrides.insert(k.clone(), v.clone());
                                table.fluent_override_ids.remove(k.as_str());
                                has_overrides = true;
                            }
                        }
                    }
                    OwnedBundlePayload::Fluent { resource, keys } => {
                        let fluent_bundle = table.ensure_fluent_bundle(bundle.locale);
                        fluent_bundle.add_resource_overriding(Arc::clone(resource));

                        // Pre-render each message once for fast plain `t()` / `get_exact()` access.
                        let mut rendered_pairs = Vec::with_capacity(keys.len());
                        for (k, fluent_id) in keys {
                            if let Some(rendered) =
                                format_fluent_message(fluent_bundle, fluent_id, None)
                            {
                                rendered_pairs.push((
                                    k.clone(),
                                    Arc::clone(fluent_id),
                                    LocalizedText::Shared(Arc::from(rendered)),
                                ));
                            }
                        }

                        for (k, fluent_id, val) in rendered_pairs {
                            if seen.insert(k.clone()) {
                                list.push(k.clone());
                            }
                            let prev = table.entries.insert(k.clone(), val.clone());
                            table.fluent_ids.insert(k.clone(), Arc::clone(&fluent_id));
                            if bundle.is_dynamic {
                                table.overrides.remove(k.as_str());
                                table.fluent_override_ids.insert(k.clone(), fluent_id);
                                has_overrides = true;
                            } else if let Some(prev_val) = prev
                                && prev_val.as_str() != val.as_str()
                            {
                                table.overrides.remove(k.as_str());
                                table.fluent_override_ids.insert(k.clone(), fluent_id);
                                has_overrides = true;
                            }
                        }
                    }
                }
            }
        }

        let owner_keys = owner_lists
            .into_iter()
            .map(|(owner, keys)| (owner, Arc::from(keys)))
            .collect();

        self.current_tables = Arc::new(CatalogTables {
            locales,
            registered_locales,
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
            existing.leases = existing.leases.saturating_add(1);
            return false;
        }

        let mut prepared = Vec::with_capacity(bundles.len());
        let register_globally = self.register_locales_globally;
        for bundle in bundles {
            let loc = bundle.resolve_and_register_locale(register_globally);
            if let Some(ftl_src) = bundle.ftl_source {
                let resource = cached_static_fluent_resource(ftl_src);
                let keys: Vec<(CatalogKey, Arc<str>)> = if bundle.fluent_keys.is_empty() {
                    extract_resource_messages(&resource)
                        .into_iter()
                        .map(|(id, _)| {
                            let full_key = fluent_id_to_key(&id).into_owned();
                            (CatalogKey::Shared(Arc::from(full_key)), Arc::from(id))
                        })
                        .collect()
                } else {
                    bundle
                        .fluent_keys
                        .iter()
                        .map(|&(full_key, fluent_id)| {
                            (CatalogKey::Static(full_key), Arc::from(fluent_id))
                        })
                        .collect()
                };
                prepared.push(OwnedBundle {
                    locale: loc,
                    is_dynamic: false,
                    payload: OwnedBundlePayload::Fluent { resource, keys },
                });
            } else {
                let mut entries = Vec::with_capacity(bundle.entries.len());
                for &(raw_key, val) in bundle.entries {
                    if raw_key.is_empty() {
                        continue;
                    }
                    let full_key = qualify_static_key(bundle.namespace, raw_key);
                    entries.push((full_key, LocalizedText::Static(val)));
                }
                prepared.push(OwnedBundle {
                    locale: loc,
                    is_dynamic: false,
                    payload: OwnedBundlePayload::KeyValue(entries),
                });
            }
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
            payload: OwnedBundlePayload::KeyValue(collected),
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

    fn stage_fluent_resource(
        &mut self,
        scope: I18nScopeId,
        owner: &PluginId,
        locale: Locale,
        ftl_source: &str,
    ) -> Result<usize, I18nError> {
        let resource = parse_fluent_resource(ftl_source).map_err(|detail| {
            I18nError::InvalidFluentResource {
                locale: locale.code().to_string(),
                detail,
            }
        })?;
        let extracted = extract_resource_messages(&resource);
        let msg_count = extracted.len();
        let keys: Vec<(CatalogKey, Arc<str>)> = extracted
            .into_iter()
            .map(|(id, _)| {
                let full_key = fluent_id_to_key(&id).into_owned();
                (CatalogKey::Shared(Arc::from(full_key)), Arc::from(id))
            })
            .collect();

        let map_key = (scope, owner.clone());
        let bundle = OwnedBundle {
            locale,
            is_dynamic: true,
            payload: OwnedBundlePayload::Fluent { resource, keys },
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
        Ok(msg_count)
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

    /// Stages a Fluent `.ftl` resource string under [`I18nScopeId::GLOBAL`] for `owner` and `locale`.
    pub fn register_fluent_resource(
        &mut self,
        owner: &PluginId,
        locale: Locale,
        ftl_source: &str,
    ) -> Result<usize, I18nError> {
        let count =
            self.guard
                .stage_fluent_resource(I18nScopeId::GLOBAL, owner, locale, ftl_source)?;
        self.tables_dirty = true;
        Ok(count)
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
    active_locale: AtomicU16,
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
            .field("available_locales", &snap.available_locales())
            .field("has_overrides", &snap.has_overrides())
            .finish_non_exhaustive()
    }
}

impl I18nRegistry {
    /// Creates an empty registry initialized to [`Locale::En`].
    pub fn new() -> Self {
        Self::with_locale(Locale::En)
    }

    /// Creates an empty registry initialized to `locale` (isolated: does not mutate global
    /// [`Locale::available`] when staging static bundles).
    pub fn with_locale(locale: Locale) -> Self {
        Self::new_inner(locale, false)
    }

    /// Creates a registry initialized to `locale` that automatically registers any non-builtin
    /// compile-time discovered `locales/<lang>/` bundles into [`Locale::available`].
    pub fn with_global_locale_registration(locale: Locale) -> Self {
        Self::new_inner(locale, true)
    }

    fn new_inner(locale: Locale, register_locales_globally: bool) -> Self {
        let current_tables = Arc::new(CatalogTables::empty());
        let inner = RegistryInner {
            locale,
            revision: 1,
            register_locales_globally,
            owner_order: Vec::new(),
            records: FxHashMap::default(),
            current_tables,
        };
        let initial = inner.make_snapshot();
        Self {
            active_locale: AtomicU16::new(locale.as_u16()),
            revision: AtomicU64::new(1),
            next_scope_id: AtomicU64::new(1),
            inner: RwLock::new(inner),
            snapshot: ArcSwap::new(initial),
        }
    }

    /// Creates a registry pre-populated with Pawsh's built-in Core Fluent bundles.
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
        Locale::from_u16(self.active_locale.load(Ordering::Acquire))
    }

    /// Returns the ordered list of locales available in this registry (built-ins plus any
    /// dynamically loaded locale packs).
    #[inline]
    pub fn available_locales(&self) -> Vec<Locale> {
        self.snapshot.load().available_locales().to_vec()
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
        self.active_locale.store(locale.as_u16(), Ordering::Release);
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
            self.active_locale.store(locale.as_u16(), Ordering::Release);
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

    /// Parses and registers a dynamic Fluent `.ftl` resource for `owner` and `locale`.
    pub fn register_fluent_resource(
        &self,
        owner: &PluginId,
        locale: Locale,
        ftl_source: &str,
    ) -> Result<usize, I18nError> {
        self.batch(|tx| tx.register_fluent_resource(owner, locale, ftl_source))
    }

    /// Dynamically discovers and loads all `<lang>/*.ftl` locale packs under `locales_dir`
    /// without modifying Rust code (returning all discovered [`Locale`] handles).
    ///
    /// Security & bounds enforced:
    /// - Rejects symlinks for `locales_dir`, `<lang>/` subdirectories, `.ftl` files, and
    ///   `locale.toml` metadata files via `symlink_metadata`.
    /// - Bounds reads with `Read::take` to [`MAX_FTL_FILE_BYTES`] (`2 MiB`),
    ///   [`MAX_LOCALE_META_BYTES`] (`16 KiB`), and [`MAX_FTL_FILES_PER_LOCALE`] (`256`).
    ///
    /// When `register_globally` is `true`, discovered locales are also added to
    /// [`Locale::available`] so UI language selectors display them automatically.
    pub fn load_locales_from_dir(
        &self,
        owner: &PluginId,
        locales_dir: &Path,
        register_globally: bool,
    ) -> Result<Vec<Locale>, I18nError> {
        let root_meta =
            std::fs::symlink_metadata(locales_dir).map_err(|err| I18nError::IoError {
                path: locales_dir.display().to_string(),
                detail: err.to_string(),
            })?;
        if root_meta.file_type().is_symlink() {
            return Err(I18nError::IoError {
                path: locales_dir.display().to_string(),
                detail: "symlinks are not permitted for locales directory".to_string(),
            });
        }
        if !root_meta.file_type().is_dir() {
            return Err(I18nError::IoError {
                path: locales_dir.display().to_string(),
                detail: "locales path is not a directory".to_string(),
            });
        }

        let root_entries = std::fs::read_dir(locales_dir).map_err(|err| I18nError::IoError {
            path: locales_dir.display().to_string(),
            detail: err.to_string(),
        })?;

        let mut lang_dirs: Vec<(String, std::path::PathBuf)> = Vec::new();
        for entry_res in root_entries {
            let entry = entry_res.map_err(|err| I18nError::IoError {
                path: locales_dir.display().to_string(),
                detail: err.to_string(),
            })?;
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).map_err(|err| I18nError::IoError {
                path: path.display().to_string(),
                detail: err.to_string(),
            })?;
            if meta.file_type().is_symlink() {
                return Err(I18nError::IoError {
                    path: path.display().to_string(),
                    detail: "symlinks are not permitted in locale packs".to_string(),
                });
            }
            if !meta.file_type().is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let Ok(lang_id) = name
                .replace('_', "-")
                .parse::<unic_langid::LanguageIdentifier>()
            else {
                continue;
            };
            lang_dirs.push((lang_id.to_string(), path));
        }

        lang_dirs.sort_by(|(a, _), (b, _)| {
            let rank = |s: &str| match s {
                "en" => 0u8,
                "zh-CN" => 1u8,
                _ => 2u8,
            };
            rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
        });

        let mut loaded_files: Vec<(Locale, String)> = Vec::new();
        let mut loaded_locales: Vec<Locale> = Vec::new();

        for (tag, lang_dir) in lang_dirs {
            let read_dir = std::fs::read_dir(&lang_dir).map_err(|err| I18nError::IoError {
                path: lang_dir.display().to_string(),
                detail: err.to_string(),
            })?;

            let mut ftl_paths: Vec<std::path::PathBuf> = Vec::new();
            let mut meta_path: Option<std::path::PathBuf> = None;

            for entry_res in read_dir {
                let entry = entry_res.map_err(|err| I18nError::IoError {
                    path: lang_dir.display().to_string(),
                    detail: err.to_string(),
                })?;
                let path = entry.path();
                let is_ftl = path.extension().is_some_and(|ext| ext == "ftl");
                let is_meta = path.file_name().is_some_and(|name| name == "locale.toml");
                if !is_ftl && !is_meta {
                    continue;
                }
                let meta = std::fs::symlink_metadata(&path).map_err(|err| I18nError::IoError {
                    path: path.display().to_string(),
                    detail: err.to_string(),
                })?;
                if meta.file_type().is_symlink() {
                    return Err(I18nError::IoError {
                        path: path.display().to_string(),
                        detail: "symlinks are not permitted in locale packs".to_string(),
                    });
                }
                if !meta.file_type().is_file() {
                    return Err(I18nError::IoError {
                        path: path.display().to_string(),
                        detail: "locale resource must be a regular file".to_string(),
                    });
                }
                if is_meta {
                    meta_path = Some(path);
                } else {
                    ftl_paths.push(path);
                }
            }

            if ftl_paths.is_empty() {
                continue;
            }
            if ftl_paths.len() > MAX_FTL_FILES_PER_LOCALE {
                return Err(I18nError::IoError {
                    path: lang_dir.display().to_string(),
                    detail: format!(
                        "locale directory exceeds maximum of {MAX_FTL_FILES_PER_LOCALE} .ftl files"
                    ),
                });
            }
            ftl_paths.sort();

            let native_name = if let Some(ref mp) = meta_path {
                let meta_text =
                    read_bounded_regular_file(mp, MAX_LOCALE_META_BYTES).map_err(|detail| {
                        I18nError::IoError {
                            path: mp.display().to_string(),
                            detail,
                        }
                    })?;
                parse_locale_meta_native_name(&meta_text)
            } else {
                None
            };

            let Some(loc) =
                Locale::intern_with_metadata(&tag, native_name.as_deref(), register_globally)
            else {
                continue;
            };

            for ftl_path in ftl_paths {
                let src =
                    read_bounded_regular_file(&ftl_path, MAX_FTL_FILE_BYTES).map_err(|detail| {
                        I18nError::IoError {
                            path: ftl_path.display().to_string(),
                            detail,
                        }
                    })?;
                loaded_files.push((loc, src));
            }
            if !loaded_locales.contains(&loc) {
                loaded_locales.push(loc);
            }
        }

        if !loaded_files.is_empty() {
            self.batch(|tx| {
                for (loc, src) in &loaded_files {
                    tx.register_fluent_resource(owner, *loc, src)?;
                }
                Ok::<(), I18nError>(())
            })?;
        }

        Ok(loaded_locales)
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

    /// Lock-free typed lookup (`O(1)` direct Fluent-cached fast path when `!has_overrides`).
    #[inline]
    pub fn msg<K: MessageKey>(&self, key: K) -> LocalizedText {
        let guard = self.snapshot.load();
        guard.msg(key)
    }

    /// Lock-free typed formatted lookup via `fluent_bundle::FluentBundle` with CLDR pluralization.
    #[inline]
    pub fn fmt<K: MessageKey, const N: usize>(&self, msg: FormattedMessage<'_, K, N>) -> String {
        let guard = self.snapshot.load();
        guard.fmt(msg)
    }

    /// Lock-free translation lookup (`active -> ... -> En -> key`).
    #[inline]
    pub fn t(&self, key: &str) -> Cow<'static, str> {
        let guard = self.snapshot.load();
        guard
            .get_cow(key)
            .unwrap_or_else(|| Cow::Owned(key.to_string()))
    }

    /// Lock-free translation lookup for `'static` keys with zero heap allocation on static hit/miss.
    #[inline]
    pub fn t_static(&self, key: &'static str) -> Cow<'static, str> {
        let guard = self.snapshot.load();
        guard.t_static(key)
    }

    /// Lock-free formatted translation lookup interpolating Fluent `{$name}` / plural selectors.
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
    GLOBAL.get_or_init(|| {
        let reg = I18nRegistry::with_global_locale_registration(Locale::En);
        reg.register_bundles(&PluginId::new("pawsh.core"), CORE_BUNDLES);
        Arc::new(reg)
    })
}

/// Global process-wide [`I18nRegistry`] pre-loaded with Core `en` and `zh-CN` Fluent bundles.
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

/// Updates the global UI locale live (`O(1)`, zero table rebuild).
#[inline]
pub fn set_global_locale(locale: Locale) -> u64 {
    global_i18n().set_locale(locale)
}
