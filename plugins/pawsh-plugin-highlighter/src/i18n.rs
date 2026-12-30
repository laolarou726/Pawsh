//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.highlighter`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.highlighter` (`namespace = "highlighter"`).
    pub catalog HighlighterKey (namespace = "highlighter", catalog = "highlighter") {
        PluginName => "plugin.name",
        PluginDescription => "plugin.description",
        TabTitle => "tab.title",
        SubPresetsTitle => "sub.presets.title",
        SubPresetsDesc => "sub.presets.desc",
        SubRulesTitle => "sub.rules.title",
        SubRulesDesc => "sub.rules.desc",
        StatusOn => "status.on",
        StatusOff => "status.off",
        CmdToggle => "cmd.toggle",
        CmdToggleDesc => "cmd.toggle_desc",
        CmdOpenSettings => "cmd.open_settings",
        CmdOpenSettingsDesc => "cmd.open_settings_desc",
        MasterTitle => "master.title",
        StatusRulesActive => "status.rules_active" (fn status_rules_active(active, total)),
        StatusErrorsCount => "status.errors_count" (fn status_errors_count(count)),
        SectionPresets => "section.presets",
        PresetLogLevels => "preset.log_levels",
        PresetHttpStatus => "preset.http_status",
        PresetNetworkIds => "preset.network_ids",
        PresetDatesTimes => "preset.dates_times",
        PresetFilePermissions => "preset.file_permissions",
        PresetGitDiff => "preset.git_diff",
        PresetResetDefaults => "preset.reset_defaults",
        SectionPreview => "section.preview",
        PreviewDisabledHint => "preview.disabled_hint",
        SectionRules => "section.rules",
        ActionAddRule => "action.add_rule",
        ActionDelete => "action.delete",
        ActionClearColor => "action.clear_color",
        RuleNewName => "rule.new_name",
        RuleEmpty => "rule.empty",
        FieldName => "field.name",
        FieldPattern => "field.pattern",
        FieldKind => "field.kind",
        KindKeyword => "kind.keyword",
        KindRegex => "kind.regex",
        FieldOptions => "field.options",
        OptionCaseInsensitive => "option.case_insensitive",
        OptionWholeWord => "option.whole_word",
        FieldStyle => "field.style",
        StyleBold => "style.bold",
        StyleItalic => "style.italic",
        StyleUnderline => "style.underline",
        FieldFg => "field.fg",
        FieldBg => "field.bg",
        FieldPriority => "field.priority",
        PriorityHigh => "priority.high",
        PriorityNormal => "priority.normal",
        PriorityLow => "priority.low",
        FieldGroupStyles => "field.group_styles",
        ActionAddGroup => "action.add_group",
        FieldGroupTarget => "field.group_target",
        PlaceholderGroupTarget => "placeholder.group_target",
        GroupEmpty => "group.empty",
        TooltipRemoveGroup => "tooltip.remove_group",
        ErrorInvalidRegex => "error.invalid_regex" (fn error_invalid_regex(message)),
        ErrorEmptyPattern => "error.empty_pattern",
        PlaceholderName => "placeholder.name",
        PlaceholderPattern => "placeholder.pattern",
        PlaceholderHex => "placeholder.hex",
        TooltipExpandRule => "tooltip.expand_rule",
        TooltipCollapseRule => "tooltip.collapse_rule",
        TooltipDecrease => "tooltip.decrease",
        TooltipIncrease => "tooltip.increase",
    }
}

pawsh_core::define_catalog! {
    /// Command Palette localization catalog for `pawsh.highlighter` (`namespace = "cmd"`).
    pub catalog HighlighterCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "pawsh.highlighter.toggle.title",
        ToggleDesc => "pawsh.highlighter.toggle.desc",
        OpenSettingsTitle => "pawsh.highlighter.open_settings.title",
        OpenSettingsDesc => "pawsh.highlighter.open_settings.desc",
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
    pawsh_core::concat_bundles!(HighlighterKey::BUNDLES, HighlighterCmdKey::BUNDLES);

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
