//! Bilingual `en` + `zh-CN` translation catalogs for `pawsh.minimap`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.minimap` (`minimap.*`).
    pub catalog MinimapKey (namespace = "minimap") {
        TabLabel => "tab.label" {
            en: "Scrollbar & Minimap",
            zh_cn: "滚动条与小地图",
        },
        SettingsTitle => "settings.title" {
            en: "Terminal Scrollbar & Minimap",
            zh_cn: "终端滚动条与小地图",
        },
        SettingsModeSection => "settings.mode_section" {
            en: "Scrollbar Style",
            zh_cn: "滚动条模式",
        },
        SettingsModeStandard => "settings.mode_standard" {
            en: "Standard",
            zh_cn: "标准滚动条",
        },
        SettingsModeMinimap => "settings.mode_minimap" {
            en: "Minimap",
            zh_cn: "小地图模式",
        },
        SettingsWidth => "settings.width" {
            en: "Minimap Width",
            zh_cn: "小地图宽度",
        },
        SettingsOpacity => "settings.opacity" {
            en: "Opacity",
            zh_cn: "不透明度",
        },
        SettingsReserveSpace => "settings.reserve_space" {
            en: "Reserve Right-Edge Space",
            zh_cn: "预留右侧空间",
        },
        SettingsReserveSpaceDesc => "settings.reserve_space_desc" {
            en: "Keep text clear of the minimap",
            zh_cn: "让文本避开小地图区域",
        },
        SettingsSearchMarkers => "settings.search_markers" {
            en: "Show Search Match Markers",
            zh_cn: "显示搜索匹配标记",
        },
        SettingsPromptMarkers => "settings.prompt_markers" {
            en: "Show Prompt Mark Ticks",
            zh_cn: "显示提示符标记刻度",
        },
        SettingsDecrease => "settings.decrease" {
            en: "Decrease width",
            zh_cn: "减小宽度",
        },
        SettingsIncrease => "settings.increase" {
            en: "Increase width",
            zh_cn: "增大宽度",
        },
        SettingsReset => "settings.reset" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.minimap` (`cmd.*`).
    pub catalog MinimapCmdKey (namespace = "cmd") {
        ToggleTitle => "minimap.toggle.title" {
            en: "Toggle Terminal Scrollbar Minimap",
            zh_cn: "切换终端滚动条小地图",
        },
        ToggleDesc => "minimap.toggle.desc" {
            en: "Switch between Standard and Minimap scrollbar",
            zh_cn: "在标准滚动条与小地图之间切换",
        },
    }
}

pub const BUNDLES: &[TranslationBundle] = &[
    MinimapKey::BUNDLE_EN,
    MinimapKey::BUNDLE_ZH_CN,
    MinimapCmdKey::BUNDLE_EN,
    MinimapCmdKey::BUNDLE_ZH_CN,
];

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
