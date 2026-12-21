//! Bilingual `en` + `zh-CN` translation bundles for `pawsh.search`.

use pawsh_core::{Locale, TranslationBundle};

const EN: &[(&str, &str)] = &[
    ("search.tab.label", "Console Search"),
    ("search.bar.placeholder", "Find in terminal…"),
    ("search.bar.no_results", "No results"),
    ("search.bar.searching", "Searching…"),
    ("search.bar.regex_error", "Invalid regex"),
    ("search.bar.clear", "Clear query"),
    ("search.bar.case_tooltip", "Match Case (Alt+C)"),
    ("search.bar.word_tooltip", "Match Whole Word (Alt+W)"),
    ("search.bar.regex_tooltip", "Use Regular Expression (Alt+R)"),
    (
        "search.bar.prev_tooltip",
        "Previous Match (Shift+Enter / Shift+F3)",
    ),
    ("search.bar.next_tooltip", "Next Match (Enter / F3)"),
    ("search.bar.close_tooltip", "Close Search (Esc)"),
    ("search.settings.title", "Console Search"),
    (
        "search.settings.subtitle",
        "High-performance SIMD scrollback search with viewport highlights and zero overhead when closed.",
    ),
    ("search.settings.defaults_section", "Default Search Options"),
    ("search.settings.case_default", "Match case by default"),
    (
        "search.settings.case_default_desc",
        "Start new search bars with Case-Sensitive (Aa) enabled.",
    ),
    (
        "search.settings.word_default",
        "Match whole word by default",
    ),
    (
        "search.settings.word_default_desc",
        "Start new search bars with Whole-Word (\\b) boundaries enabled.",
    ),
    (
        "search.settings.regex_default",
        "Regular expression by default",
    ),
    (
        "search.settings.regex_default_desc",
        "Start new search bars with Regex (.*) matching enabled.",
    ),
    ("search.settings.behavior_section", "Navigation & Behavior"),
    ("search.settings.wrap_around", "Wrap around search"),
    (
        "search.settings.wrap_around_desc",
        "Continue from the first match after reaching the end of scrollback.",
    ),
    (
        "search.settings.auto_jump",
        "Jump to nearest match while typing",
    ),
    (
        "search.settings.auto_jump_desc",
        "Automatically scroll the viewport to the nearest match as the query updates.",
    ),
    ("search.settings.shortcuts_section", "Keyboard Shortcuts"),
    ("search.settings.shortcut_open", "Open / focus search bar"),
    ("search.settings.shortcut_next", "Next match"),
    ("search.settings.shortcut_prev", "Previous match"),
    (
        "search.settings.shortcut_close",
        "Close search bar & free cache",
    ),
    ("search.settings.reset", "Reset Defaults"),
];

