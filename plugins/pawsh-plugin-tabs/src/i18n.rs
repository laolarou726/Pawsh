//! Bilingual (`en` & `zh-CN`) translation bundles for `pawsh.tabs` with 1:1 key parity.
//!
//! `I18nRegistry` resolves entries under namespace `"tabs"` as `"tabs.<key>"` and entries
//! under `"cmd"` as `"cmd.<command_id>.{title,desc}"`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    pub catalog TabsKey (namespace = "tabs", catalog = "tabs") {
        // Settings tab & metadata
        SettingsTabLabel => "settings.tab_label",
        SettingsSectionHints => "settings.section.hints",
        SettingsHintsTitle => "settings.hints.title",
        SettingsHintsOff => "settings.hints.off",
        SettingsHintsDot => "settings.hints.dot",
        SettingsHintsRing => "settings.hints.ring",
        SettingsHintsBadge => "settings.hints.badge",
        SettingsSectionBehavior => "settings.section.behavior",
        SettingsActiveSessionsDisplayTitle => "settings.active_sessions_display.title",
        SettingsActiveSessionsTopTab => "settings.active_sessions_display.top_tab",
        SettingsActiveSessionsLeftList => "settings.active_sessions_display.left_list",
        SettingsActiveSessionsBoth => "settings.active_sessions_display.both",
        SettingsAnimateTabsTitle => "settings.animate_tabs.title",
        SettingsCompactPinnedTitle => "settings.compact_pinned.title",
        SettingsShowSidebarBtnTitle => "settings.show_sidebar_btn.title",
        SettingsSidebarDefaultTitle => "settings.sidebar_default.title",
        SettingsSectionWatermark => "settings.section.watermark",
        SettingsWatermarkOpacity => "settings.watermark.opacity",
        SettingsWatermarkScale => "settings.watermark.scale",
        SettingsWatermarkColor => "settings.watermark.color",
        SettingsWatermarkColorTheme => "settings.watermark.color_theme",
        SettingsResetDefaults => "settings.reset_defaults",

        // Colors
        ColorBlue => "color.blue",
        ColorIndigo => "color.indigo",
        ColorViolet => "color.violet",
        ColorRose => "color.rose",
        ColorAmber => "color.amber",
        ColorEmerald => "color.emerald",
        ColorCyan => "color.cyan",
        ColorSlate => "color.slate",

        // Tab context menu
        MenuRename => "menu.rename",
        MenuResetTitle => "menu.reset_title",
        MenuPin => "menu.pin",
        MenuUnpin => "menu.unpin",
        MenuColor => "menu.color",
        MenuClearColor => "menu.clear_color",
        MenuCustomColor => "menu.custom_color",
        MenuWatermark => "menu.watermark",
        MenuWatermarkEnable => "menu.watermark_enable",
        MenuWatermarkDisable => "menu.watermark_disable",
        MenuWatermarkConfigure => "menu.watermark_configure",
        MenuDuplicate => "menu.duplicate",
        MenuDetachWindow => "menu.detach_window",
        MenuMoveToWindow => "menu.move_to_window" (fn menu_move_to_window(title)),
        DragBadgeNewWindow => "drag.badge_new_window",
        DragBadgeMoveToWindow => "drag.badge_move_to_window",
        MenuReopenClosed => "menu.reopen_closed",
        MenuGroup => "menu.group",
        MenuNewGroup => "menu.new_group",
        MenuRemoveFromGroup => "menu.remove_from_group",
        MenuClose => "menu.close",
        MenuCloseOthers => "menu.close_others",
        MenuCloseRight => "menu.close_right",

        // Group context menu
        GroupDefaultName => "group.default_name" (fn group_default_name(n)),
        GroupRename => "group.rename",
        GroupColor => "group.color",
        GroupCollapse => "group.collapse",
        GroupExpand => "group.expand",
        GroupUngroupAll => "group.ungroup_all",
        GroupCloseGroup => "group.close_group",

        // Rename modal
        RenameTabTitle => "rename.tab_title",
        RenameGroupTitle => "rename.group_title",
        RenamePlaceholder => "rename.placeholder",
        RenameCustomHexTitle => "rename.custom_hex_title",
        RenameCustomHexPlaceholder => "rename.custom_hex_placeholder",
        RenameSave => "rename.save",
        RenameCancel => "rename.cancel",
        RenameReset => "rename.reset",

        // Watermark modal
        WatermarkModalTitle => "watermark.modal_title",
        WatermarkEnabledLabel => "watermark.enabled_label",
        WatermarkTextLabel => "watermark.text_label",
        WatermarkTextPlaceholder => "watermark.text_placeholder",
        WatermarkColorLabel => "watermark.color_label",
        WatermarkOpacityLabel => "watermark.opacity_label",
        WatermarkOpacitySubtle => "watermark.opacity_subtle",
        WatermarkOpacityDefault => "watermark.opacity_default",
        WatermarkOpacityClear => "watermark.opacity_clear",
        WatermarkOpacityBold => "watermark.opacity_bold",
        WatermarkScaleLabel => "watermark.scale_label",
        WatermarkPreviewLabel => "watermark.preview_label",
        WatermarkClearOverride => "watermark.clear_override",

        // Sidebar tree view & titlebar tooltips
        SidebarTitle => "sidebar.title",
        SidebarPinned => "sidebar.pinned",
        SidebarGroups => "sidebar.groups",
        SidebarUngrouped => "sidebar.ungrouped",
        SidebarNewTab => "sidebar.new_tab",
        SidebarNewGroup => "sidebar.new_group",
        SidebarCollapseAll => "sidebar.collapse_all",
        SidebarExpandAll => "sidebar.expand_all",
        SidebarToggleTooltip => "sidebar.toggle_tooltip",
        TitlebarSidebarLabel => "titlebar.sidebar_label",
        SidebarViewTree => "sidebar.view_tree",
        SidebarViewFlat => "sidebar.view_flat",
        SidebarUnreadBadge => "sidebar.unread_badge",
        TabUnreadTooltip => "tab.unread_tooltip",
        TabPinnedTooltip => "tab.pinned_tooltip",
        SidebarLaunchConfigs => "sidebar.launch_configs",
        SidebarSaveLayout => "sidebar.save_layout",
        SidebarManageLaunchConfigs => "sidebar.manage_launch_configs",
        SidebarLaunchConfigRun => "sidebar.launch_config.run",
        SidebarLaunchConfigDelete => "sidebar.launch_config.delete",
        SidebarLaunchConfigTrusted => "sidebar.launch_config.trusted",
        SidebarLaunchConfigUntrusted => "sidebar.launch_config.untrusted",
        SidebarLaunchConfigRevokeTrust => "sidebar.launch_config.revoke_trust",
        SidebarLaunchConfigRepo => "sidebar.launch_config.repo",
    }
}

