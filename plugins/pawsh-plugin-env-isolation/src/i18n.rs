//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.env_isolation`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    pub catalog EnvIsolationKey (namespace = "env_isolation", catalog = "env_isolation") {
        PluginName => "plugin.name",
        PluginDescription => "plugin.description",
        TabTitle => "tab.title",
        CmdToggle => "cmd.toggle",
        CmdToggleDesc => "cmd.toggle_desc",
        CmdToggleWatermark => "cmd.toggle_watermark",
        CmdToggleWatermarkDesc => "cmd.toggle_watermark_desc",
        CmdOpenSettings => "cmd.open_settings",
        CmdOpenSettingsDesc => "cmd.open_settings_desc",
        SettingsSectionVisuals => "settings.section.visuals",
        SettingsEnabledTitle => "settings.enabled.title",
        SettingsTitlebarTintTitle => "settings.titlebar_tint.title",
        SettingsBorderTitle => "settings.border.title",
        SettingsWatermarkTitle => "settings.watermark.title",
        SettingsWatermarkOpacity => "settings.watermark_opacity",
        SettingsTabAccentTitle => "settings.tab_accent.title",
        SettingsPaneBadgeTitle => "settings.pane_badge.title",
        SettingsDetectNestedRemoteTitle => "settings.detect_nested_remote.title",
        SettingsTerminalBgTintTitle => "settings.terminal_bg_tint.title",
        SettingsTerminalBgTintIntensity => "settings.terminal_bg_tint.intensity",
        SettingsTerminalBgTintHcNote => "settings.terminal_bg_tint.hc_note",
        SettingsAutoThemeTitle => "settings.auto_theme.title",
        SettingsRuleFieldTheme => "settings.rule.field_theme",
        SettingsRuleThemeNone => "settings.rule.theme_none",
        SettingsSectionRules => "settings.section.rules",
        SettingsAddRule => "settings.add_rule",
        SettingsResetPresets => "settings.reset_presets",
        SettingsRuleEdit => "settings.rule.edit",
        SettingsRuleDone => "settings.rule.done",
        SettingsRuleDelete => "settings.rule.delete",
        SettingsRuleEnabled => "settings.rule.enabled",
        SettingsRuleDisabled => "settings.rule.disabled",
        SettingsRuleGuardBadge => "settings.rule.guard_badge",
        SettingsRuleGuardToggle => "settings.rule.guard_toggle",
        SettingsRuleFieldName => "settings.rule.field_name",
        SettingsRuleFieldBadge => "settings.rule.field_badge",
        SettingsRuleFieldTags => "settings.rule.field_tags",
        SettingsRuleFieldPatterns => "settings.rule.field_patterns",
        SettingsRuleFieldColor => "settings.rule.field_color",
        SettingsRulePatternsEmpty => "settings.rule.patterns_empty",
        SettingsOpacitySubtle => "settings.opacity.subtle",
        SettingsOpacityDefault => "settings.opacity.default",
        SettingsOpacityClear => "settings.opacity.clear",
        SettingsOpacityStrong => "settings.opacity.strong",
        SettingsSectionGuard => "settings.section.guard",
        SettingsGuardEnabledTitle => "settings.guard.enabled.title",
        SettingsGuardEnvsLabel => "settings.guard.envs_label",
        SettingsGuardAddPlaceholder => "settings.guard.add_placeholder",
        SettingsGuardRegexToggle => "settings.guard.regex_toggle",
        SettingsGuardModeRegex => "settings.guard.mode_regex",
        SettingsGuardModeText => "settings.guard.mode_text",
        SettingsGuardAddBtn => "settings.guard.add_btn",
        SettingsGuardResetBtn => "settings.guard.reset_btn",
        SettingsGuardSeverityWarning => "settings.guard.severity.warning",
        SettingsGuardSeverityHigh => "settings.guard.severity.high",
        SettingsGuardSeverityCritical => "settings.guard.severity.critical",
        SettingsGuardRulesEmpty => "settings.guard.rules_empty",
        SettingsTabDesc => "settings.tab_desc",
        SubVisualDesc => "sub.visual_desc",
        SubGuardDesc => "sub.guard_desc",
        SubRulesDesc => "sub.rules_desc",
        StatusLayersCount => "status.layers_count" (fn status_layers_count(active, total)),
        StatusGuardSummary => "status.guard_summary" (fn status_guard_summary(envs, rules)),
        StatusRulesCount => "status.rules_count" (fn status_rules_count(active, total)),
    }
}

pawsh_core::define_catalog! {
    pub catalog EnvIsolationCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "env_isolation.toggle.title",
        ToggleDesc => "env_isolation.toggle.desc",
        ToggleWatermarkTitle => "env_isolation.toggle_watermark.title",
        ToggleWatermarkDesc => "env_isolation.toggle_watermark.desc",
        OpenSettingsTitle => "env_isolation.open_settings.title",
        OpenSettingsDesc => "env_isolation.open_settings.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = EnvIsolationKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = EnvIsolationKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = EnvIsolationCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = EnvIsolationCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(EnvIsolationKey::BUNDLES, EnvIsolationCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_isolation_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(EnvIsolationKey);
        pawsh_core::assert_catalog_valid!(EnvIsolationCmdKey);
    }
}
