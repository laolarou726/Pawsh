//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.highlighter`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.highlighter` (`namespace = "highlighter"`).
    pub catalog HighlighterKey (namespace = "highlighter") {
        PluginName => "plugin.name" {
            en: "Output Highlighting",
            zh_cn: "输出高亮",
        },
        PluginDescription => "plugin.description" {
            en: "High-performance keyword and regex output highlighting with Aho-Corasick and RegexSet.",
            zh_cn: "基于 Aho-Corasick 与 RegexSet 的高性能关键字与正则表达式终端输出高亮。",
        },
        TabTitle => "tab.title" {
            en: "Highlighting",
            zh_cn: "输出高亮",
        },
        CmdToggle => "cmd.toggle" {
            en: "Toggle Output Highlighting",
            zh_cn: "切换输出高亮",
        },
        CmdToggleDesc => "cmd.toggle_desc" {
            en: "Enable or disable custom terminal output highlighting rules",
            zh_cn: "启用或禁用自定义终端输出高亮规则",
        },
        CmdOpenSettings => "cmd.open_settings" {
            en: "Open Output Highlighting Settings",
            zh_cn: "打开输出高亮设置",
        },
        CmdOpenSettingsDesc => "cmd.open_settings_desc" {
            en: "Configure keyword and regex highlighting rules and colors",
            zh_cn: "配置关键字与正则表达式高亮规则及样式",
        },
        MasterTitle => "master.title" {
            en: "Enable Output Highlighting",
            zh_cn: "启用输出高亮",
        },
        StatusRulesActive => "status.rules_active" (fn status_rules_active(active, total)) {
            en: "{active} / {total} active",
            zh_cn: "已启用 {active} / {total} 条",
        },
        StatusErrorsCount => "status.errors_count" (fn status_errors_count(count)) {
            en: "{count, plural, one {# regex error} other {# regex errors}}",
            zh_cn: "{count} 条正则错误",
        },
        SectionPresets => "section.presets" {
            en: "BUILT-IN PRESETS",
            zh_cn: "内置预设",
        },
        PresetLogLevels => "preset.log_levels" {
            en: "Log Levels",
            zh_cn: "日志级别",
        },
        PresetHttpStatus => "preset.http_status" {
            en: "HTTP Status",
            zh_cn: "HTTP 状态码",
        },
        PresetNetworkIds => "preset.network_ids" {
            en: "Network & IDs",
            zh_cn: "网络与标识",
        },
        PresetGitDiff => "preset.git_diff" {
            en: "Git Diff",
            zh_cn: "Git Diff",
        },
        PresetResetDefaults => "preset.reset_defaults" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },
        SectionPreview => "section.preview" {
            en: "LIVE PREVIEW",
            zh_cn: "实时预览",
        },
        PreviewDisabledHint => "preview.disabled_hint" {
            en: "Highlighting is currently disabled",
            zh_cn: "当前已关闭输出高亮",
        },
        SectionRules => "section.rules" {
            en: "HIGHLIGHT RULES",
            zh_cn: "高亮规则",
        },
        ActionAddRule => "action.add_rule" {
            en: "Add Rule",
            zh_cn: "添加规则",
        },
        ActionDelete => "action.delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        ActionClearColor => "action.clear_color" {
            en: "None",
            zh_cn: "无",
        },
        RuleNewName => "rule.new_name" {
            en: "Custom Rule",
            zh_cn: "自定义规则",
        },
        RuleEmpty => "rule.empty" {
            en: "No highlighting rules configured yet.",
            zh_cn: "尚未配置任何高亮规则。",
        },
        FieldName => "field.name" {
            en: "Name",
            zh_cn: "名称",
        },
        FieldPattern => "field.pattern" {
            en: "Pattern",
            zh_cn: "匹配模式",
        },
        FieldKind => "field.kind" {
            en: "Match Mode",
            zh_cn: "匹配类型",
        },
        KindKeyword => "kind.keyword" {
            en: "Keyword",
            zh_cn: "关键字",
        },
        KindRegex => "kind.regex" {
            en: "Regex",
            zh_cn: "正则",
        },
        FieldOptions => "field.options" {
            en: "Options",
            zh_cn: "匹配选项",
        },
        OptionCaseInsensitive => "option.case_insensitive" {
            en: "Case-Insensitive",
            zh_cn: "忽略大小写",
        },
        OptionWholeWord => "option.whole_word" {
            en: "Whole Word",
            zh_cn: "全词匹配",
        },
        FieldStyle => "field.style" {
            en: "Text Style",
            zh_cn: "文字样式",
        },
        StyleBold => "style.bold" {
            en: "Bold",
            zh_cn: "粗体",
        },
        StyleItalic => "style.italic" {
            en: "Italic",
            zh_cn: "斜体",
        },
        StyleUnderline => "style.underline" {
            en: "Underline",
            zh_cn: "下划线",
        },
        FieldFg => "field.fg" {
            en: "Foreground Color",
            zh_cn: "前景色",
        },
        FieldBg => "field.bg" {
            en: "Background Color",
            zh_cn: "背景色",
        },
        FieldPriority => "field.priority" {
            en: "Priority (Lower Wins)",
            zh_cn: "优先级（数值越小越优先）",
        },
        PriorityHigh => "priority.high" {
            en: "High (10)",
            zh_cn: "高 (10)",
        },
        PriorityNormal => "priority.normal" {
            en: "Normal (50)",
            zh_cn: "中 (50)",
        },
        PriorityLow => "priority.low" {
            en: "Low (100)",
            zh_cn: "低 (100)",
        },
        ErrorInvalidRegex => "error.invalid_regex" (fn error_invalid_regex(message)) {
            en: "Invalid regex: {message}",
            zh_cn: "无效正则：{message}",
        },
        ErrorEmptyPattern => "error.empty_pattern" {
            en: "Pattern cannot be empty",
            zh_cn: "匹配模式不能为空",
        },
        PlaceholderName => "placeholder.name" {
            en: "Rule name…",
            zh_cn: "规则名称…",
        },
        PlaceholderPattern => "placeholder.pattern" {
            en: "Keyword or regex pattern…",
            zh_cn: "输入关键字或正则表达式…",
        },
        PlaceholderHex => "placeholder.hex" {
            en: "#RRGGBB",
            zh_cn: "#RRGGBB",
        },
        TooltipExpandRule => "tooltip.expand_rule" {
            en: "Edit Rule",
            zh_cn: "编辑规则",
        },
        TooltipCollapseRule => "tooltip.collapse_rule" {
            en: "Collapse Editor",
            zh_cn: "收起编辑",
        },
        TooltipDecrease => "tooltip.decrease" {
            en: "Decrease",
            zh_cn: "减少",
        },
        TooltipIncrease => "tooltip.increase" {
            en: "Increase",
            zh_cn: "增加",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command Palette localization catalog for `pawsh.highlighter` (`namespace = "cmd"`).
    pub catalog HighlighterCmdKey (namespace = "cmd") {
        ToggleTitle => "pawsh.highlighter.toggle.title" {
            en: "Toggle Output Highlighting",
            zh_cn: "切换输出高亮",
        },
        ToggleDesc => "pawsh.highlighter.toggle.desc" {
            en: "Enable or disable custom terminal output highlighting rules",
            zh_cn: "启用或禁用自定义终端输出高亮规则",
        },
        OpenSettingsTitle => "pawsh.highlighter.open_settings.title" {
            en: "Open Output Highlighting Settings",
            zh_cn: "打开输出高亮设置",
        },
        OpenSettingsDesc => "pawsh.highlighter.open_settings.desc" {
            en: "Configure keyword and regex highlighting rules and colors",
            zh_cn: "配置关键字与正则表达式高亮规则及样式",
        },
    }
}

