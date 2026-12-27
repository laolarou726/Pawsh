//! Unified, lock-free Project Fluent (`.ftl`) internationalization (i18n) architecture
//! supporting English (`en`), Simplified Chinese (`zh-CN`), and arbitrary data-driven BCP-47
//! locales across Core, App, OOBE, Accessibility, and all Pawsh plugins.
//!
//! - Compile-time verified Fluent catalogs via [`crate::define_catalog!`] /
//!   [`crate::define_fluent_catalog!`] and [`crate::assert_catalog_valid!`].
//! - Pure-Rust `fluent-bundle` formatting (`use_isolating(false)` + `PLATFORM()`) with full
//!   Unicode CLDR pluralization and dynamic BCP-47 fallback chains (`unic-langid`).
//! - Zero-copy [`LocalizedText`] (`Static(&'static str)` / `Shared(Arc<str>)`) enabling zero-alloc
//!   GPUI `SharedString::new_static` in `pawsh-ui`.
//! - Lock-free `AtomicU16` active locale, `O(1)` zero-rebuild [`I18nRegistry::set_locale`],
//!   batched [`I18nRegistry::batch`] registration, runtime `.ftl` folder discovery, and
//!   multi-window [`I18nScopeId`] safety.

pub mod core_catalog;
pub mod fluent_runtime;
pub mod format;
pub mod locale;
pub mod registry;
pub mod text;

pub use core_catalog::{CORE_BUNDLE_EN, CORE_BUNDLE_ZH_CN, CORE_BUNDLES, CoreKey};
pub use fluent_runtime::{
    ConcurrentFluentBundle, FluentCatalogRuntime, cached_static_fluent_resource,
    current_platform_tag, fluent_id_to_key, format_fluent_message, key_to_fluent_id,
    new_fluent_bundle, parse_fluent_resource, parse_ftl_message_variables,
};
pub use format::{
    format_template, format_template_with_locale, interpolate_template,
    validate_template_placeholders,
};
pub use locale::{
    Locale, MAX_FTL_FILE_BYTES, MAX_FTL_FILES_PER_LOCALE, MAX_LOCALE_META_BYTES, PluralCategory,
};
pub use registry::{
    I18nBatch, I18nError, I18nRegistry, I18nScopeId, I18nSnapshot, current_locale, global_i18n,
    global_i18n_arc, set_global_locale, t, t_args, t_static,
};
pub use text::{
    EMPTY_TRANSLATION_BUNDLE, FormatArg, FormattedMessage, LocalizedText, MessageKey,
    TranslationBundle,
};

pub use crate::{assert_catalog_valid, concat_bundles, define_catalog, define_fluent_catalog};