pawsh_core::define_catalog! {
    pub catalog TabsCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleSidebarTitle => "tabs.toggle_sidebar.title",
        ToggleSidebarDesc => "tabs.toggle_sidebar.desc",
        PinActiveTitle => "tabs.pin_active.title",
        PinActiveDesc => "tabs.pin_active.desc",
        RenameActiveTitle => "tabs.rename_active.title",
        RenameActiveDesc => "tabs.rename_active.desc",
        NewGroupActiveTitle => "tabs.new_group_active.title",
        NewGroupActiveDesc => "tabs.new_group_active.desc",
        ToggleWatermarkActiveTitle => "tabs.toggle_watermark_active.title",
        ToggleWatermarkActiveDesc => "tabs.toggle_watermark_active.desc",
        ReopenClosedTitle => "tabs.reopen_closed.title",
        ReopenClosedDesc => "tabs.reopen_closed.desc",
        DetachToWindowTitle => "tabs.detach_to_window.title",
        DetachToWindowDesc => "tabs.detach_to_window.desc",
        OpenSettingsTitle => "tabs.open_settings.title",
        OpenSettingsDesc => "tabs.open_settings.desc",
    }
}

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(TabsKey::BUNDLES, TabsCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, Locale, PluginId};

    #[test]
    fn tabs_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(TabsKey);
        pawsh_core::assert_catalog_valid!(TabsCmdKey);
    }

    #[test]
    fn registry_resolves_namespaced_tabs_and_command_keys() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::from(crate::PLUGIN_ID), BUNDLES);
        let en = reg.snapshot();
        assert_eq!(en.t("tabs.settings.tab_label"), "Tabs");
        assert_eq!(
            en.t("cmd.tabs.toggle_sidebar.title"),
            "Toggle Tabs Tree Sidebar"
        );
        assert_eq!(en.fmt(TabsKey::group_default_name(3u64)), "Group 3");

        reg.set_locale(Locale::ZhCn);
        let zh = reg.snapshot();
        assert_eq!(zh.t("tabs.settings.tab_label"), "标签页");
        assert_eq!(zh.t("cmd.tabs.toggle_sidebar.title"), "切换标签树侧边栏");
        assert_eq!(zh.fmt(TabsKey::group_default_name(3u64)), "分组 3");
    }
}
