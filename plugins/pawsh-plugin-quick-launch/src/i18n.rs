//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.quick_launch`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI & OS right-click menu translation keys for `pawsh.quick_launch` (`quick_launch.*`).
    pub catalog QuickLaunchKey (namespace = "quick_launch", catalog = "quick_launch") {
        PluginName => "plugin.name",
        PluginDescription => "plugin.description",
        TabTitle => "tab.title",

        // OS Right-Click Menu Labels
        OsCategoryPinned => "os.category.pinned",
        OsCategoryRecent => "os.category.recent",
        OsCategoryLaunchConfigs => "os.category.launch_configs",
        OsLaunchConfigDesc => "os.launch_config.desc" (fn os_launch_config_desc(name, tabs, panes)),
        OsLaunchConfigDescWithSummary => "os.launch_config.desc_with_summary" (fn os_launch_config_desc_with_summary(desc, tabs, panes)),
        OsTaskNewWindow => "os.task.new_window",
        OsTaskNewWindowDesc => "os.task.new_window_desc",
        OsTaskNewTab => "os.task.new_tab",
        OsTaskNewTabDesc => "os.task.new_tab_desc",
        OsTaskClearHistory => "os.task.clear_history",

        // Settings Tab Sections & Controls
        SettingsSubBehaviorTitle => "settings.sub.behavior.title",
        SettingsSubBehaviorDesc => "settings.sub.behavior.desc",
        SettingsSubListsTitle => "settings.sub.lists.title",
        SettingsSubListsDesc => "settings.sub.lists.desc",
        SettingsOverviewOn => "settings.overview.on",
        SettingsOverviewOff => "settings.overview.off",
        SettingsOverviewSources => "settings.overview.sources" (fn settings_overview_sources(active, total)),
        SettingsOverviewConfigs => "settings.overview.configs" (fn settings_overview_configs(count)),
        SettingsOverviewPinnedRecent => "settings.overview.pinned_recent" (fn settings_overview_pinned_recent(pinned, recent)),
        SettingsSectionGeneral => "settings.section.general",
        SettingsEnabledTitle => "settings.enabled.title",
        SettingsEnabledSubtitle => "settings.enabled.subtitle",
        SettingsPlatformWindows => "settings.platform.windows",
        SettingsPlatformMacos => "settings.platform.macos",
        SettingsPlatformLinux => "settings.platform.linux",
        SettingsPlatformFlatpakHint => "settings.platform.flatpak_hint",
        SettingsSectionBehavior => "settings.section.behavior",
        SettingsOpenBehaviorTitle => "settings.open_behavior.title",
        SettingsOpenBehaviorReuse => "settings.open_behavior.reuse",
        SettingsOpenBehaviorNewWindow => "settings.open_behavior.new_window",
        SettingsMaxItemsTitle => "settings.max_items.title",
        SettingsQuickTasksTitle => "settings.quick_tasks.title",
        SettingsShowLaunchConfigsTitle => "settings.show_launch_configs.title",
        SettingsSectionLaunchConfigs => "settings.section.launch_configs",
        SettingsLaunchConfigsEmpty => "settings.launch_configs.empty",
        SettingsLaunchConfigsSaveCurrent => "settings.launch_configs.save_current",
        SettingsLaunchConfigsOpenTooltip => "settings.launch_configs.open_tooltip",
        SettingsLaunchConfigsRepoBadge => "settings.launch_configs.repo_badge",
        SettingsLaunchConfigsTrustedBadge => "settings.launch_configs.trusted_badge",
        SettingsLaunchConfigsUntrustedBadge => "settings.launch_configs.untrusted_badge",
        SettingsLaunchConfigsTabsMeta => "settings.launch_configs.tabs_meta" (fn settings_launch_configs_tabs_meta(tabs, panes)),
        SettingsSectionSources => "settings.section.sources",
        SettingsTrackLocalTitle => "settings.track.local.title",
        SettingsTrackSshTitle => "settings.track.ssh.title",
        SettingsTrackOtherTitle => "settings.track.other.title",
        SettingsSectionHistory => "settings.section.history",
        SettingsHistoryCount => "settings.history.count" (fn settings_history_count(count)),
        SettingsHistoryEmptyTitle => "settings.history.empty.title",
        SettingsHistoryPinnedBadge => "settings.history.pinned",
        SettingsHistoryOpenTooltip => "settings.history.open_tooltip",
        SettingsHistoryPinTooltip => "settings.history.pin_tooltip",
        SettingsHistoryUnpinTooltip => "settings.history.unpin_tooltip",
        SettingsHistoryRemoveTooltip => "settings.history.remove_tooltip",
        SettingsHistoryClear => "settings.history.clear",
        SettingsSyncNow => "settings.sync_now",
        SettingsSyncedBadge => "settings.synced_badge",
        SettingsReset => "settings.reset",
    }
}

/// Combined English (`en`) and Simplified Chinese (`zh-CN`) bundles for `pawsh.quick_launch`.
pub const BUNDLES: &[TranslationBundle] = QuickLaunchKey::BUNDLES;
