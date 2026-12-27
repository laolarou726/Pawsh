//! Zero-allocation GPUI 0.3 bridge for `pawsh-core` i18n primitives.
//!
//! Converts static [`LocalizedText::Static`] hits directly via [`SharedString::new_static`]
//! (0 heap allocations, 0 byte copies, 0 atomic refcounts) and dynamic [`LocalizedText::Shared`]
//! entries via [`SharedString::from`] (0 heap allocations, 1 `Arc<str>` refcount increment).

use crate::extension::WorkspaceRenderView;
use gpui_kit::SharedString;
use pawsh_core::{FormatArg, FormattedMessage, I18nSnapshot, LocalizedText, MessageKey};
use pawsh_plugin_api::{SettingsTabDescriptor, TitlebarButtonDescriptor};

/// Zero-copy conversion from [`LocalizedText`] (or `&'static str`) into GPUI [`SharedString`].
pub trait LocalizedTextExt {
    /// Converts into a GPUI [`SharedString`] with zero heap allocation.
    fn into_shared(self) -> SharedString;
}

impl LocalizedTextExt for LocalizedText {
    #[inline]
    fn into_shared(self) -> SharedString {
        match self {
            Self::Static(s) => SharedString::new_static(s),
            Self::Shared(arc) => SharedString::from(arc),
        }
    }
}

impl LocalizedTextExt for &'static str {
    #[inline]
    fn into_shared(self) -> SharedString {
        SharedString::new_static(self)
    }
}

/// Ergonomic GPUI [`SharedString`] translation helpers implemented on [`I18nSnapshot`] and
/// [`WorkspaceRenderView`].
///
/// Note for direct `&I18nSnapshot` callers: [`I18nSnapshot`] also exposes inherent `msg`
/// (`-> LocalizedText`) and `fmt` (`-> String`) in `pawsh-core`; when calling on `&I18nSnapshot`,
/// use [`I18nUiExt::msg_shared`] / [`I18nUiExt::fmt_shared`], `i18n.msg(key).into_shared()`,
/// or `I18nUiExt::msg(i18n, key)`. On [`WorkspaceRenderView`], `view.msg(key)` and `view.fmt(msg)`
/// return [`SharedString`] directly.
pub trait I18nUiExt {
    /// Resolves a compile-time typed [`MessageKey`] into a zero-alloc [`SharedString`].
    fn msg<K: MessageKey>(&self, key: K) -> SharedString;

