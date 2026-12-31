//! Compile-time checked Core Command Palette translation catalog (`cmd.*` namespace).
//!
//! Covers all built-in Core commands (`cmd.core.*.{title,desc}`) and both canonical category
//! labels (`cmd.category.{terminal,preferences,view,window}`) and legacy `cmd.cat.*` aliases.

pawsh_core::define_catalog! {
    /// Typed Core Command Palette translation keys under namespace `"cmd"`.
    pub catalog AppCmdKey (namespace = "cmd", catalog = "commands") {
        CoreNewTabTitle => "core.new_tab.title",
        CoreNewTabDesc => "core.new_tab.desc",
        CoreToggleLocalProfilesTitle => "core.toggle_local_profiles.title",
        CoreToggleLocalProfilesDesc => "core.toggle_local_profiles.desc",
        CoreRefreshLocalProfilesTitle => "core.refresh_local_profiles.title",
        CoreRefreshLocalProfilesDesc => "core.refresh_local_profiles.desc",
        CoreOpenFolderTitle => "core.open_folder.title",
        CoreOpenFolderDesc => "core.open_folder.desc",
        CoreOpenFolderSplitTitle => "core.open_folder_split.title",
        CoreOpenFolderSplitDesc => "core.open_folder_split.desc",
        CoreNewTabInCurrentFolderTitle => "core.new_tab_in_current_folder.title",
        CoreNewTabInCurrentFolderDesc => "core.new_tab_in_current_folder.desc",
        CoreNewWindowTitle => "core.new_window.title",
        CoreNewWindowDesc => "core.new_window.desc",
        CoreCloseTabTitle => "core.close_tab.title",
        CoreCloseTabDesc => "core.close_tab.desc",
        CoreToggleSettingsTitle => "core.toggle_settings.title",
        CoreToggleSettingsDesc => "core.toggle_settings.desc",
        CoreOpenPluginsTitle => "core.open_plugins.title",
        CoreOpenPluginsDesc => "core.open_plugins.desc",
        CoreOpenLogsTitle => "core.open_logs.title",
        CoreOpenLogsDesc => "core.open_logs.desc",
        CoreRemoveLegacyShellIntegrationTitle => "core.remove_legacy_shell_integration.title",
        CoreRemoveLegacyShellIntegrationDesc => "core.remove_legacy_shell_integration.desc",
        CoreOpenOobeTitle => "core.open_oobe.title",
        CoreOpenOobeDesc => "core.open_oobe.desc",
        CoreCheckUpdatesTitle => "core.check_updates.title",
        CoreCheckUpdatesDesc => "core.check_updates.desc",
        CoreOpenAboutTitle => "core.open_about.title",
        CoreOpenAboutDesc => "core.open_about.desc",
        CoreClearScrollbackTitle => "core.clear_scrollback.title",
        CoreClearScrollbackDesc => "core.clear_scrollback.desc",
        CoreToggleLineTimestampsTitle => "core.toggle_line_timestamps.title",
        CoreToggleLineTimestampsDesc => "core.toggle_line_timestamps.desc",
        CoreToggleAutoSwitchImeTitle => "core.toggle_auto_switch_ime_to_english.title",
        CoreToggleAutoSwitchImeDesc => "core.toggle_auto_switch_ime_to_english.desc",
        CoreCopySelectionTitle => "core.copy_selection.title",
        CoreCopySelectionDesc => "core.copy_selection.desc",
        CorePasteClipboardTitle => "core.paste_clipboard.title",
        CorePasteClipboardDesc => "core.paste_clipboard.desc",
        CoreSelectAllTitle => "core.select_all.title",
        CoreSelectAllDesc => "core.select_all.desc",
        CoreFontZoomInTitle => "core.font_zoom_in.title",
        CoreFontZoomInDesc => "core.font_zoom_in.desc",
        CoreFontZoomOutTitle => "core.font_zoom_out.title",
        CoreFontZoomOutDesc => "core.font_zoom_out.desc",
        CoreFontZoomResetTitle => "core.font_zoom_reset.title",
        CoreFontZoomResetDesc => "core.font_zoom_reset.desc",
        CoreUiScaleInTitle => "core.ui_scale_in.title",
        CoreUiScaleInDesc => "core.ui_scale_in.desc",
        CoreUiScaleOutTitle => "core.ui_scale_out.title",
        CoreUiScaleOutDesc => "core.ui_scale_out.desc",
        CoreUiScaleResetTitle => "core.ui_scale_reset.title",
        CoreUiScaleResetDesc => "core.ui_scale_reset.desc",
        CoreUiDensityToggleTitle => "core.ui_density_toggle.title",
        CoreUiDensityToggleDesc => "core.ui_density_toggle.desc",
        CoreUiDensityComfortableTitle => "core.ui_density_comfortable.title",
        CoreUiDensityComfortableDesc => "core.ui_density_comfortable.desc",
        CoreUiDensityCompactTitle => "core.ui_density_compact.title",
        CoreUiDensityCompactDesc => "core.ui_density_compact.desc",
        CoreNextTabTitle => "core.next_tab.title",
        CoreNextTabDesc => "core.next_tab.desc",
        CorePrevTabTitle => "core.prev_tab.title",
        CorePrevTabDesc => "core.prev_tab.desc",
        CoreSelectTab1To9Title => "core.select_tab_1_9.title",
        CoreSelectTab1To9Desc => "core.select_tab_1_9.desc",
        CoreScrollPageUpTitle => "core.scroll_page_up.title",
        CoreScrollPageUpDesc => "core.scroll_page_up.desc",
        CoreScrollPageDownTitle => "core.scroll_page_down.title",
        CoreScrollPageDownDesc => "core.scroll_page_down.desc",
        CoreScrollToBottomTitle => "core.scroll_to_bottom.title",
        CoreScrollToBottomDesc => "core.scroll_to_bottom.desc",
        CorePrevPromptTitle => "core.prev_prompt.title",
        CorePrevPromptDesc => "core.prev_prompt.desc",
        CoreNextPromptTitle => "core.next_prompt.title",
        CoreNextPromptDesc => "core.next_prompt.desc",
        CoreSelectLastOutputTitle => "core.select_last_output.title",
        CoreSelectLastOutputDesc => "core.select_last_output.desc",
        CoreCopyLastOutputTitle => "core.copy_last_output.title",
        CoreCopyLastOutputDesc => "core.copy_last_output.desc",
        CoreCopyLastCommandTitle => "core.copy_last_command.title",
        CoreCopyLastCommandDesc => "core.copy_last_command.desc",
        CoreRerunLastCommandTitle => "core.rerun_last_command.title",
        CoreRerunLastCommandDesc => "core.rerun_last_command.desc",
        CoreQuitTitle => "core.quit.title",
        CoreQuitDesc => "core.quit.desc",
        CoreReopenClosedTabTitle => "core.reopen_closed_tab.title",
        CoreReopenClosedTabDesc => "core.reopen_closed_tab.desc",
        CoreOpenKeybindingsTitle => "core.open_keybindings.title",
        CoreOpenKeybindingsDesc => "core.open_keybindings.desc",
        CoreToggleAlwaysOnTopTitle => "core.toggle_always_on_top.title",
        CoreToggleAlwaysOnTopDesc => "core.toggle_always_on_top.desc",
        CoreToggleQuakeWindowTitle => "core.toggle_quake_window.title",
        CoreToggleQuakeWindowDesc => "core.toggle_quake_window.desc",
        CoreExitQuakeModeTitle => "core.exit_quake_mode.title",
        CoreExitQuakeModeDesc => "core.exit_quake_mode.desc",
        CoreQuakeSwapBarsTitle => "core.quake_swap_bars.title",
        CoreQuakeSwapBarsDesc => "core.quake_swap_bars.desc",
        CoreQuakeToggleCompactBarsTitle => "core.quake_toggle_compact_bars.title",
        CoreQuakeToggleCompactBarsDesc => "core.quake_toggle_compact_bars.desc",
        CoreQuakeToggleZenTitle => "core.quake_toggle_zen.title",
        CoreQuakeToggleZenDesc => "core.quake_toggle_zen.desc",
        CoreQuakeCycleEdgeTitle => "core.quake_cycle_edge.title",
        CoreQuakeCycleEdgeDesc => "core.quake_cycle_edge.desc",
        CoreQuakeToggleKeepOpenTitle => "core.quake_toggle_keep_open.title",
        CoreQuakeToggleKeepOpenDesc => "core.quake_toggle_keep_open.desc",
        CoreMinimizeToTrayTitle => "core.minimize_to_tray.title",
        CoreMinimizeToTrayDesc => "core.minimize_to_tray.desc",
        CoreOptionAsAltCycleTitle => "core.option_as_alt_cycle.title",
        CoreOptionAsAltCycleDesc => "core.option_as_alt_cycle.desc",
        CoreOptionAsAltNoneTitle => "core.option_as_alt_none.title",
        CoreOptionAsAltNoneDesc => "core.option_as_alt_none.desc",
        CoreOptionAsAltLeftTitle => "core.option_as_alt_left.title",
        CoreOptionAsAltLeftDesc => "core.option_as_alt_left.desc",
        CoreOptionAsAltRightTitle => "core.option_as_alt_right.title",
        CoreOptionAsAltRightDesc => "core.option_as_alt_right.desc",
        CoreOptionAsAltBothTitle => "core.option_as_alt_both.title",
        CoreOptionAsAltBothDesc => "core.option_as_alt_both.desc",
        CoreHistorySearchTitle => "core.history_search.title",
        CoreHistorySearchDesc => "core.history_search.desc",
        CoreClearHistoryTitle => "core.clear_history.title",
        CoreClearHistoryDesc => "core.clear_history.desc",
        CoreHistoryCtrlRToggleTitle => "core.history_ctrl_r_toggle.title",
        CoreHistoryCtrlRToggleDesc => "core.history_ctrl_r_toggle.desc",
        CoreSaveLaunchConfigTitle => "core.save_launch_config.title",
        CoreSaveLaunchConfigDesc => "core.save_launch_config.desc",
        CoreManageLaunchConfigsTitle => "core.manage_launch_configs.title",
        CoreManageLaunchConfigsDesc => "core.manage_launch_configs.desc",

        // Canonical Command Palette categories (queried as `cmd.category.<lower>` by palette search)
        CategoryTerminal => "category.terminal",
        CategoryWorkspace => "category.workspace",
        CategoryPreferences => "category.preferences",
        CategoryView => "category.view",
        CategoryWindow => "category.window",

        // Legacy category aliases (`cmd.cat.*`) preserved for backward compatibility
        CatTerminal => "cat.terminal",
        CatPreferences => "cat.preferences",
        CatView => "cat.view",
        CatWindow => "cat.window",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn app_cmd_catalog_is_valid_and_has_canonical_categories() {
        pawsh_core::assert_catalog_valid!(AppCmdKey);
        assert_eq!(AppCmdKey::CategoryTerminal.key(), "cmd.category.terminal");
        assert_eq!(AppCmdKey::CategoryTerminal.resolve(Locale::ZhCn), "终端");
        assert_eq!(AppCmdKey::CatTerminal.key(), "cmd.cat.terminal");
        assert_eq!(AppCmdKey::CatTerminal.resolve(Locale::ZhCn), "终端");
        assert_eq!(
            AppCmdKey::CoreOptionAsAltCycleTitle.key(),
            "cmd.core.option_as_alt_cycle.title"
        );
        assert_eq!(
            AppCmdKey::CoreOptionAsAltCycleTitle.resolve(Locale::ZhCn),
            "切换 Option 作为 Alt 模式"
        );
    }
}
