//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.highlighter`.

use pawsh_core::{Locale, TranslationBundle};

/// English (`en`) translation bundle for `pawsh.highlighter`.
pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "highlighter",
    Locale::En,
    &[
        ("plugin.name", "Output Highlighting"),
        (
            "plugin.description",
            "High-performance keyword and regex output highlighting with Aho-Corasick and RegexSet.",
        ),
        ("tab.title", "Highlighting"),
        ("cmd.toggle", "Toggle Output Highlighting"),
        (
            "cmd.toggle_desc",
            "Enable or disable custom terminal output highlighting rules",
        ),
        ("cmd.open_settings", "Open Output Highlighting Settings"),
        (
            "cmd.open_settings_desc",
            "Configure keyword and regex highlighting rules and colors",
        ),
        ("master.title", "Enable Output Highlighting"),
        (
            "master.desc",
            "Highlight matching keywords and regex patterns on dirty terminal rows",
        ),
        ("status.rules_active", "{active} / {total} active"),
        ("status.errors_count", "{count} regex error(s)"),
        ("section.presets", "BUILT-IN PRESETS"),
        ("preset.log_levels", "Log Levels"),
        ("preset.http_status", "HTTP Status"),
        ("preset.network_ids", "Network & IDs"),
        ("preset.git_diff", "Git Diff"),
        ("preset.reset_defaults", "Reset Defaults"),
        ("section.preview", "LIVE PREVIEW"),
        (
            "preview.disabled_hint",
            "Highlighting is currently disabled",
        ),
        ("section.rules", "HIGHLIGHT RULES"),
        ("action.add_rule", "Add Rule"),
        ("action.delete", "Delete"),
        ("action.clear_color", "None"),
        ("rule.new_name", "Custom Rule"),
        ("rule.empty", "No highlighting rules configured yet."),
        ("field.name", "Name"),
        ("field.pattern", "Pattern"),
        ("field.kind", "Match Mode"),
        ("kind.keyword", "Keyword"),
        ("kind.regex", "Regex"),
        ("field.options", "Options"),
        ("option.case_insensitive", "Case-Insensitive"),
        ("option.whole_word", "Whole Word"),
        ("field.style", "Text Style"),
        ("style.bold", "Bold"),
        ("style.italic", "Italic"),
        ("style.underline", "Underline"),
        ("field.fg", "Foreground Color"),
        ("field.bg", "Background Color"),
        ("field.priority", "Priority (Lower Wins)"),
        ("priority.high", "High (10)"),
        ("priority.normal", "Normal (50)"),
        ("priority.low", "Low (100)"),
        ("error.invalid_regex", "Invalid regex: {message}"),
        ("error.empty_pattern", "Pattern cannot be empty"),
        ("placeholder.name", "Rule name…"),
        ("placeholder.pattern", "Keyword or regex pattern…"),
        ("placeholder.hex", "#RRGGBB"),
        ("tooltip.expand_rule", "Edit Rule"),
        ("tooltip.collapse_rule", "Collapse Editor"),
        ("tooltip.decrease", "Decrease"),
        ("tooltip.increase", "Increase"),
    ],
);

