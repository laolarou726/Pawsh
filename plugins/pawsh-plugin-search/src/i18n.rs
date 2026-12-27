//! Bilingual `en` + `zh-CN` translation catalogs for `pawsh.search`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.search` (`search.*`).
    pub catalog SearchKey (namespace = "search", catalog = "search") {
        TabLabel => "tab.label",
        BarPlaceholder => "bar.placeholder",
        BarNoResults => "bar.no_results",
        BarSearching => "bar.searching",
        BarRegexError => "bar.regex_error",
        BarClear => "bar.clear",
        BarCaseTooltip => "bar.case_tooltip",
        BarWordTooltip => "bar.word_tooltip",
        BarRegexTooltip => "bar.regex_tooltip",
        BarPrevTooltip => "bar.prev_tooltip",
        BarNextTooltip => "bar.next_tooltip",
        BarCloseTooltip => "bar.close_tooltip",
        SettingsTitle => "settings.title",
        SettingsDefaultsSection => "settings.defaults_section",
        SettingsCaseDefault => "settings.case_default",
        SettingsWordDefault => "settings.word_default",
        SettingsRegexDefault => "settings.regex_default",
        SettingsBehaviorSection => "settings.behavior_section",
        SettingsWrapAround => "settings.wrap_around",
        SettingsAutoJump => "settings.auto_jump",
        SettingsShortcutsSection => "settings.shortcuts_section",
        SettingsShortcutOpen => "settings.shortcut_open",
        SettingsShortcutNext => "settings.shortcut_next",
        SettingsShortcutPrev => "settings.shortcut_prev",
        SettingsShortcutClose => "settings.shortcut_close",
        SettingsReset => "settings.reset",
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.search` (`cmd.*`).
    pub catalog SearchCmdKey (namespace = "cmd", catalog = "cmd") {
        OpenTitle => "search.open.title",
        OpenDesc => "search.open.desc",
        NextTitle => "search.next.title",
        NextDesc => "search.next.desc",
        PrevTitle => "search.prev.title",
        PrevDesc => "search.prev.desc",
        CloseTitle => "search.close.title",
        CloseDesc => "search.close.desc",
    }
}

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(SearchKey::BUNDLES, SearchCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn en_and_zh_cn_have_exact_key_parity() {
        pawsh_core::assert_catalog_valid!(SearchKey);
        pawsh_core::assert_catalog_valid!(SearchCmdKey);

        let reg = pawsh_core::I18nRegistry::new();
        reg.register_bundles(&pawsh_core::PluginId::new("pawsh.search"), BUNDLES);
        let en_snap = reg.snapshot();
        assert_eq!(en_snap.t("search.tab.label"), "Console Search");
        assert_eq!(en_snap.t("cmd.search.open.title"), "Find in Terminal");
        reg.set_locale(Locale::ZhCn);
        let zh_snap = reg.snapshot();
        assert_eq!(zh_snap.t("search.tab.label"), "控制台搜索");
        assert_eq!(zh_snap.t("cmd.search.open.title"), "在终端中查找");
    }
}
