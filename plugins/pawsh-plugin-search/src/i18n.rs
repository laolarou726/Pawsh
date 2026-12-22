//! Bilingual `en` + `zh-CN` translation catalogs for `pawsh.search`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.search` (`search.*`).
    pub catalog SearchKey (namespace = "search") {
        TabLabel => "tab.label" {
            en: "Console Search",
            zh_cn: "控制台搜索",
        },
        BarPlaceholder => "bar.placeholder" {
            en: "Find in terminal…",
            zh_cn: "在终端中查找…",
        },
        BarNoResults => "bar.no_results" {
            en: "No results",
            zh_cn: "无匹配项",
        },
        BarSearching => "bar.searching" {
            en: "Searching…",
            zh_cn: "搜索中…",
        },
        BarRegexError => "bar.regex_error" {
            en: "Invalid regex",
            zh_cn: "正则表达式无效",
        },
        BarClear => "bar.clear" {
            en: "Clear query",
            zh_cn: "清空搜索词",
        },
        BarCaseTooltip => "bar.case_tooltip" {
            en: "Match Case (Alt+C)",
            zh_cn: "区分大小写 (Alt+C)",
        },
        BarWordTooltip => "bar.word_tooltip" {
            en: "Match Whole Word (Alt+W)",
            zh_cn: "全字匹配 (Alt+W)",
        },
        BarRegexTooltip => "bar.regex_tooltip" {
            en: "Use Regular Expression (Alt+R)",
            zh_cn: "使用正则表达式 (Alt+R)",
        },
        BarPrevTooltip => "bar.prev_tooltip" {
            en: "Previous Match (Shift+Enter / Shift+F3)",
            zh_cn: "上一个匹配项 (Shift+Enter / Shift+F3)",
        },
        BarNextTooltip => "bar.next_tooltip" {
            en: "Next Match (Enter / F3)",
            zh_cn: "下一个匹配项 (Enter / F3)",
        },
        BarCloseTooltip => "bar.close_tooltip" {
            en: "Close Search (Esc)",
            zh_cn: "关闭搜索栏 (Esc)",
        },
        SettingsTitle => "settings.title" {
            en: "Console Search",
            zh_cn: "控制台搜索",
        },
        SettingsDefaultsSection => "settings.defaults_section" {
            en: "Default Search Options",
            zh_cn: "默认搜索选项",
        },
        SettingsCaseDefault => "settings.case_default" {
            en: "Match case by default",
            zh_cn: "默认区分大小写",
        },
        SettingsWordDefault => "settings.word_default" {
            en: "Match whole word by default",
            zh_cn: "默认全字匹配",
        },
        SettingsRegexDefault => "settings.regex_default" {
            en: "Regular expression by default",
            zh_cn: "默认使用正则表达式",
        },
        SettingsBehaviorSection => "settings.behavior_section" {
            en: "Navigation & Behavior",
            zh_cn: "导航与交互",
        },
        SettingsWrapAround => "settings.wrap_around" {
            en: "Wrap around search",
            zh_cn: "循环跳转匹配项",
        },
        SettingsAutoJump => "settings.auto_jump" {
            en: "Jump to nearest match while typing",
            zh_cn: "输入时自动定位到最近匹配项",
        },
        SettingsShortcutsSection => "settings.shortcuts_section" {
            en: "Keyboard Shortcuts",
            zh_cn: "快捷键",
        },
        SettingsShortcutOpen => "settings.shortcut_open" {
            en: "Open / focus search bar",
            zh_cn: "打开 / 聚焦搜索栏",
        },
        SettingsShortcutNext => "settings.shortcut_next" {
            en: "Next match",
            zh_cn: "下一个匹配项",
        },
        SettingsShortcutPrev => "settings.shortcut_prev" {
            en: "Previous match",
            zh_cn: "上一个匹配项",
        },
        SettingsShortcutClose => "settings.shortcut_close" {
            en: "Close search bar",
            zh_cn: "关闭搜索栏",
        },
        SettingsReset => "settings.reset" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.search` (`cmd.*`).
    pub catalog SearchCmdKey (namespace = "cmd") {
        OpenTitle => "search.open.title" {
            en: "Find in Terminal",
            zh_cn: "在终端中查找",
        },
        OpenDesc => "search.open.desc" {
            en: "Open or focus the search bar",
            zh_cn: "打开或聚焦搜索栏",
        },
        NextTitle => "search.next.title" {
            en: "Find Next Match",
            zh_cn: "查找下一个匹配项",
        },
        NextDesc => "search.next.desc" {
            en: "Jump to the next console search match",
            zh_cn: "跳转到控制台搜索的下一个匹配项",
        },
        PrevTitle => "search.prev.title" {
            en: "Find Previous Match",
            zh_cn: "查找上一个匹配项",
        },
        PrevDesc => "search.prev.desc" {
            en: "Jump to the previous console search match",
            zh_cn: "跳转到控制台搜索的上一个匹配项",
        },
        CloseTitle => "search.close.title" {
            en: "Close Console Search",
            zh_cn: "关闭控制台搜索",
        },
        CloseDesc => "search.close.desc" {
            en: "Close the search bar",
            zh_cn: "关闭搜索栏",
        },
    }
}

pub const BUNDLES: &[TranslationBundle] = &[
    SearchKey::BUNDLE_EN,
    SearchKey::BUNDLE_ZH_CN,
    SearchCmdKey::BUNDLE_EN,
    SearchCmdKey::BUNDLE_ZH_CN,
];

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
