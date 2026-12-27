//! Compile-time checked bilingual (`en` + `zh-CN`) translation catalog for Pawsh's
//! External Plugin Runtime, Plugin Browser, Permission Approval Modal, and Declarative UI
//! Drawer (`ext_plugins.*` namespace, `P6.1`).

pawsh_core::define_catalog! {
    /// Typed External Plugins & Plugin Browser translation keys under namespace `"ext_plugins"`.
    pub catalog ExternalPluginKey (namespace = "ext_plugins", catalog = "external_plugins") {
        // Mode & sub-tab labels
        PluginsModeBuiltin => "mode.builtin",
        PluginsModeExternal => "mode.external",
        ExtPluginsSubtabInstalled => "subtab.installed",
        ExtPluginsSubtabBrowse => "subtab.browse",
        ExtPluginsSubtabInstall => "subtab.install",
        ExtPluginsSectionTitle => "section.title",
        ExtPluginsUnavailableTitle => "unavailable.title",
        ExtPluginsUnavailableDesc => "unavailable.desc",
        ExtPluginsEmptyTitle => "empty.title",
        ExtPluginsEmptyDesc => "empty.desc",
        ExtPluginsIndexUrlLabel => "index_url.label",
        ExtPluginsIndexUrlPlaceholder => "index_url.placeholder",
        ExtPluginsRefreshIndex => "refresh_index",
        ExtPluginsRefreshing => "refreshing",
        ExtPluginsInstallSourceLabel => "install_source.label",
        ExtPluginsInstallSourcePlaceholder => "install_source.placeholder",
        ExtPluginsStageReview => "stage_review",
        ExtPluginsStaging => "staging",
        ExtPluginsBrowseEmptyTitle => "browse_empty.title",
        ExtPluginsBrowseEmptyDesc => "browse_empty.desc",
        ExtPluginsInstallBtn => "install_btn",
        ExtPluginsUpdateBtn => "update_btn",
        ExtPluginsUninstallBtn => "uninstall_btn",
        ExtPluginsOpenPanelBtn => "open_panel_btn",
        ExtPluginsPermissionsHeader => "permissions_header",
        ExtPluginsAllowedDomains => "allowed_domains",
        ExtPluginsAllowedPaths => "allowed_paths",
        ExtPluginsSigVerified => "sig.verified",
        ExtPluginsSigSignedUnverified => "sig.signed_unverified",
        ExtPluginsSigUnsigned => "sig.unsigned",
        ExtPluginsSigInvalid => "sig.invalid",
        ExtPluginsRuntimeWasm => "runtime.wasm",
        ExtPluginsRuntimeLua => "runtime.lua",
        ExtPluginsCompatOk => "compat.ok" (fn ext_plugins_compat_ok(api, min_ver)),
        ExtPluginsCompatApiOnly => "compat.api_only" (fn ext_plugins_compat_api_only(api)),
        ExtPluginsCompatBad => "compat.bad",
        ExtPluginsCompatErrApi => "compat.err_api" (fn ext_plugins_compat_err_api(found, expected)),
        ExtPluginsCompatErrMinVer => "compat.err_min_ver" (fn ext_plugins_compat_err_min_ver(min_ver, cur_ver)),
        ExtPluginsCompatErrInvalidSemver => "compat.err_invalid_semver" (fn ext_plugins_compat_err_invalid_semver(err)),
        ExtPluginsStatusInstalled => "status.installed" (fn ext_plugins_status_installed(id)),
        ExtPluginsStatusUninstalled => "status.uninstalled" (fn ext_plugins_status_uninstalled(id)),
        ExtPluginsErrManifestIdMismatch => "err.manifest_id_mismatch" (fn ext_plugins_err_manifest_id_mismatch(found, expected)),
        ExtPluginsErrCommandFailed => "err.command_failed" (fn ext_plugins_err_command_failed(cmd, err)),
        ExtPluginsErrPanelRefreshFailed => "err.panel_refresh_failed" (fn ext_plugins_err_panel_refresh_failed(panel, err)),
        ExtPluginsInstalledBadge => "installed_badge",
        ExtPluginsUpdateAvailableBadge => "update_available_badge",

        // Install & Permission Approval Modal
        ExtPermModalTitleInstall => "perm_modal.title_install",
        ExtPermModalTitleUpdate => "perm_modal.title_update",
        ExtPermModalSubtitle => "perm_modal.subtitle",
        ExtPermModalSha256 => "perm_modal.sha256",
        ExtPermModalSource => "perm_modal.source",
        ExtPermModalRequestedCaps => "perm_modal.requested_caps",
        ExtPermModalNoCaps => "perm_modal.no_caps",
        ExtPermModalUnsignedWarn => "perm_modal.unsigned_warn",
        ExtPermModalInvalidSigWarn => "perm_modal.invalid_sig_warn",
        ExtPermModalIncompatWarn => "perm_modal.incompat_warn",
        ExtPermModalCancel => "perm_modal.cancel",
        ExtPermModalApproveInstall => "perm_modal.approve_install",
        ExtPermModalApproveUpdate => "perm_modal.approve_update",

        // Capability risk & descriptions
        ExtCapRiskLow => "cap.risk.low",
        ExtCapRiskMedium => "cap.risk.medium",
        ExtCapRiskHigh => "cap.risk.high",
        ExtCapTerminalRead => "cap.terminal_read",
        ExtCapTerminalReadDesc => "cap.terminal_read.desc",
        ExtCapTerminalWrite => "cap.terminal_write",
        ExtCapTerminalWriteDesc => "cap.terminal_write.desc",
        ExtCapSessionEvents => "cap.session_events",
        ExtCapSessionEventsDesc => "cap.session_events.desc",
        ExtCapDeclarativeUi => "cap.declarative_ui",
        ExtCapDeclarativeUiDesc => "cap.declarative_ui.desc",
        ExtCapStatusBar => "cap.status_bar",
        ExtCapStatusBarDesc => "cap.status_bar.desc",
        ExtCapCommandPalette => "cap.command_palette",
        ExtCapCommandPaletteDesc => "cap.command_palette.desc",
        ExtCapKeybindings => "cap.keybindings",
        ExtCapKeybindingsDesc => "cap.keybindings.desc",
        ExtCapNetworkIo => "cap.network_io",
        ExtCapNetworkIoDesc => "cap.network_io.desc",
        ExtCapFilesystemRead => "cap.filesystem_read",
        ExtCapFilesystemReadDesc => "cap.filesystem_read.desc",
        ExtCapHighlightRules => "cap.highlight_rules",
        ExtCapHighlightRulesDesc => "cap.highlight_rules.desc",
        ExtCapQuickConnect => "cap.quick_connect",
        ExtCapQuickConnectDesc => "cap.quick_connect.desc",
        ExtCapSettings => "cap.settings",
        ExtCapSettingsDesc => "cap.settings.desc",
        ExtCapToast => "cap.toast",
        ExtCapToastDesc => "cap.toast.desc",
        ExtDrawerTitleFallback => "drawer.title_fallback",
        ExtDrawerSubmit => "drawer.submit",
        ExtDrawerClose => "drawer.close",
        ExtDrawerEmptyList => "drawer.empty_list",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn external_plugin_catalog_is_valid_in_both_locales() {
        pawsh_core::assert_catalog_valid!(ExternalPluginKey);
        assert_eq!(
            ExternalPluginKey::ExtPluginsSigVerified.resolve(Locale::En),
            "Verified Signature"
        );
        assert_eq!(
            ExternalPluginKey::ExtPluginsSigVerified.resolve(Locale::ZhCn),
            "已验证签名"
        );
        assert_eq!(
            ExternalPluginKey::ext_plugins_compat_ok(2u32, "1.10.0").format_static(Locale::En),
            "API v2 · Pawsh >= 1.10.0"
        );
    }
}
