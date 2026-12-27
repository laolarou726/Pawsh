//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.command_blocks`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.command_blocks` (`command_blocks.*`).
    pub catalog CommandBlocksKey (namespace = "command_blocks", catalog = "command_blocks") {
        PluginName => "plugin.name",
        PluginDescription => "plugin.description",
        TabTitle => "tab.title",
        CmdToggle => "cmd.toggle",
        CmdToggleDesc => "cmd.toggle_desc",
        CmdOpenSettings => "cmd.open_settings",
        CmdOpenSettingsDesc => "cmd.open_settings_desc",
        CmdAutoConfigure => "cmd.auto_configure",
        CmdAutoConfigureDesc => "cmd.auto_configure_desc",
        BadgeRunning => "badge.running",
        BadgeCollapsedLines => "badge.collapsed_lines" (fn badge_collapsed_lines(count)),
        ActionCollapse => "action.collapse",
        ActionExpand => "action.expand",
        ActionCopyCmd => "action.copy_cmd",
        ActionCopyOutput => "action.copy_output",
        ActionRerun => "action.rerun",
        ActionExplainFix => "action.explain_fix",
        SettingsSectionGeneral => "settings.section.general",
        SettingsEnabledTitle => "settings.enabled.title",
        SettingsGutterTitle => "settings.gutter.title",
        SettingsExitCodeTitle => "settings.exit_code.title",
        SettingsDurationTitle => "settings.duration.title",
        SettingsTimestampTitle => "settings.timestamp.title",
        SettingsCopyActionsTitle => "settings.copy_actions.title",
        SettingsRunningTitle => "settings.running.title",
        SettingsSectionShell => "settings.section.shell",
        SettingsShellCopy => "settings.shell.copy",
        SettingsShellCopied => "settings.shell.copied",
        SettingsShellAutoCardTitle => "settings.shell.auto_card_title",
        SettingsShellAutoCardSubtitle => "settings.shell.auto_card_subtitle",
        SettingsShellAutoAll => "settings.shell.auto_all",
        SettingsShellAllConfigured => "settings.shell.all_configured",
        SettingsShellSummaryCounts => "settings.shell.summary_counts" (fn settings_shell_summary_counts(configured, total)),
        SettingsShellSummaryNoneDetected => "settings.shell.summary_none_detected",
        SettingsShellAutoConfigure => "settings.shell.auto_configure",
        SettingsShellUpdate => "settings.shell.update",
        SettingsShellRemove => "settings.shell.remove",
        SettingsShellStatusConfigured => "settings.shell.status.configured",
        SettingsShellStatusOutdated => "settings.shell.status.outdated",
        SettingsShellStatusManual => "settings.shell.status.manual",
        SettingsShellStatusNotConfigured => "settings.shell.status.not_configured",
        SettingsShellStatusFileMissing => "settings.shell.status.file_missing",
        SettingsShellManualNote => "settings.shell.manual_note",
        SettingsShellAutoInjectActiveNote => "settings.shell.auto_inject_active_note",
        SettingsShellFeedbackConfigured => "settings.shell.feedback.configured" (fn settings_shell_feedback_configured(targets)),
        SettingsShellFeedbackUpdated => "settings.shell.feedback.updated" (fn settings_shell_feedback_updated(targets)),
        SettingsShellFeedbackAlready => "settings.shell.feedback.already",
        SettingsShellFeedbackManual => "settings.shell.feedback.manual",
        SettingsShellFeedbackRemoved => "settings.shell.feedback.removed" (fn settings_shell_feedback_removed(targets)),
        SettingsShellFeedbackNotInstalled => "settings.shell.feedback.not_installed",
        SettingsShellFeedbackError => "settings.shell.feedback.error" (fn settings_shell_feedback_error(path, error)),
        SettingsShellOpenNewTab => "settings.shell.open_new_tab",
        SettingsReset => "settings.reset",
        TooltipRefreshProfiles => "tooltip.refresh_profiles",
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.command_blocks` (`cmd.*`).
    pub catalog CommandBlocksCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "command_blocks.toggle.title",
        ToggleDesc => "command_blocks.toggle.desc",
        OpenSettingsTitle => "command_blocks.open_settings.title",
        OpenSettingsDesc => "command_blocks.open_settings.desc",
        AutoConfigureTitle => "command_blocks.auto_configure.title",
        AutoConfigureDesc => "command_blocks.auto_configure.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = CommandBlocksKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = CommandBlocksKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = CommandBlocksCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = CommandBlocksCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(CommandBlocksKey::BUNDLES, CommandBlocksCmdKey::BUNDLES);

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
