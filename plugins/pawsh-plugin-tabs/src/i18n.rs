//! Bilingual (`en` & `zh-CN`) translation bundles for `pawsh.tabs` with 1:1 key parity.
//!
//! `I18nRegistry` resolves entries under namespace `"tabs"` as `"tabs.<key>"` and entries
//! under `"cmd"` as `"cmd.<command_id>.{title,desc}"`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    pub catalog TabsKey (namespace = "tabs") {
        // Settings tab & metadata
        SettingsTabLabel => "settings.tab_label" {
            en: "Tabs",
            zh_cn: "标签页",
        },
        SettingsSectionHints => "settings.section.hints" {
            en: "Unfocused Tab Activity Hints",
            zh_cn: "后台标签页更新提示",
        },
        SettingsHintsTitle => "settings.hints.title" {
            en: "Update Hint Style",
            zh_cn: "更新提示样式",
        },
        SettingsHintsOff => "settings.hints.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        SettingsHintsDot => "settings.hints.dot" {
            en: "Dot",
            zh_cn: "圆点",
        },
        SettingsHintsRing => "settings.hints.ring" {
            en: "Ring",
            zh_cn: "光环",
        },
        SettingsHintsBadge => "settings.hints.badge" {
            en: "Badge",
            zh_cn: "徽章",
        },
        SettingsSectionBehavior => "settings.section.behavior" {
            en: "Tab Bar & Animations",
            zh_cn: "标签栏与动效",
        },
        SettingsActiveSessionsDisplayTitle => "settings.active_sessions_display.title" {
            en: "Active Sessions Location",
            zh_cn: "活动会话显示位置",
        },
        SettingsActiveSessionsTopTab => "settings.active_sessions_display.top_tab" {
            en: "Top Tab Bar",
            zh_cn: "顶部标签栏",
        },
        SettingsActiveSessionsLeftList => "settings.active_sessions_display.left_list" {
            en: "Left Sidebar",
            zh_cn: "左侧边栏",
        },
        SettingsActiveSessionsBoth => "settings.active_sessions_display.both" {
            en: "Both",
            zh_cn: "两者都显示",
        },
        SettingsAnimateTabsTitle => "settings.animate_tabs.title" {
            en: "Smooth Tab Animations",
            zh_cn: "平滑标签页动画",
        },
        SettingsCompactPinnedTitle => "settings.compact_pinned.title" {
            en: "Compact Pinned Tabs",
            zh_cn: "紧凑固定标签页",
        },
        SettingsShowSidebarBtnTitle => "settings.show_sidebar_btn.title" {
            en: "Titlebar Tab Tree Button",
            zh_cn: "标题栏标签树按钮",
        },
        SettingsSidebarDefaultTitle => "settings.sidebar_default.title" {
            en: "Open Tab Tree Sidebar on Launch",
            zh_cn: "启动时展开标签树侧边栏",
        },
        SettingsSectionWatermark => "settings.section.watermark" {
            en: "Default Session Watermark",
            zh_cn: "默认会话水印",
        },
        SettingsWatermarkOpacity => "settings.watermark.opacity" {
            en: "Default Opacity",
            zh_cn: "默认不透明度",
        },
        SettingsWatermarkScale => "settings.watermark.scale" {
            en: "Default Size",
            zh_cn: "默认字号倍率",
        },
        SettingsWatermarkColor => "settings.watermark.color" {
            en: "Default Color",
            zh_cn: "默认着色",
        },
        SettingsWatermarkColorTheme => "settings.watermark.color_theme" {
            en: "Theme",
            zh_cn: "跟随主题",
        },
        SettingsResetDefaults => "settings.reset_defaults" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },
        // Colors
        ColorBlue => "color.blue" {
            en: "Blue",
            zh_cn: "蓝",
        },
        ColorIndigo => "color.indigo" {
            en: "Indigo",
            zh_cn: "靛",
        },
        ColorViolet => "color.violet" {
            en: "Violet",
            zh_cn: "紫",
        },
        ColorRose => "color.rose" {
            en: "Rose",
            zh_cn: "玫红",
        },
        ColorAmber => "color.amber" {
            en: "Amber",
            zh_cn: "琥珀",
        },
        ColorEmerald => "color.emerald" {
            en: "Emerald",
            zh_cn: "翠绿",
        },
        ColorCyan => "color.cyan" {
            en: "Cyan",
            zh_cn: "青",
        },
        ColorSlate => "color.slate" {
            en: "Slate",
            zh_cn: "岩灰",
        },
        // Tab context menu
        MenuRename => "menu.rename" {
            en: "Rename Tab…",
            zh_cn: "重命名标签页…",
        },
        MenuResetTitle => "menu.reset_title" {
            en: "Reset Title",
            zh_cn: "恢复默认标题",
        },
        MenuPin => "menu.pin" {
            en: "Pin Tab",
            zh_cn: "固定标签页",
        },
        MenuUnpin => "menu.unpin" {
            en: "Unpin Tab",
            zh_cn: "取消固定",
        },
        MenuColor => "menu.color" {
            en: "Tab Color",
            zh_cn: "标签页颜色",
        },
        MenuClearColor => "menu.clear_color" {
            en: "Clear",
            zh_cn: "清除",
        },
        MenuCustomColor => "menu.custom_color" {
            en: "Custom Hex…",
            zh_cn: "自定义色值…",
        },
        MenuWatermark => "menu.watermark" {
            en: "Session Watermark",
            zh_cn: "会话水印",
        },
        MenuWatermarkEnable => "menu.watermark_enable" {
            en: "Enable Watermark",
            zh_cn: "开启水印",
        },
        MenuWatermarkDisable => "menu.watermark_disable" {
            en: "Disable Watermark",
            zh_cn: "关闭水印",
        },
        MenuWatermarkConfigure => "menu.watermark_configure" {
            en: "Configure Watermark…",
            zh_cn: "配置水印…",
        },
        MenuDuplicate => "menu.duplicate" {
            en: "Duplicate Tab",
            zh_cn: "复制标签页",
        },
        MenuDetachWindow => "menu.detach_window" {
            en: "Move Tab to New Window",
            zh_cn: "移至新窗口",
        },
        MenuMoveToWindow => "menu.move_to_window" (fn menu_move_to_window(title)) {
            en: "Move to Window: {title}",
            zh_cn: "移至窗口：{title}",
        },
        DragBadgeNewWindow => "drag.badge_new_window" {
            en: "↗ New Window",
            zh_cn: "↗ 新窗口",
        },
        DragBadgeMoveToWindow => "drag.badge_move_to_window" {
            en: "↘ Move Here",
            zh_cn: "↘ 移至此窗口",
        },
        MenuReopenClosed => "menu.reopen_closed" {
            en: "Reopen Closed Tab",
            zh_cn: "重新打开已关闭的标签页",
        },
        MenuGroup => "menu.group" {
            en: "Tab Group",
            zh_cn: "标签分组",
        },
        MenuNewGroup => "menu.new_group" {
            en: "Add to New Group",
            zh_cn: "添加到新分组",
        },
        MenuRemoveFromGroup => "menu.remove_from_group" {
            en: "Remove from Group",
            zh_cn: "移出分组",
        },
        MenuClose => "menu.close" {
            en: "Close Tab",
            zh_cn: "关闭标签页",
        },
        MenuCloseOthers => "menu.close_others" {
            en: "Close Other Tabs",
            zh_cn: "关闭其他标签页",
        },
        MenuCloseRight => "menu.close_right" {
            en: "Close Tabs to the Right",
            zh_cn: "关闭右侧标签页",
        },
        // Group context menu
        GroupDefaultName => "group.default_name" (fn group_default_name(n)) {
            en: "Group {n}",
            zh_cn: "分组 {n}",
        },
        GroupRename => "group.rename" {
            en: "Rename Group…",
            zh_cn: "重命名分组…",
        },
        GroupColor => "group.color" {
            en: "Group Color",
            zh_cn: "分组颜色",
        },
        GroupCollapse => "group.collapse" {
            en: "Collapse Group",
            zh_cn: "折叠分组",
        },
        GroupExpand => "group.expand" {
            en: "Expand Group",
            zh_cn: "展开分组",
        },
        GroupUngroupAll => "group.ungroup_all" {
            en: "Ungroup All Tabs",
            zh_cn: "解散分组",
        },
        GroupCloseGroup => "group.close_group" {
            en: "Close Group",
            zh_cn: "关闭整个分组",
        },
        // Rename modal
        RenameTabTitle => "rename.tab_title" {
            en: "Rename Tab",
            zh_cn: "重命名标签页",
        },
        RenameGroupTitle => "rename.group_title" {
            en: "Rename Tab Group",
            zh_cn: "重命名标签分组",
        },
        RenamePlaceholder => "rename.placeholder" {
            en: "Enter a custom name…",
            zh_cn: "输入自定义名称…",
        },
        RenameCustomHexTitle => "rename.custom_hex_title" {
            en: "Custom Tab Color",
            zh_cn: "自定义标签页颜色",
        },
        RenameCustomHexPlaceholder => "rename.custom_hex_placeholder" {
            en: "#3B82F6",
            zh_cn: "#3B82F6",
        },
        RenameSave => "rename.save" {
            en: "Save",
            zh_cn: "保存",
        },
        RenameCancel => "rename.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        RenameReset => "rename.reset" {
            en: "Reset Title",
            zh_cn: "恢复默认标题",
        },
        // Watermark modal
        WatermarkModalTitle => "watermark.modal_title" {
            en: "Session Watermark",
            zh_cn: "配置会话水印",
        },
        WatermarkEnabledLabel => "watermark.enabled_label" {
            en: "Enable Watermark for Session",
            zh_cn: "为当前会话启用水印",
        },
        WatermarkTextLabel => "watermark.text_label" {
            en: "Watermark Text",
            zh_cn: "水印文字",
        },
        WatermarkTextPlaceholder => "watermark.text_placeholder" {
            en: "e.g. PROD-US-EAST or BUILD SERVER",
            zh_cn: "例如：生产主库 或 构建服务器",
        },
        WatermarkColorLabel => "watermark.color_label" {
            en: "Tint Color",
            zh_cn: "着色",
        },
        WatermarkOpacityLabel => "watermark.opacity_label" {
            en: "Opacity",
            zh_cn: "不透明度",
        },
        WatermarkOpacitySubtle => "watermark.opacity_subtle" {
            en: "Subtle",
            zh_cn: "微弱",
        },
        WatermarkOpacityDefault => "watermark.opacity_default" {
            en: "Default",
            zh_cn: "默认",
        },
        WatermarkOpacityClear => "watermark.opacity_clear" {
            en: "Clear",
            zh_cn: "清晰",
        },
        WatermarkOpacityBold => "watermark.opacity_bold" {
            en: "Bold",
            zh_cn: "醒目",
        },
        WatermarkScaleLabel => "watermark.scale_label" {
            en: "Text Scale",
            zh_cn: "字体倍率",
        },
        WatermarkPreviewLabel => "watermark.preview_label" {
            en: "Preview",
            zh_cn: "效果预览",
        },
        WatermarkClearOverride => "watermark.clear_override" {
            en: "Clear Override",
            zh_cn: "清除覆盖",
        },
        // Sidebar tree view & titlebar tooltips
        SidebarTitle => "sidebar.title" {
            en: "Tabs & Groups",
            zh_cn: "标签与分组",
        },
        SidebarPinned => "sidebar.pinned" {
            en: "Pinned",
            zh_cn: "已固定",
        },
        SidebarGroups => "sidebar.groups" {
            en: "Groups",
            zh_cn: "分组",
        },
        SidebarUngrouped => "sidebar.ungrouped" {
            en: "Open Tabs",
            zh_cn: "打开的标签页",
        },
        SidebarNewTab => "sidebar.new_tab" {
            en: "New Local Tab",
            zh_cn: "新建本地标签页",
        },
        SidebarNewGroup => "sidebar.new_group" {
            en: "Group Active Tab",
            zh_cn: "将当前标签页分组",
        },
        SidebarCollapseAll => "sidebar.collapse_all" {
            en: "Collapse All Groups",
            zh_cn: "折叠全部分组",
        },
        SidebarExpandAll => "sidebar.expand_all" {
            en: "Expand All Groups",
            zh_cn: "展开全部分组",
        },
        SidebarToggleTooltip => "sidebar.toggle_tooltip" {
            en: "Toggle Tabs Tree Sidebar",
            zh_cn: "切换标签树侧边栏",
        },
        TitlebarSidebarLabel => "titlebar.sidebar_label" {
            en: "Tab Tree",
            zh_cn: "标签树",
        },
        SidebarViewTree => "sidebar.view_tree" {
            en: "Switch to Tree View",
            zh_cn: "切换为树形视图",
        },
        SidebarViewFlat => "sidebar.view_flat" {
            en: "Switch to Flat List",
            zh_cn: "切换为平铺列表",
        },
        SidebarUnreadBadge => "sidebar.unread_badge" {
            en: "Updated",
            zh_cn: "有更新",
        },
        TabUnreadTooltip => "tab.unread_tooltip" {
            en: "New output in background",
            zh_cn: "后台会话有新输出",
        },
        TabPinnedTooltip => "tab.pinned_tooltip" {
            en: "Pinned tab",
            zh_cn: "已固定标签页",
        },
        SidebarLaunchConfigs => "sidebar.launch_configs" {
            en: "Launch Configs",
            zh_cn: "启动配置",
        },
        SidebarSaveLayout => "sidebar.save_layout" {
            en: "Save Current Layout",
            zh_cn: "保存当前布局",
        },
        SidebarManageLaunchConfigs => "sidebar.manage_launch_configs" {
            en: "Manage Launch Configs",
            zh_cn: "管理启动配置",
        },
        SidebarLaunchConfigRun => "sidebar.launch_config.run" {
            en: "Open launch config",
            zh_cn: "打开启动配置",
        },
        SidebarLaunchConfigDelete => "sidebar.launch_config.delete" {
            en: "Delete launch config",
            zh_cn: "删除启动配置",
        },
        SidebarLaunchConfigTrusted => "sidebar.launch_config.trusted" {
            en: "Trusted",
            zh_cn: "已信任",
        },
        SidebarLaunchConfigUntrusted => "sidebar.launch_config.untrusted" {
            en: "Untrusted",
            zh_cn: "未信任",
        },
        SidebarLaunchConfigRevokeTrust => "sidebar.launch_config.revoke_trust" {
            en: "Revoke workspace trust",
            zh_cn: "撤销工作区信任",
        },
        SidebarLaunchConfigRepo => "sidebar.launch_config.repo" {
            en: "Project",
            zh_cn: "项目",
        },
    }
}