/// Simplified Chinese (`zh-CN`) translation bundle for `pawsh.highlighter`.
pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "highlighter",
    Locale::ZhCn,
    &[
        ("plugin.name", "输出高亮"),
        (
            "plugin.description",
            "基于 Aho-Corasick 与 RegexSet 的高性能关键字与正则表达式终端输出高亮。",
        ),
        ("tab.title", "输出高亮"),
        ("cmd.toggle", "切换输出高亮"),
        ("cmd.toggle_desc", "启用或禁用自定义终端输出高亮规则"),
        ("cmd.open_settings", "打开输出高亮设置"),
        (
            "cmd.open_settings_desc",
            "配置关键字与正则表达式高亮规则及样式",
        ),
        ("master.title", "启用输出高亮"),
        (
            "master.desc",
            "在变化的终端行上高性能高亮匹配的关键字和正则模式",
        ),
        ("status.rules_active", "已启用 {active} / {total} 条"),
        ("status.errors_count", "{count} 条正则错误"),
        ("section.presets", "内置预设"),
        ("preset.log_levels", "日志级别"),
        ("preset.http_status", "HTTP 状态码"),
        ("preset.network_ids", "网络与标识"),
        ("preset.git_diff", "Git Diff"),
        ("preset.reset_defaults", "恢复默认"),
        ("section.preview", "实时预览"),
        ("preview.disabled_hint", "当前已关闭输出高亮"),
        ("section.rules", "高亮规则"),
        ("action.add_rule", "添加规则"),
        ("action.delete", "删除"),
        ("action.clear_color", "无"),
        ("rule.new_name", "自定义规则"),
        ("rule.empty", "尚未配置任何高亮规则。"),
        ("field.name", "名称"),
        ("field.pattern", "匹配模式"),
        ("field.kind", "匹配类型"),
        ("kind.keyword", "关键字"),
        ("kind.regex", "正则"),
        ("field.options", "匹配选项"),
        ("option.case_insensitive", "忽略大小写"),
        ("option.whole_word", "全词匹配"),
        ("field.style", "文字样式"),
        ("style.bold", "粗体"),
        ("style.italic", "斜体"),
        ("style.underline", "下划线"),
        ("field.fg", "前景色"),
        ("field.bg", "背景色"),
        ("field.priority", "优先级（数值越小越优先）"),
        ("priority.high", "高 (10)"),
        ("priority.normal", "中 (50)"),
        ("priority.low", "低 (100)"),
        ("error.invalid_regex", "无效正则：{message}"),
        ("error.empty_pattern", "匹配模式不能为空"),
        ("placeholder.name", "规则名称…"),
        ("placeholder.pattern", "输入关键字或正则表达式…"),
        ("placeholder.hex", "#RRGGBB"),
        ("tooltip.expand_rule", "编辑规则"),
        ("tooltip.collapse_rule", "收起编辑"),
        ("tooltip.decrease", "减少"),
        ("tooltip.increase", "增加"),
    ],
);

/// Command Palette English (`en`) command titles & descriptions (`namespace = "cmd"`).
pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        (
            "pawsh.highlighter.toggle.title",
            "Toggle Output Highlighting",
        ),
        (
            "pawsh.highlighter.toggle.desc",
            "Enable or disable custom terminal output highlighting rules",
        ),
        (
            "pawsh.highlighter.open_settings.title",
            "Open Output Highlighting Settings",
        ),
        (
            "pawsh.highlighter.open_settings.desc",
            "Configure keyword and regex highlighting rules and colors",
        ),
    ],
);

/// Command Palette Simplified Chinese (`zh-CN`) command titles & descriptions (`namespace = "cmd"`).
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("pawsh.highlighter.toggle.title", "切换输出高亮"),
        (
            "pawsh.highlighter.toggle.desc",
            "启用或禁用自定义终端输出高亮规则",
        ),
        ("pawsh.highlighter.open_settings.title", "打开输出高亮设置"),
        (
            "pawsh.highlighter.open_settings.desc",
            "配置关键字与正则表达式高亮规则及样式",
        ),
    ],
);

/// All static translation bundles registered by `pawsh.highlighter`.
pub const TRANSLATION_BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn highlighter_i18n_and_cmd_bundles_have_exact_key_parity() {
        for (en, zh) in [(BUNDLE_EN, BUNDLE_ZH_CN), (CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN)] {
            let en_keys: HashSet<&str> = en.entries.iter().map(|(k, _)| *k).collect();
            let zh_keys: HashSet<&str> = zh.entries.iter().map(|(k, _)| *k).collect();
            assert_eq!(en_keys.len(), en.entries.len());
            assert_eq!(zh_keys.len(), zh.entries.len());
            assert_eq!(en_keys, zh_keys);
            for &(_, v) in en.entries.iter().chain(zh.entries.iter()) {
                assert_ne!(v.trim(), "");
            }
        }
    }
}