    /// Formats a compile-time typed [`FormattedMessage`] into a [`SharedString`].
    fn fmt<K: MessageKey, const N: usize>(&self, msg: FormattedMessage<'_, K, N>) -> SharedString;

    /// Resolves a `'static` string key into a zero-alloc [`SharedString`] (`new_static` on static hits).
    fn tr(&self, key: &'static str) -> SharedString;

    /// Resolves a dynamic `&str` key into a [`SharedString`] (`new_static` on static hits).
    fn tr_dyn(&self, key: &str) -> SharedString;

    /// Resolves a composite key concatenated from `parts` on the stack (0 `format!()` allocation).
    fn tr_parts(&self, parts: &[&str]) -> SharedString;

    /// Resolves a key and interpolates `{name}` / CLDR plural placeholders using `&[(&str, &str)]`.
    fn tr_args(&self, key: &str, args: &[(&str, &str)]) -> SharedString;

    /// Resolves a key and formats `{name}` / CLDR plural placeholders using typed [`FormatArg`]s.
    fn tr_format(&self, key: &str, args: &[(&str, FormatArg<'_>)]) -> SharedString;

    /// Non-shadowed alias for [`Self::msg`] when invoked directly on `&I18nSnapshot`.
    #[inline]
    fn msg_shared<K: MessageKey>(&self, key: K) -> SharedString {
        self.msg(key)
    }

    /// Non-shadowed alias for [`Self::fmt`] when invoked directly on `&I18nSnapshot`.
    #[inline]
    fn fmt_shared<K: MessageKey, const N: usize>(
        &self,
        msg: FormattedMessage<'_, K, N>,
    ) -> SharedString {
        self.fmt(msg)
    }

    /// Resolves a [`SettingsTabDescriptor`]'s label without wasting HashMap lookups on already
    /// pre-translated literal labels (only queries the registry when `tab.label` looks like a
    /// dot-separated i18n key without whitespace).
    fn resolve_settings_tab_label(&self, tab: &SettingsTabDescriptor) -> SharedString;

    /// Resolves a [`TitlebarButtonDescriptor`]'s label without wasting HashMap lookups on
    /// already pre-translated literal labels.
    fn resolve_titlebar_button_label(&self, button: &TitlebarButtonDescriptor) -> SharedString;
}

impl I18nUiExt for I18nSnapshot {
    #[inline]
    fn msg<K: MessageKey>(&self, key: K) -> SharedString {
        Self::msg(self, key).into_shared()
    }

    #[inline]
    fn fmt<K: MessageKey, const N: usize>(&self, msg: FormattedMessage<'_, K, N>) -> SharedString {
        SharedString::from(Self::fmt(self, msg))
    }

    #[inline]
    fn tr(&self, key: &'static str) -> SharedString {
        self.resolve_static(key).into_shared()
    }

    #[inline]
    fn tr_dyn(&self, key: &str) -> SharedString {
        self.get(key)
            .map_or_else(|| SharedString::new(key), LocalizedTextExt::into_shared)
    }

    #[inline]
    fn tr_parts(&self, parts: &[&str]) -> SharedString {
        self.get_parts(parts).map_or_else(
            || {
                let total: usize = parts.iter().map(|p| p.len()).sum();
                let mut fallback = String::with_capacity(total);
                for part in parts {
                    fallback.push_str(part);
                }
                SharedString::from(fallback)
            },
            LocalizedTextExt::into_shared,
        )
    }

    #[inline]
    fn tr_args(&self, key: &str, args: &[(&str, &str)]) -> SharedString {
        SharedString::from(self.t_args(key, args))
    }

    #[inline]
    fn tr_format(&self, key: &str, args: &[(&str, FormatArg<'_>)]) -> SharedString {
        SharedString::from(self.t_format(key, args))
    }

    #[inline]
    fn resolve_settings_tab_label(&self, tab: &SettingsTabDescriptor) -> SharedString {
        let raw = tab.label.as_str();
        if looks_like_i18n_key(raw) {
            self.tr_dyn(raw)
        } else {
            SharedString::new(raw)
        }
    }

    #[inline]
    fn resolve_titlebar_button_label(&self, button: &TitlebarButtonDescriptor) -> SharedString {
        let raw = button.label.as_str();
        if looks_like_i18n_key(raw) {
            self.tr_dyn(raw)
        } else {
            SharedString::new(raw)
        }
    }
}

impl I18nUiExt for WorkspaceRenderView<'_> {
    #[inline]
    fn msg<K: MessageKey>(&self, key: K) -> SharedString {
        I18nUiExt::msg(self.i18n.as_ref(), key)
    }

    #[inline]
    fn fmt<K: MessageKey, const N: usize>(&self, msg: FormattedMessage<'_, K, N>) -> SharedString {
        I18nUiExt::fmt(self.i18n.as_ref(), msg)
    }

    #[inline]
    fn tr(&self, key: &'static str) -> SharedString {
        self.i18n.tr(key)
    }

    #[inline]
    fn tr_dyn(&self, key: &str) -> SharedString {
        self.i18n.tr_dyn(key)
    }

    #[inline]
    fn tr_parts(&self, parts: &[&str]) -> SharedString {
        self.i18n.tr_parts(parts)
    }

    #[inline]
    fn tr_args(&self, key: &str, args: &[(&str, &str)]) -> SharedString {
        self.i18n.tr_args(key, args)
    }

    #[inline]
    fn tr_format(&self, key: &str, args: &[(&str, FormatArg<'_>)]) -> SharedString {
        self.i18n.tr_format(key, args)
    }

    #[inline]
    fn resolve_settings_tab_label(&self, tab: &SettingsTabDescriptor) -> SharedString {
        self.i18n.resolve_settings_tab_label(tab)
    }

    #[inline]
    fn resolve_titlebar_button_label(&self, button: &TitlebarButtonDescriptor) -> SharedString {
        self.i18n.resolve_titlebar_button_label(button)
    }
}

/// Returns `true` when `raw` looks like a namespaced dot-separated i18n key (`"ai.tab.label"`),
/// avoiding guaranteed HashMap misses on already-translated literal labels (`"SSH"`, `"配置云同步"`).
#[inline]
#[must_use]
pub fn looks_like_i18n_key(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    !bytes.is_empty()
        && bytes.contains(&b'.')
        && bytes[0] != b'.'
        && bytes[bytes.len() - 1] != b'.'
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{CoreKey, I18nRegistry, Locale, PluginId};
    use std::sync::Arc;

    #[test]
    fn localized_text_converts_zero_copy_to_shared_string() {
        let static_val = LocalizedText::Static("Preferences");
        let shared = static_val.into_shared();
        assert_eq!(shared.as_str(), "Preferences");

        let dyn_val = LocalizedText::Shared(Arc::from("Dynamic Label"));
        let dyn_shared = dyn_val.into_shared();
        assert_eq!(dyn_shared.as_str(), "Dynamic Label");
    }

    #[test]
    fn i18n_ui_ext_resolves_typed_static_parts_and_settings_tabs() {
        let reg = I18nRegistry::with_core_bundles(Locale::ZhCn);
        let snap = reg.snapshot();

        assert_eq!(snap.msg_shared(CoreKey::Preferences).as_str(), "偏好设置");
        assert_eq!(
            snap.fmt_shared(CoreKey::status_reconnecting(2usize))
                .as_str(),
            "正在重连 (#2)…"
        );
        assert_eq!(snap.tr("core.common.delete").as_str(), "删除");
        assert_eq!(snap.tr_dyn("core.action.save").as_str(), "保存");
        assert_eq!(
            snap.tr_parts(&["core.", "status.", "connected"]).as_str(),
            "已连接"
        );
        assert_eq!(snap.tr_parts(&["missing.", "key"]).as_str(), "missing.key");

        let key_tab = SettingsTabDescriptor {
            id: "terminal".to_string(),
            owner: PluginId::from("pawsh.core"),
            label: "core.tab.terminal".to_string(),
            icon_path: None,
            priority: 10,
        };
        let literal_tab = SettingsTabDescriptor {
            id: "ssh".to_string(),
            owner: PluginId::from("pawsh.ssh"),
            label: "SSH".to_string(),
            icon_path: None,
            priority: 20,
        };
        assert_eq!(snap.resolve_settings_tab_label(&key_tab).as_str(), "终端");
        assert_eq!(
            snap.resolve_settings_tab_label(&literal_tab).as_str(),
            "SSH"
        );
    }
}
