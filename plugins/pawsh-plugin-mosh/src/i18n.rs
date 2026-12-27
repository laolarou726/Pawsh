//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.mosh`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"mosh"` namespace.
    pub catalog MoshKey (namespace = "mosh", catalog = "mosh") {
        // Predict modes
        PredictAdaptive => "predict.adaptive",
        PredictAlways => "predict.always",
        PredictNever => "predict.never",
        PredictExperimental => "predict.experimental",

        // Roaming states
        RoamingConnected => "roaming.connected",
        RoamingRoaming => "roaming.roaming",
        RoamingReconnecting => "roaming.reconnecting",
        RoamingDisconnected => "roaming.disconnected",
        RoamingUnavailable => "roaming.unavailable",

        // Errors & installation guidance
        ErrorNotInstalled => "error.not_installed",
        ErrorHostRequired => "error.host_required",
        ErrorHostInvalid => "error.host_invalid",
        ErrorSshPortRange => "error.ssh_port_range",
        ErrorUdpRangeInvalid => "error.udp_range_invalid",

        // Modal
        ModalTitle => "modal.title",
        ModalEnvNative => "modal.env_native" (fn modal_env_native(path)),
        ModalEnvWsl => "modal.env_wsl" (fn modal_env_wsl(path)),
        ModalEnvMissing => "modal.env_missing",
        ModalSectionSaved => "modal.section_saved",
        ModalNoSaved => "modal.no_saved",
        ModalSectionEditorNew => "modal.section_editor_new",
        ModalSectionEditorEdit => "modal.section_editor_edit",
        ModalFieldName => "modal.field_name",
        ModalPlaceholderName => "modal.placeholder_name",
        ModalFieldHost => "modal.field_host",
        ModalPlaceholderHost => "modal.placeholder_host",
        ModalFieldUsername => "modal.field_username",
        ModalPlaceholderUsername => "modal.placeholder_username",
        ModalFieldSshPort => "modal.field_ssh_port",
        ModalFieldUdpRange => "modal.field_udp_range",
        ModalFieldServerPath => "modal.field_server_path",
        ModalPlaceholderServerPath => "modal.placeholder_server_path",
        ModalFieldPredict => "modal.field_predict",
        ModalFieldIdentity => "modal.field_identity",
        ModalPlaceholderIdentity => "modal.placeholder_identity",
        ModalFieldProxyJump => "modal.field_proxy_jump",
        ModalPlaceholderProxyJump => "modal.placeholder_proxy_jump",
        ModalFieldUseWsl => "modal.field_use_wsl",
        ModalFieldWslDistro => "modal.field_wsl_distro",
        ModalPlaceholderWslDistro => "modal.placeholder_wsl_distro",
        ModalBtnConnect => "modal.btn_connect",
        ModalBtnSaveConnect => "modal.btn_save_connect",
        ModalBtnSave => "modal.btn_save",
        ModalBtnNew => "modal.btn_new",
        ModalBtnCancel => "modal.btn_cancel",
        ModalTooltipEdit => "modal.tooltip_edit",
        ModalTooltipDelete => "modal.tooltip_delete",
        ModalTooltipFavorite => "modal.tooltip_favorite",
        ModalTooltipClose => "modal.tooltip_close",
        ModalFooterHint => "modal.footer_hint",

        // Status bar
        StatusBadgeRtt => "status.badge_rtt" (fn status_badge_rtt(state, rtt)),
        StatusBadgeNoRtt => "status.badge_no_rtt" (fn status_badge_no_rtt(state)),
        StatusPending => "status.pending" (fn status_pending(count)),

        // Settings tab
        SettingsTabLabel => "settings.tab_label",
        SettingsSecEnvironment => "settings.sec_environment",
        SettingsSecDefaults => "settings.sec_defaults",
        SettingsBadgeNative => "settings.badge_native",
        SettingsBadgeWsl => "settings.badge_wsl",
        SettingsBadgeMissing => "settings.badge_missing",
        SettingsRefreshEnv => "settings.refresh_env",
        SettingsOpenConnect => "settings.open_connect",
        SettingsDefaultPredictTitle => "settings.default_predict_title",
        SettingsWslFallbackTitle => "settings.wsl_fallback_title",
        SettingsWslFallbackDesc => "settings.wsl_fallback_desc",
        SettingsAdaptiveMsTitle => "settings.adaptive_ms_title",
        SettingsAdaptiveMsDesc => "settings.adaptive_ms_desc",
        SettingsUnderlineMsTitle => "settings.underline_ms_title",
        SettingsUnderlineMsDesc => "settings.underline_ms_desc",
        SettingsSavedCount => "settings.saved_count" (fn settings_saved_count(count)),
        SidebarSectionTitle => "sidebar.section_title",
        SidebarShortName => "sidebar.short_name",
        MenuNewMosh => "menu.new_mosh",
        MenuNewMoshDesc => "menu.new_mosh_desc",
    }
}

pawsh_core::define_catalog! {
    /// Compile-time checked command palette translation keys contributed by `pawsh.mosh`.
    pub catalog MoshCmdKey (namespace = "cmd", catalog = "cmd") {
        CategoryMosh => "category.mosh",
        ConnectTitle => "pawsh.mosh.connect.title",
        ConnectDesc => "pawsh.mosh.connect.desc",
        SettingsTitle => "pawsh.mosh.settings.title",
        SettingsDesc => "pawsh.mosh.settings.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = MoshKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = MoshKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = MoshCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = MoshCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(MoshKey::BUNDLES, MoshCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn mosh_catalogs_are_valid_and_support_cldr_plurals() {
        pawsh_core::assert_catalog_valid!(MoshKey);
        pawsh_core::assert_catalog_valid!(MoshCmdKey);

        assert_eq!(
            MoshKey::settings_saved_count(0usize).format_static(Locale::En),
            "0 saved Mosh profiles"
        );
        assert_eq!(
            MoshKey::settings_saved_count(1usize).format_static(Locale::En),
            "1 saved Mosh profile"
        );
        assert_eq!(
            MoshKey::settings_saved_count(3usize).format_static(Locale::En),
            "3 saved Mosh profiles"
        );
        assert_eq!(
            MoshKey::settings_saved_count(2usize).format_static(Locale::ZhCn),
            "已保存 2 个 Mosh 主机配置"
        );
    }
}