/// English (`en`) translation bundle for `pawsh.highlighter`.
pub const BUNDLE_EN: TranslationBundle = HighlighterKey::BUNDLE_EN;
/// Simplified Chinese (`zh-CN`) translation bundle for `pawsh.highlighter`.
pub const BUNDLE_ZH_CN: TranslationBundle = HighlighterKey::BUNDLE_ZH_CN;
/// Command Palette English (`en`) command titles & descriptions (`namespace = "cmd"`).
pub const CMD_BUNDLE_EN: TranslationBundle = HighlighterCmdKey::BUNDLE_EN;
/// Command Palette Simplified Chinese (`zh-CN`) command titles & descriptions (`namespace = "cmd"`).
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = HighlighterCmdKey::BUNDLE_ZH_CN;

/// All static translation bundles registered by `pawsh.highlighter`.
pub const TRANSLATION_BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_format_plurals() {
        pawsh_core::assert_catalog_valid!(HighlighterKey);
        pawsh_core::assert_catalog_valid!(HighlighterCmdKey);

        assert_eq!(
            HighlighterKey::status_errors_count(1usize).format_static(Locale::En),
            "1 regex error"
        );
        assert_eq!(
            HighlighterKey::status_errors_count(4usize).format_static(Locale::En),
            "4 regex errors"
        );
        assert_eq!(
            HighlighterKey::status_errors_count(4usize).format_static(Locale::ZhCn),
            "4 条正则错误"
        );
    }
}