const ZH_CN: &[(&str, &str)] = &[
    ("search.tab.label", "控制台搜索"),
    ("search.bar.placeholder", "在终端中查找…"),
    ("search.bar.no_results", "无匹配项"),
    ("search.bar.searching", "搜索中…"),
    ("search.bar.regex_error", "正则表达式无效"),
    ("search.bar.clear", "清空搜索词"),
    ("search.bar.case_tooltip", "区分大小写 (Alt+C)"),
    ("search.bar.word_tooltip", "全字匹配 (Alt+W)"),
    ("search.bar.regex_tooltip", "使用正则表达式 (Alt+R)"),
    (
        "search.bar.prev_tooltip",
        "上一个匹配项 (Shift+Enter / Shift+F3)",
    ),
    ("search.bar.next_tooltip", "下一个匹配项 (Enter / F3)"),
    ("search.bar.close_tooltip", "关闭搜索栏 (Esc)"),
    ("search.settings.title", "控制台搜索"),
    (
        "search.settings.subtitle",
        "基于 SIMD 的高性能滚屏历史搜索，支持视口高亮，关闭时零内存与 CPU 开销。",
    ),
    ("search.settings.defaults_section", "默认搜索选项"),
    ("search.settings.case_default", "默认区分大小写"),
    (
        "search.settings.case_default_desc",
        "新打开搜索栏时默认启用区分大小写 (Aa)。",
    ),
    ("search.settings.word_default", "默认全字匹配"),
    (
        "search.settings.word_default_desc",
        "新打开搜索栏时默认启用全字边界匹配 (\\b)。",
    ),
    ("search.settings.regex_default", "默认使用正则表达式"),
    (
        "search.settings.regex_default_desc",
        "新打开搜索栏时默认启用正则表达式 (.*) 匹配。",
    ),
    ("search.settings.behavior_section", "导航与交互"),
    ("search.settings.wrap_around", "循环跳转匹配项"),
    (
        "search.settings.wrap_around_desc",
        "到达末尾或顶部后自动循环回到首个或末尾匹配项。",
    ),
    ("search.settings.auto_jump", "输入时自动定位到最近匹配项"),
    (
        "search.settings.auto_jump_desc",
        "搜索关键词变化时自动将视口滚动到最近的匹配位置。",
    ),
    ("search.settings.shortcuts_section", "快捷键"),
    ("search.settings.shortcut_open", "打开 / 聚焦搜索栏"),
    ("search.settings.shortcut_next", "下一个匹配项"),
    ("search.settings.shortcut_prev", "上一个匹配项"),
    ("search.settings.shortcut_close", "关闭搜索栏并释放缓存"),
    ("search.settings.reset", "恢复默认"),
];

const CMD_EN: &[(&str, &str)] = &[
    ("search.open.title", "Find in Terminal"),
    (
        "search.open.desc",
        "Open or focus the high-performance console search bar",
    ),
    ("search.next.title", "Find Next Match"),
    ("search.next.desc", "Jump to the next console search match"),
    ("search.prev.title", "Find Previous Match"),
    (
        "search.prev.desc",
        "Jump to the previous console search match",
    ),
    ("search.close.title", "Close Console Search"),
    (
        "search.close.desc",
        "Close the active console search bar and free cached search pages",
    ),
];

const CMD_ZH_CN: &[(&str, &str)] = &[
    ("search.open.title", "在终端中查找"),
    ("search.open.desc", "打开或聚焦高性能控制台搜索栏"),
    ("search.next.title", "查找下一个匹配项"),
    ("search.next.desc", "跳转到控制台搜索的下一个匹配项"),
    ("search.prev.title", "查找上一个匹配项"),
    ("search.prev.desc", "跳转到控制台搜索的上一个匹配项"),
    ("search.close.title", "关闭控制台搜索"),
    ("search.close.desc", "关闭当前控制台搜索栏并释放搜索缓存"),
];

pub const BUNDLES: &[TranslationBundle] = &[
    TranslationBundle::new("search", Locale::En, EN),
    TranslationBundle::new("search", Locale::ZhCn, ZH_CN),
    TranslationBundle::new("cmd", Locale::En, CMD_EN),
    TranslationBundle::new("cmd", Locale::ZhCn, CMD_ZH_CN),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn en_and_zh_cn_have_exact_key_parity() {
        let en_keys: BTreeSet<&str> = EN.iter().map(|(k, _)| *k).collect();
        let zh_keys: BTreeSet<&str> = ZH_CN.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys.len(), EN.len(), "duplicate EN keys");
        assert_eq!(zh_keys.len(), ZH_CN.len(), "duplicate zh-CN keys");
        assert_eq!(en_keys, zh_keys, "EN and zh-CN key mismatch");

        let cmd_en: BTreeSet<&str> = CMD_EN.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_ZH_CN.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en.len(), CMD_EN.len(), "duplicate CMD_EN keys");
        assert_eq!(cmd_zh.len(), CMD_ZH_CN.len(), "duplicate CMD_ZH_CN keys");
        assert_eq!(cmd_en, cmd_zh, "CMD EN and zh-CN key mismatch");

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
