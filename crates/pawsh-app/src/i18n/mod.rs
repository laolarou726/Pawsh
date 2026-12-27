//! Modular, compile-time checked English (`en`) and Simplified Chinese (`zh-CN`) translation
//! catalogs for `pawsh-app`, registered once in a single atomic batch into
//! [`pawsh_core::global_i18n`].
//!
//! Domain split:
//! - [`settings::AppSettingsKey`] (`core.*`): Core Preferences tabs (`Terminal`, `Keybindings`,
//!   `Workspace & Window`, `Plugins`, `About & Updates`) and settings tooltips.
//! - [`workbench::WorkbenchKey`] (`core.*`): Workbench chrome, titlebar tooltips, context menus,
//!   close confirmation, command guard modal, hot-reload/export toasts, and terminal pane modes.
//! - [`commands::AppCmdKey`] (`cmd.*`): Core Command Palette commands and category labels.
//! - [`plugins_meta`]: Single source of truth for all 32 built-in & runtime plugin names and
//!   descriptions shared by Core Preferences and OOBE.

pub mod commands;
pub mod desktop;
pub mod external_plugins;
pub mod plugins_meta;
pub mod settings;
pub mod workbench;

pub use commands::AppCmdKey;
pub use desktop::DesktopKey;
pub use external_plugins::ExternalPluginKey;
pub use plugins_meta::{
    BUILTIN_PLUGINS_META, PLUGINS_META_CORE_BUNDLES, PLUGINS_META_CORE_EN, PLUGINS_META_CORE_ZH_CN,
    PLUGINS_META_OOBE_BUNDLES, PLUGINS_META_OOBE_EN, PLUGINS_META_OOBE_ZH_CN,
    PluginDisplayCategory, PluginMetaEntry, classify_plugin_category, localized_plugin_desc,
    localized_plugin_name, plugin_meta,
};
pub use settings::AppSettingsKey;
pub use workbench::WorkbenchKey;

use pawsh_core::{Locale, PluginId, TranslationBundle, global_i18n, set_global_locale};
use std::sync::Once;

/// Synthetic owner ID under which `pawsh-app`'s Core UI bundles are registered.
pub const APP_I18N_OWNER: &str = "pawsh.app";

/// Backward-compatible alias for [`AppSettingsKey::BUNDLE_EN`].
pub const APP_CORE_EN: TranslationBundle = AppSettingsKey::BUNDLE_EN;

/// Backward-compatible alias for [`AppSettingsKey::BUNDLE_ZH_CN`].
pub const APP_CORE_ZH_CN: TranslationBundle = AppSettingsKey::BUNDLE_ZH_CN;

/// Backward-compatible alias for [`AppCmdKey::BUNDLE_EN`].
pub const APP_CMD_EN: TranslationBundle = AppCmdKey::BUNDLE_EN;

/// Backward-compatible alias for [`AppCmdKey::BUNDLE_ZH_CN`].
pub const APP_CMD_ZH_CN: TranslationBundle = AppCmdKey::BUNDLE_ZH_CN;

/// All `pawsh-app` static translation bundles (Settings, Workbench/Pane, Commands, and Built-in
/// Plugin Metadata in both `en` and `zh-CN`).
pub const APP_BUNDLES: &[TranslationBundle] = &[
    AppSettingsKey::BUNDLE_EN,
    AppSettingsKey::BUNDLE_ZH_CN,
    WorkbenchKey::BUNDLE_EN,
    WorkbenchKey::BUNDLE_ZH_CN,
    AppCmdKey::BUNDLE_EN,
    AppCmdKey::BUNDLE_ZH_CN,
    DesktopKey::BUNDLE_EN,
    DesktopKey::BUNDLE_ZH_CN,
    ExternalPluginKey::BUNDLE_EN,
    ExternalPluginKey::BUNDLE_ZH_CN,
    PLUGINS_META_CORE_EN,
    PLUGINS_META_CORE_ZH_CN,
];

static REGISTER_ONCE: Once = Once::new();

