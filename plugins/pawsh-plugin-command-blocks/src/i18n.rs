//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.command_blocks`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.command_blocks` (`command_blocks.*`).
    pub catalog CommandBlocksKey (namespace = "command_blocks") {
        PluginName => "plugin.name" {
            en: "Command Blocks (OSC 133)",
            zh_cn: "命令块 (OSC 133)",
        },
        PluginDescription => "plugin.description" {
            en: "Semantic shell prompt/command/output block gutters, exit codes, duration, collapse/expand, and quick copy actions.",
            zh_cn: "基于 OSC 133 的语义化命令块边栏、退出码、耗时、折叠展开与一键复制命令/输出。",
        },
        TabTitle => "tab.title" {
            en: "Command Blocks",
            zh_cn: "命令块",
        },
        CmdToggle => "cmd.toggle" {
            en: "Toggle Command Blocks",
            zh_cn: "切换命令块显示",
        },
        CmdToggleDesc => "cmd.toggle_desc" {
            en: "Show or hide OSC 133 semantic command block decorations",
            zh_cn: "显示或隐藏 OSC 133 语义命令块装饰",
        },
        CmdOpenSettings => "cmd.open_settings" {
            en: "Open Command Blocks Settings",
            zh_cn: "打开命令块设置",
        },
        CmdOpenSettingsDesc => "cmd.open_settings_desc" {
            en: "Configure OSC 133 command block display and copy shell integration scripts",
            zh_cn: "配置 OSC 133 命令块显示选项并复制 Shell 集成脚本",
        },
        CmdAutoConfigure => "cmd.auto_configure" {
            en: "Auto-Configure Shell Integration (OSC 133)",
            zh_cn: "一键自动配置 Shell 集成 (OSC 133)",
        },
        CmdAutoConfigureDesc => "cmd.auto_configure_desc" {
            en: "Detect local shells and install Pawsh's OSC 133 command block integration automatically",
            zh_cn: "自动检测本地 Shell 配置文件并写入 Pawsh OSC 133 命令块集成脚本",
        },
        BadgeRunning => "badge.running" {
            en: "Running",
            zh_cn: "运行中",
        },
        BadgeCollapsedLines => "badge.collapsed_lines" (fn badge_collapsed_lines(count)) {
            en: "{count, plural, one {+# line} other {+# lines}}",
            zh_cn: "已折叠 {count} 行",
        },
        ActionCollapse => "action.collapse" {
            en: "Collapse",
            zh_cn: "折叠",
        },
        ActionExpand => "action.expand" {
            en: "Expand",
            zh_cn: "展开",
        },
        ActionCopyCmd => "action.copy_cmd" {
            en: "Cmd",
            zh_cn: "复制命令",
        },
        ActionCopyOutput => "action.copy_output" {
            en: "Output",
            zh_cn: "复制输出",
        },
        ActionExplainFix => "action.explain_fix" {
            en: "Explain & Fix",
            zh_cn: "AI 诊断修复",
        },
        SettingsSectionGeneral => "settings.section.general" {
            en: "COMMAND BLOCK DISPLAY",
            zh_cn: "命令块显示",
        },
        SettingsEnabledTitle => "settings.enabled.title" {
            en: "Enable Command Blocks",
            zh_cn: "启用命令块",
        },
        SettingsGutterTitle => "settings.gutter.title" {
            en: "Left Gutter Accent Stripe",
            zh_cn: "左侧状态色条",
        },
        SettingsExitCodeTitle => "settings.exit_code.title" {
            en: "Show Exit Code Badge",
            zh_cn: "显示退出码徽章",
        },
        SettingsDurationTitle => "settings.duration.title" {
            en: "Show Execution Duration",
            zh_cn: "显示执行耗时",
        },
        SettingsTimestampTitle => "settings.timestamp.title" {
            en: "Show Start Timestamp",
            zh_cn: "显示开始时间戳",
        },
        SettingsCopyActionsTitle => "settings.copy_actions.title" {
            en: "Show Copy Cmd / Output Buttons",
            zh_cn: "显示复制命令 / 输出按钮",
        },
        SettingsRunningTitle => "settings.running.title" {
            en: "Show Running Indicator",
            zh_cn: "显示运行中指示器",
        },
        SettingsSectionShell => "settings.section.shell" {
            en: "SHELL INTEGRATION (OSC 133)",
            zh_cn: "SHELL 集成脚本 (OSC 133)",
        },
        SettingsShellCopy => "settings.shell.copy" {
            en: "Copy Snippet",
            zh_cn: "复制脚本",
        },
        SettingsShellCopied => "settings.shell.copied" {
            en: "Copied!",
            zh_cn: "已复制！",
        },
        SettingsShellAutoCardTitle => "settings.shell.auto_card_title" {
            en: "Auto Configure",
            zh_cn: "自动配置",
        },
        SettingsShellAutoCardSubtitle => "settings.shell.auto_card_subtitle" {
            en: "Appends an OSC 133 block. Applies to new tabs.",
            zh_cn: "追加 OSC 133 代码块，新标签页生效。",
        },
        SettingsShellAutoAll => "settings.shell.auto_all" {
            en: "Auto Configure All",
            zh_cn: "一键配置全部",
        },
        SettingsShellAllConfigured => "settings.shell.all_configured" {
            en: "All Configured",
            zh_cn: "已全部配置",
        },
        SettingsShellSummaryCounts => "settings.shell.summary_counts" (fn settings_shell_summary_counts(configured, total)) {
            en: "{configured}/{total, plural, one {# detected shell configured} other {# detected shells configured}}",
            zh_cn: "已配置 {configured}/{total} 个检测到的 Shell",
        },
        SettingsShellSummaryNoneDetected => "settings.shell.summary_none_detected" {
            en: "No local shells detected.",
            zh_cn: "未检测到本地 Shell。",
        },
        SettingsShellAutoConfigure => "settings.shell.auto_configure" {
            en: "Auto Configure",
            zh_cn: "自动配置",
        },
        SettingsShellUpdate => "settings.shell.update" {
            en: "Update Script",
            zh_cn: "更新脚本",
        },
        SettingsShellRemove => "settings.shell.remove" {
            en: "Remove",
            zh_cn: "移除",
        },
        SettingsShellStatusConfigured => "settings.shell.status.configured" {
            en: "Configured",
            zh_cn: "已配置",
        },
        SettingsShellStatusOutdated => "settings.shell.status.outdated" {
            en: "Update Available",
            zh_cn: "有更新",
        },
        SettingsShellStatusManual => "settings.shell.status.manual" {
            en: "Custom OSC 133",
            zh_cn: "已有自定义集成",
        },
        SettingsShellStatusNotConfigured => "settings.shell.status.not_configured" {
            en: "Not Configured",
            zh_cn: "未配置",
        },
        SettingsShellStatusFileMissing => "settings.shell.status.file_missing" {
            en: "Profile Not Created",
            zh_cn: "配置尚未创建",
        },
        SettingsShellManualNote => "settings.shell.manual_note" {
            en: "Existing OSC 133 integration left untouched.",
            zh_cn: "已跳过现有 OSC 133 集成。",
        },
        SettingsShellFeedbackConfigured => "settings.shell.feedback.configured" (fn settings_shell_feedback_configured(targets)) {
            en: "Configured {targets}. Open a new tab to activate command blocks.",
            zh_cn: "已配置 {targets}。请打开新标签页以启用命令块。",
        },
        SettingsShellFeedbackUpdated => "settings.shell.feedback.updated" (fn settings_shell_feedback_updated(targets)) {
            en: "Updated {targets}. Open a new tab to reload the integration.",
            zh_cn: "已更新 {targets}。请打开新标签页以重新加载集成。",
        },
        SettingsShellFeedbackAlready => "settings.shell.feedback.already" {
            en: "All selected shell profiles are already up to date.",
            zh_cn: "所有选中的 Shell 配置文件均已是最新状态。",
        },
        SettingsShellFeedbackManual => "settings.shell.feedback.manual" {
            en: "Existing OSC 133 integration detected; no changes were made.",
            zh_cn: "检测到已有自定义 OSC 133 集成，未作修改。",
        },
        SettingsShellFeedbackRemoved => "settings.shell.feedback.removed" (fn settings_shell_feedback_removed(targets)) {
            en: "Removed Pawsh integration from {targets}.",
            zh_cn: "已从 {targets} 移除 Pawsh 集成脚本。",
        },
        SettingsShellFeedbackNotInstalled => "settings.shell.feedback.not_installed" {
            en: "No Pawsh-managed integration block was found to remove.",
            zh_cn: "未找到可移除的 Pawsh 托管集成代码块。",
        },
        SettingsShellFeedbackError => "settings.shell.feedback.error" (fn settings_shell_feedback_error(path, error)) {
            en: "Failed to update {path}: {error}",
            zh_cn: "更新 {path} 失败：{error}",
        },
        SettingsShellOpenNewTab => "settings.shell.open_new_tab" {
            en: "Open New Tab",
            zh_cn: "打开新标签页",
        },
        SettingsReset => "settings.reset" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },
        TooltipRefreshProfiles => "tooltip.refresh_profiles" {
            en: "Refresh Shell Profiles",
            zh_cn: "刷新 Shell 配置文件",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.command_blocks` (`cmd.*`).
    pub catalog CommandBlocksCmdKey (namespace = "cmd") {
        ToggleTitle => "command_blocks.toggle.title" {
            en: "Toggle Command Blocks",
            zh_cn: "切换命令块显示",
        },
        ToggleDesc => "command_blocks.toggle.desc" {
            en: "Show or hide OSC 133 semantic command block decorations",
            zh_cn: "显示或隐藏 OSC 133 语义命令块装饰",
        },
        OpenSettingsTitle => "command_blocks.open_settings.title" {
            en: "Open Command Blocks Settings",
            zh_cn: "打开命令块设置",
        },
        OpenSettingsDesc => "command_blocks.open_settings.desc" {
            en: "Configure OSC 133 command block display and copy shell integration scripts",
            zh_cn: "配置 OSC 133 命令块显示选项并复制 Shell 集成脚本",
        },
        AutoConfigureTitle => "command_blocks.auto_configure.title" {
            en: "Auto-Configure Shell Integration (OSC 133)",
            zh_cn: "一键自动配置 Shell 集成 (OSC 133)",
        },
        AutoConfigureDesc => "command_blocks.auto_configure.desc" {
            en: "Detect local shells and install Pawsh's OSC 133 command block integration automatically",
            zh_cn: "自动检测本地 Shell 配置文件并写入 Pawsh OSC 133 命令块集成脚本",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = CommandBlocksKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = CommandBlocksKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = CommandBlocksCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = CommandBlocksCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] = &[
    CommandBlocksKey::BUNDLE_EN,
    CommandBlocksKey::BUNDLE_ZH_CN,
    CommandBlocksCmdKey::BUNDLE_EN,
    CommandBlocksCmdKey::BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_format_plurals() {
        pawsh_core::assert_catalog_valid!(CommandBlocksKey);
        pawsh_core::assert_catalog_valid!(CommandBlocksCmdKey);

        assert_eq!(
            CommandBlocksKey::badge_collapsed_lines(1usize).format_static(Locale::En),
            "+1 line"
        );
        assert_eq!(
            CommandBlocksKey::badge_collapsed_lines(4usize).format_static(Locale::En),
            "+4 lines"
        );
        assert_eq!(
            CommandBlocksKey::badge_collapsed_lines(4usize).format_static(Locale::ZhCn),
            "已折叠 4 行"
        );
        assert_eq!(
            CommandBlocksKey::settings_shell_summary_counts(1usize, 1usize)
                .format_static(Locale::En),
            "1/1 detected shell configured"
        );
        assert_eq!(
            CommandBlocksKey::settings_shell_summary_counts(1usize, 3usize)
                .format_static(Locale::En),
            "1/3 detected shells configured"
        );
        assert_eq!(
            CommandBlocksKey::settings_shell_summary_counts(1usize, 3usize)
                .format_static(Locale::ZhCn),
            "已配置 1/3 个检测到的 Shell"
        );
    }
}
