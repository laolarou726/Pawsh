//! Bilingual `en` + `zh-CN` translation catalogs for `pawsh.minimap`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.minimap` (`minimap.*`).
    pub catalog MinimapKey (namespace = "minimap", catalog = "minimap") {
        TabLabel => "tab.label",
        SettingsTitle => "settings.title",
        SettingsModeSection => "settings.mode_section",
        SettingsModeStandard => "settings.mode_standard",
        SettingsModeMinimap => "settings.mode_minimap",
        SettingsWidth => "settings.width",
        SettingsOpacity => "settings.opacity",
        SettingsReserveSpace => "settings.reserve_space",
        SettingsReserveSpaceDesc => "settings.reserve_space_desc",
        SettingsSearchMarkers => "settings.search_markers",
        SettingsPromptMarkers => "settings.prompt_markers",
        SettingsDecrease => "settings.decrease",
        SettingsIncrease => "settings.increase",
        SettingsReset => "settings.reset",
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.minimap` (`cmd.*`).
    pub catalog MinimapCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "minimap.toggle.title",
        ToggleDesc => "minimap.toggle.desc",
    }
}

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(MinimapKey::BUNDLES, MinimapCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn en_and_zh_cn_have_exact_key_parity() {
        pawsh_core::assert_catalog_valid!(MinimapKey);
        pawsh_core::assert_catalog_valid!(MinimapCmdKey);

        let reg = pawsh_core::I18nRegistry::new();
        reg.register_bundles(&pawsh_core::PluginId::new("pawsh.minimap"), BUNDLES);
        let en_snap = reg.snapshot();
        assert_eq!(en_snap.t("minimap.tab.label"), "Scrollbar & Minimap");
        assert_eq!(
            en_snap.t("cmd.minimap.toggle.title"),
            "Toggle Terminal Scrollbar Minimap"
        );
        reg.set_locale(Locale::ZhCn);
        let zh_snap = reg.snapshot();
        assert_eq!(zh_snap.t("minimap.tab.label"), "滚动条与小地图");
        assert_eq!(
            zh_snap.t("cmd.minimap.toggle.title"),
            "切换终端滚动条小地图"
        );
    }
}