/// Idempotently registers all `pawsh-app` static translation bundles (Settings, Workbench,
/// Commands, Built-in Plugin Metadata, OOBE, and Accessibility) into [`global_i18n`] in a
/// single atomic batch transaction (one snapshot rebuild total).
pub fn ensure_app_i18n_registered() {
    REGISTER_ONCE.call_once(|| {
        global_i18n().batch(|tx| {
            tx.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES)
                .register_bundles(
                    &PluginId::new(crate::oobe::i18n::OOBE_I18N_OWNER),
                    crate::oobe::i18n::OOBE_BUNDLES,
                )
                .register_bundles(
                    &PluginId::new(crate::workbench::a11y::A11Y_I18N_OWNER),
                    pawsh_ui::A11Y_BUNDLES,
                );
        });
    });
}

/// Ensures all `pawsh-app` EN/ZH-CN translation bundles (including OOBE and A11y) are registered
/// in [`global_i18n`] and applies `configured` locale (or [`Locale::detect_system`] when `None`)
/// in a single atomic batch rebuild on first call.
pub fn init_app_i18n(configured: Option<Locale>) -> Locale {
    let resolved = configured.unwrap_or_else(Locale::detect_system);
    let mut initialized_in_batch = false;
    REGISTER_ONCE.call_once(|| {
        initialized_in_batch = true;
        global_i18n().batch(|tx| {
            tx.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES)
                .register_bundles(
                    &PluginId::new(crate::oobe::i18n::OOBE_I18N_OWNER),
                    crate::oobe::i18n::OOBE_BUNDLES,
                )
                .register_bundles(
                    &PluginId::new(crate::workbench::a11y::A11Y_I18N_OWNER),
                    pawsh_ui::A11Y_BUNDLES,
                )
                .set_locale(resolved);
        });
    });
    if !initialized_in_batch {
        set_global_locale(resolved);
    }
    resolved
}

/// Atomically sets the global locale and returns an immutable [`pawsh_core::I18nSnapshot`]
/// serialized across parallel unit tests so concurrent tests cannot clobber each other's locale.
#[cfg(test)]
pub(crate) fn test_snapshot_for_locale(locale: Locale) -> std::sync::Arc<pawsh_core::I18nSnapshot> {
    static TEST_LOCALE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = TEST_LOCALE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    init_app_i18n(Some(locale));
    global_i18n().snapshot()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{CORE_BUNDLES, I18nRegistry};
    use std::collections::BTreeSet;

    #[test]
    fn app_i18n_has_exact_en_zh_parity_and_zero_duplicate_keys_across_all_core_bundles() {
        for locale in Locale::ALL {
            let mut seen = BTreeSet::new();
            for bundle in CORE_BUNDLES.iter().chain(APP_BUNDLES.iter()) {
                if bundle.locale != locale {
                    continue;
                }
                for &(subkey, value) in bundle.entries {
                    let full = format!("{}.{subkey}", bundle.namespace);
                    assert!(
                        seen.insert(full.clone()),
                        "duplicate i18n key `{full}` in {locale:?}"
                    );
                    assert!(!subkey.trim().is_empty(), "empty key in `{full}`");
                    assert!(!value.trim().is_empty(), "empty value for `{full}`");
                }
            }
        }

        let collect_keys = |locale: Locale| -> BTreeSet<String> {
            APP_BUNDLES
                .iter()
                .filter(|b| b.locale == locale)
                .flat_map(|b| {
                    b.entries
                        .iter()
                        .map(move |(k, _)| format!("{}.{k}", b.namespace))
                })
                .collect()
        };
        assert_eq!(
            collect_keys(Locale::En),
            collect_keys(Locale::ZhCn),
            "EN / zh-CN key mismatch across APP_BUNDLES"
        );
    }

    #[test]
    fn app_bundles_resolve_cleanly_in_both_locales() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);
        assert_eq!(reg.t("core.language.section"), "INTERFACE LANGUAGE");
        assert_eq!(reg.t("cmd.core.new_window.title"), "New Window");
        assert_eq!(reg.t("cmd.category.terminal"), "Terminal");
        assert_eq!(
            reg.t("core.pane.paste_guard.title"),
            "Confirm Multi-Line Paste"
        );
        assert_eq!(reg.t("core.plugins.meta.pawsh.ssh.name"), "SSH Client");

        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.t("core.language.section"), "界面语言");
        assert_eq!(reg.t("cmd.core.new_window.title"), "新建窗口");
        assert_eq!(reg.t("cmd.category.terminal"), "终端");
        assert_eq!(reg.t("core.pane.paste_guard.title"), "确认多行粘贴");
        assert_eq!(reg.t("core.plugins.meta.pawsh.ssh.name"), "SSH 客户端");
    }
}
