//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.env_isolation`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    pub catalog EnvIsolationKey (namespace = "env_isolation") {
        PluginName => "plugin.name" {
            en: "Visual Environment Isolation",
            zh_cn: "环境视觉隔离",
        },
        PluginDescription => "plugin.description" {
            en: "Color-coded window top bars, highlighted borders, subtle watermarks, and per-pane badges for Prod, Staging, Dev, and custom environments.",
            zh_cn: "按 Prod / Staging / Dev 及自定义环境自动应用顶部栏着色、高亮边框、低干扰水印与窗格环境标签，防止误操作。",
        },
        TabTitle => "tab.title" {
            en: "Environment Isolation",
            zh_cn: "环境视觉隔离",
        },
        CmdToggle => "cmd.toggle" {
            en: "Toggle Visual Environment Isolation",
            zh_cn: "切换环境视觉隔离",
        },
        CmdToggleDesc => "cmd.toggle_desc" {
            en: "Enable or disable environment top-bar tinting, borders, and watermarks",
            zh_cn: "启用或禁用环境顶部栏着色、高亮边框与背景水印",
        },
        CmdToggleWatermark => "cmd.toggle_watermark" {
            en: "Toggle Environment Watermark",
            zh_cn: "切换环境水印显示",
        },
        CmdToggleWatermarkDesc => "cmd.toggle_watermark_desc" {
            en: "Show or hide subtle terminal environment watermarks",
            zh_cn: "显示或隐藏终端背景中的低干扰环境水印",
        },
        CmdOpenSettings => "cmd.open_settings" {
            en: "Open Environment Isolation Settings",
            zh_cn: "打开环境视觉隔离设置",
        },
        CmdOpenSettingsDesc => "cmd.open_settings_desc" {
            en: "Configure Prod/Staging/Dev visual isolation presets and custom host rules",
            zh_cn: "配置生产/预发/开发环境预设与自定义主机匹配规则",
        },
        SettingsSectionVisuals => "settings.section.visuals" {
            en: "Visual Layers",
            zh_cn: "视觉层级",
        },
        SettingsEnabledTitle => "settings.enabled.title" {
            en: "Enable Environment Isolation",
            zh_cn: "启用环境视觉隔离",
        },
        SettingsTitlebarTintTitle => "settings.titlebar_tint.title" {
            en: "Window Top-Bar Tint",
            zh_cn: "窗口顶部栏着色",
        },
        SettingsBorderTitle => "settings.border.title" {
            en: "Window & Pane Borders",
            zh_cn: "窗口与窗格边框",
        },
        SettingsWatermarkTitle => "settings.watermark.title" {
            en: "Terminal Watermark",
            zh_cn: "终端水印",
        },
        SettingsWatermarkOpacity => "settings.watermark_opacity" {
            en: "WATERMARK INTENSITY",
            zh_cn: "水印强度",
        },
        SettingsTabAccentTitle => "settings.tab_accent.title" {
            en: "Tab Color Indicator",
            zh_cn: "标签页环境色标识",
        },
        SettingsPaneBadgeTitle => "settings.pane_badge.title" {
            en: "Pane Environment Badge",
            zh_cn: "窗格环境徽章",
        },
        SettingsDetectNestedRemoteTitle => "settings.detect_nested_remote.title" {
            en: "Smart Remote Command Detection (SSH / K8s / Docker)",
            zh_cn: "智能识别本地会话中的远程命令（SSH / K8s / Docker）",
        },
        SettingsTerminalBgTintTitle => "settings.terminal_bg_tint.title" {
            en: "Subtle Terminal Background Tint",
            zh_cn: "终端背景低饱和度环境着色",
        },
        SettingsTerminalBgTintIntensity => "settings.terminal_bg_tint.intensity" {
            en: "BACKGROUND TINT INTENSITY",
            zh_cn: "背景着色强度",
        },
        SettingsTerminalBgTintHcNote => "settings.terminal_bg_tint.hc_note" {
            en: "Automatically disabled under High Contrast themes to preserve WCAG AAA contrast",
            zh_cn: "在高对比度主题下自动禁用背景着色以保持 WCAG AAA 对比度",
        },
        SettingsAutoThemeTitle => "settings.auto_theme.title" {
            en: "Automatic Per-Environment Theme Switching",
            zh_cn: "按环境层级自动切换终端配色主题",
        },
        SettingsRuleFieldTheme => "settings.rule.field_theme" {
            en: "Auto-Switch Theme",
            zh_cn: "自动切换主题",
        },
        SettingsRuleThemeNone => "settings.rule.theme_none" {
            en: "None (Keep Profile / Global)",
            zh_cn: "不切换（保持配置文件/全局主题）",
        },
        SettingsSectionRules => "settings.section.rules" {
            en: "ENVIRONMENT RULES & PRESETS",
            zh_cn: "环境规则与预设",
        },
        SettingsAddRule => "settings.add_rule" {
            en: "Add Environment",
            zh_cn: "新增自定义环境",
        },
        SettingsResetPresets => "settings.reset_presets" {
            en: "Reset Presets",
            zh_cn: "恢复内置预设",
        },
        SettingsRuleEdit => "settings.rule.edit" {
            en: "Edit",
            zh_cn: "编辑",
        },
        SettingsRuleDone => "settings.rule.done" {
            en: "Done",
            zh_cn: "完成",
        },
        SettingsRuleDelete => "settings.rule.delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        SettingsRuleEnabled => "settings.rule.enabled" {
            en: "Enabled",
            zh_cn: "已启用",
        },
        SettingsRuleDisabled => "settings.rule.disabled" {
            en: "Disabled",
            zh_cn: "已停用",
        },
        SettingsRuleGuardBadge => "settings.rule.guard_badge" {
            en: "Broadcast Guard",
            zh_cn: "广播保护",
        },
        SettingsRuleGuardToggle => "settings.rule.guard_toggle" {
            en: "Confirm before broadcast",
            zh_cn: "广播前需确认",
        },
        SettingsRuleFieldName => "settings.rule.field_name" {
            en: "Display Name",
            zh_cn: "环境名称",
        },
        SettingsRuleFieldBadge => "settings.rule.field_badge" {
            en: "Badge & Watermark Label",
            zh_cn: "徽章与水印文案",
        },
        SettingsRuleFieldTags => "settings.rule.field_tags" {
            en: "Tag Aliases",
            zh_cn: "标签别名",
        },
        SettingsRuleFieldPatterns => "settings.rule.field_patterns" {
            en: "Host / Label Patterns",
            zh_cn: "主机 / 标题通配规则",
        },
        SettingsRuleFieldColor => "settings.rule.field_color" {
            en: "Accent Color Preset",
            zh_cn: "预设配色",
        },
        SettingsRulePatternsEmpty => "settings.rule.patterns_empty" {
            en: "Tag match only",
            zh_cn: "仅匹配显式标签",
        },
        SettingsOpacitySubtle => "settings.opacity.subtle" {
            en: "Subtle",
            zh_cn: "极淡",
        },
        SettingsOpacityDefault => "settings.opacity.default" {
            en: "Default",
            zh_cn: "默认",
        },
        SettingsOpacityClear => "settings.opacity.clear" {
            en: "Clear",
            zh_cn: "清晰",
        },
        SettingsOpacityStrong => "settings.opacity.strong" {
            en: "Strong",
            zh_cn: "醒目",
        },
        SettingsSectionGuard => "settings.section.guard" {
            en: "Command Protection",
            zh_cn: "高危命令防护",
        },
        SettingsGuardEnabledTitle => "settings.guard.enabled.title" {
            en: "Protect High-Risk Commands",
            zh_cn: "拦截高危命令",
        },
        SettingsGuardEnvsLabel => "settings.guard.envs_label" {
            en: "Protected Environments",
            zh_cn: "受保护环境",
        },
        SettingsGuardAddPlaceholder => "settings.guard.add_placeholder" {
            en: "Command pattern…",
            zh_cn: "命令匹配模式…",
        },
        SettingsGuardRegexToggle => "settings.guard.regex_toggle" {
            en: "Regex",
            zh_cn: "正则",
        },
        SettingsGuardModeRegex => "settings.guard.mode_regex" {
            en: "Regex",
            zh_cn: "正则",
        },
        SettingsGuardModeText => "settings.guard.mode_text" {
            en: "Match",
            zh_cn: "文本",
        },
        SettingsGuardAddBtn => "settings.guard.add_btn" {
            en: "Add Rule",
            zh_cn: "添加规则",
        },
        SettingsGuardResetBtn => "settings.guard.reset_btn" {
            en: "Reset Rules",
            zh_cn: "恢复默认规则",
        },
        SettingsGuardSeverityWarning => "settings.guard.severity.warning" {
            en: "Warning",
            zh_cn: "警告",
        },
        SettingsGuardSeverityHigh => "settings.guard.severity.high" {
            en: "High",
            zh_cn: "高危",
        },
        SettingsGuardSeverityCritical => "settings.guard.severity.critical" {
            en: "Critical",
            zh_cn: "严重",
        },
        SettingsGuardRulesEmpty => "settings.guard.rules_empty" {
            en: "No dangerous command rules configured",
            zh_cn: "尚未配置高危命令拦截规则",
        },
    }
}

