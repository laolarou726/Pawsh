//! Unified, lock-free internationalization (i18n) architecture supporting English (`en`) and
//! Simplified Chinese (`zh-CN`) across Core, App, OOBE, Accessibility, and all Pawsh plugins.
//!
//! - Compile-time typed catalogs via [`crate::define_catalog!`] and [`crate::assert_catalog_valid!`].
//! - Zero-copy [`LocalizedText`] (`Static(&'static str)` / `Shared(Arc<str>)`) enabling zero-alloc
//!   GPUI `SharedString::new_static` in `pawsh-ui`.
//! - Lock-free `AtomicU8` active locale, `O(1)` zero-rebuild [`I18nRegistry::set_locale`],
//!   batched [`I18nRegistry::batch`] registration, and multi-window [`I18nScopeId`] safety.
//! - Single-pass interpolation with stack-allocated [`FormatArg`] values and ICU/CLDR pluralization.

pub mod core_catalog;
pub mod format;
pub mod locale;
pub mod registry;
pub mod text;

pub use core_catalog::{CORE_BUNDLE_EN, CORE_BUNDLE_ZH_CN, CORE_BUNDLES, CoreKey};
pub use format::{
    format_template, format_template_with_locale, interpolate_template,
    validate_template_placeholders,
};
pub use locale::{Locale, PluralCategory};
pub use registry::{
    I18nBatch, I18nError, I18nRegistry, I18nScopeId, I18nSnapshot, current_locale, global_i18n,
    global_i18n_arc, set_global_locale, t, t_args, t_static,
};
pub use text::{FormatArg, FormattedMessage, LocalizedText, MessageKey, TranslationBundle};

pub use crate::{assert_catalog_valid, define_catalog};