pawsh_core::define_catalog! {
    pub catalog TabsCmdKey (namespace = "cmd") {
        ToggleSidebarTitle => "tabs.toggle_sidebar.title" {
            en: "Toggle Tabs Tree Sidebar",
            zh_cn: "切换标签树侧边栏",
        },
        ToggleSidebarDesc => "tabs.toggle_sidebar.desc" {
            en: "Show or hide the tabs sidebar",
            zh_cn: "显示或隐藏标签侧边栏",
        },
        PinActiveTitle => "tabs.pin_active.title" {
            en: "Pin or Unpin Active Tab",
            zh_cn: "固定或取消固定当前标签页",
        },
        PinActiveDesc => "tabs.pin_active.desc" {
            en: "Pin the focused tab to the left zone or unpin it",
            zh_cn: "将当前聚焦标签页固定到标签栏左侧或取消固定",
        },
        RenameActiveTitle => "tabs.rename_active.title" {
            en: "Rename Active Tab",
            zh_cn: "重命名当前标签页",
        },
        RenameActiveDesc => "tabs.rename_active.desc" {
            en: "Set a custom display title for the focused tab",
            zh_cn: "为当前聚焦标签页设置自定义显示名称",
        },
        NewGroupActiveTitle => "tabs.new_group_active.title" {
            en: "Add Active Tab to New Group",
            zh_cn: "将当前标签页添加到新分组",
        },
        NewGroupActiveDesc => "tabs.new_group_active.desc" {
            en: "Create a tab group for the active tab",
            zh_cn: "为当前标签页创建分组",
        },
        ToggleWatermarkActiveTitle => "tabs.toggle_watermark_active.title" {
            en: "Toggle Session Watermark",
            zh_cn: "切换当前会话水印",
        },
        ToggleWatermarkActiveDesc => "tabs.toggle_watermark_active.desc" {
            en: "Show or hide the session watermark",
            zh_cn: "显示或隐藏当前会话水印",
        },
        ReopenClosedTitle => "tabs.reopen_closed.title" {
            en: "Reopen Closed Tab",
            zh_cn: "重新打开已关闭的标签页",
        },
        ReopenClosedDesc => "tabs.reopen_closed.desc" {
            en: "Restore the most recently closed tab",
            zh_cn: "恢复最近关闭的标签页",
        },
        DetachToWindowTitle => "tabs.detach_to_window.title" {
            en: "Move Tab to New Window",
            zh_cn: "将标签页移至新窗口",
        },
        DetachToWindowDesc => "tabs.detach_to_window.desc" {
            en: "Move the active tab to a new window",
            zh_cn: "将当前标签页移至新窗口",
        },
        OpenSettingsTitle => "tabs.open_settings.title" {
            en: "Open Tabs Settings",
            zh_cn: "打开标签页设置",
        },
        OpenSettingsDesc => "tabs.open_settings.desc" {
            en: "Configure tab update hints, animations, and default watermarks",
            zh_cn: "配置后台更新提示、动效与默认会话水印",
        },
    }
}

pub const EN_ENTRIES: &[(&str, &str)] = TabsKey::BUNDLE_EN.entries;
pub const ZH_CN_ENTRIES: &[(&str, &str)] = TabsKey::BUNDLE_ZH_CN.entries;
pub const CMD_EN_ENTRIES: &[(&str, &str)] = TabsCmdKey::BUNDLE_EN.entries;
pub const CMD_ZH_CN_ENTRIES: &[(&str, &str)] = TabsCmdKey::BUNDLE_ZH_CN.entries;

pub const BUNDLES: &[TranslationBundle] = &[
    TabsKey::BUNDLE_EN,
    TabsKey::BUNDLE_ZH_CN,
    TabsCmdKey::BUNDLE_EN,
    TabsCmdKey::BUNDLE_ZH_CN,
];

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