pawsh_core::define_catalog! {
    pub catalog EnvIsolationCmdKey (namespace = "cmd") {
        ToggleTitle => "env_isolation.toggle.title" {
            en: "Toggle Visual Environment Isolation",
            zh_cn: "切换环境视觉隔离",
        },
        ToggleDesc => "env_isolation.toggle.desc" {
            en: "Enable or disable environment top-bar tinting, borders, and watermarks",
            zh_cn: "启用或禁用环境顶部栏着色、高亮边框与背景水印",
        },
        ToggleWatermarkTitle => "env_isolation.toggle_watermark.title" {
            en: "Toggle Environment Watermark",
            zh_cn: "切换环境水印显示",
        },
        ToggleWatermarkDesc => "env_isolation.toggle_watermark.desc" {
            en: "Show or hide environment watermarks",
            zh_cn: "显示或隐藏环境水印",
        },
        OpenSettingsTitle => "env_isolation.open_settings.title" {
            en: "Open Environment Isolation Settings",
            zh_cn: "打开环境视觉隔离设置",
        },
        OpenSettingsDesc => "env_isolation.open_settings.desc" {
            en: "Configure Prod/Staging/Dev visual isolation presets and custom host rules",
            zh_cn: "配置生产/预发/开发环境预设与自定义主机匹配规则",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = EnvIsolationKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = EnvIsolationKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = EnvIsolationCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = EnvIsolationCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_isolation_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(EnvIsolationKey);
        pawsh_core::assert_catalog_valid!(EnvIsolationCmdKey);
    }
}
