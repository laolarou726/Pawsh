//! Bilingual (`en` & `zh-CN`) translation bundles for `pawsh.tabs` with 1:1 key parity.
//!
//! `I18nRegistry` automatically prefixes each entry key with `"{namespace}.{key}"`, so entries
//! under namespace `"tabs"` resolve as `"tabs.<key>"` and entries under `"cmd"` resolve as
//! `"cmd.<command_id>.{title,desc}"`.

use pawsh_core::{Locale, TranslationBundle};

pub const EN_ENTRIES: &[(&str, &str)] = &[
    // Settings tab & metadata
    ("settings.tab_label", "Tabs"),
    ("settings.section.hints", "Unfocused Tab Activity Hints"),
    ("settings.hints.title", "Update Hint Style"),
    (
        "settings.hints.subtitle",
        "Highlight unfocused tabs when a background session produces new output.",
    ),
    ("settings.hints.off", "Off"),
    ("settings.hints.dot", "Dot"),
    ("settings.hints.ring", "Ring"),
    ("settings.hints.badge", "Badge"),
    ("settings.section.behavior", "Tab Bar & Animations"),
    ("settings.animate_tabs.title", "Smooth Tab Animations"),
    (
        "settings.animate_tabs.subtitle",
        "Spring-animated tab reordering, pin transitions, and group collapse/expand (honors Reduce Motion).",
    ),
    ("settings.compact_pinned.title", "Compact Pinned Tabs"),
    (
        "settings.compact_pinned.subtitle",
        "Display pinned tabs as compact icon pills locked to the left of the tab strip.",
    ),
    (
        "settings.show_sidebar_btn.title",
        "Titlebar Tab Tree Button",
    ),
    (
        "settings.show_sidebar_btn.subtitle",
        "Show the Tabs & Groups tree sidebar toggle in the window titlebar.",
    ),
    (
        "settings.sidebar_default.title",
        "Open Tab Tree Sidebar on Launch",
    ),
    (
        "settings.sidebar_default.subtitle",
        "Start new windows with the left Tabs & Groups tree view expanded.",
    ),
    ("settings.section.watermark", "Default Session Watermark"),
    ("settings.watermark.opacity", "Default Opacity"),
    ("settings.watermark.scale", "Default Size"),
    ("settings.watermark.color", "Default Color"),
    ("settings.watermark.color_theme", "Theme"),
    ("settings.reset_defaults", "Reset Defaults"),
    // Colors
    ("color.blue", "Blue"),
    ("color.indigo", "Indigo"),
    ("color.violet", "Violet"),
    ("color.rose", "Rose"),
    ("color.amber", "Amber"),
    ("color.emerald", "Emerald"),
    ("color.cyan", "Cyan"),
    ("color.slate", "Slate"),
    // Tab context menu
    ("menu.rename", "Rename Tab…"),
    ("menu.reset_title", "Reset Auto Title"),
    ("menu.pin", "Pin Tab"),
    ("menu.unpin", "Unpin Tab"),
    ("menu.color", "Tab Color"),
    ("menu.clear_color", "Clear"),
    ("menu.custom_color", "Custom Hex…"),
    ("menu.watermark", "Session Watermark"),
    ("menu.watermark_enable", "Enable Watermark"),
    ("menu.watermark_disable", "Disable Watermark"),
    ("menu.watermark_configure", "Configure Watermark…"),
    ("menu.duplicate", "Duplicate Tab"),
    ("menu.detach_window", "Move Tab to New Window"),
    ("menu.reopen_closed", "Reopen Closed Tab"),
    ("menu.group", "Tab Group"),
    ("menu.new_group", "Add to New Group"),
    ("menu.remove_from_group", "Remove from Group"),
    ("menu.close", "Close Tab"),
    ("menu.close_others", "Close Other Tabs"),
    ("menu.close_right", "Close Tabs to the Right"),
    // Group context menu
    ("group.default_name", "Group {n}"),
    ("group.rename", "Rename Group…"),
    ("group.color", "Group Color"),
    ("group.collapse", "Collapse Group"),
    ("group.expand", "Expand Group"),
    ("group.ungroup_all", "Ungroup All Tabs"),
    ("group.close_group", "Close Group"),
    // Rename modal
    ("rename.tab_title", "Rename Tab"),
    ("rename.group_title", "Rename Tab Group"),
    ("rename.placeholder", "Enter a custom name…"),
    ("rename.custom_hex_title", "Custom Tab Color"),
    ("rename.custom_hex_placeholder", "#3B82F6"),
    ("rename.save", "Save"),
    ("rename.cancel", "Cancel"),
    ("rename.reset", "Reset Title"),
    // Watermark modal
    ("watermark.modal_title", "Session Watermark"),
    (
        "watermark.modal_subtitle",
        "Render a subtle non-interactive label behind this session's terminal output.",
    ),
    ("watermark.enabled_label", "Enable Watermark for Session"),
    ("watermark.text_label", "Watermark Text"),
    (
        "watermark.text_placeholder",
        "e.g. PROD-US-EAST or BUILD SERVER",
    ),
    ("watermark.color_label", "Tint Color"),
    ("watermark.opacity_label", "Opacity"),
    ("watermark.opacity_subtle", "Subtle"),
    ("watermark.opacity_default", "Default"),
    ("watermark.opacity_clear", "Clear"),
    ("watermark.opacity_bold", "Bold"),
    ("watermark.scale_label", "Text Scale"),
    ("watermark.preview_label", "Preview"),
    ("watermark.clear_override", "Clear Override"),
    // Sidebar tree view & titlebar tooltips
    ("sidebar.title", "Tabs & Groups"),
    ("sidebar.pinned", "Pinned"),
    ("sidebar.groups", "Groups"),
    ("sidebar.ungrouped", "Open Tabs"),
    ("sidebar.new_tab", "New Local Tab"),
    ("sidebar.new_group", "Group Active Tab"),
    ("sidebar.collapse_all", "Collapse All Groups"),
    ("sidebar.expand_all", "Expand All Groups"),
    ("sidebar.toggle_tooltip", "Toggle Tabs Tree Sidebar"),
    ("sidebar.view_tree", "Switch to Tree View"),
    ("sidebar.view_flat", "Switch to Flat List"),
    ("sidebar.unread_badge", "Updated"),
    ("tab.unread_tooltip", "New output in background"),
    ("tab.pinned_tooltip", "Pinned tab"),
];

pub const ZH_CN_ENTRIES: &[(&str, &str)] = &[
    // Settings tab & metadata
    ("settings.tab_label", "标签页"),
    ("settings.section.hints", "后台标签页更新提示"),
    ("settings.hints.title", "更新提示样式"),
    (
        "settings.hints.subtitle",
        "当未聚焦的标签页会话收到新输出时显示轻量视觉提示。",
    ),
    ("settings.hints.off", "关闭"),
    ("settings.hints.dot", "圆点"),
    ("settings.hints.ring", "光环"),
    ("settings.hints.badge", "徽章"),
    ("settings.section.behavior", "标签栏与动效"),
    ("settings.animate_tabs.title", "平滑标签页动画"),
    (
        "settings.animate_tabs.subtitle",
        "拖拽重排、固定切换及分组折叠时启用弹簧动画（自动遵循减弱动态效果）。",
    ),
    ("settings.compact_pinned.title", "紧凑固定标签页"),
    (
        "settings.compact_pinned.subtitle",
        "将固定标签页锁定在标签栏左侧并以紧凑图标胶囊呈现。",
    ),
    ("settings.show_sidebar_btn.title", "标题栏标签树按钮"),
    (
        "settings.show_sidebar_btn.subtitle",
        "在窗口标题栏左侧显示“标签与分组”树形侧边栏切换按钮。",
    ),
    ("settings.sidebar_default.title", "启动时展开标签树侧边栏"),
    (
        "settings.sidebar_default.subtitle",
        "新建窗口时默认展开左侧标签与分组树形视图。",
    ),
    ("settings.section.watermark", "默认会话水印"),
    ("settings.watermark.opacity", "默认不透明度"),
    ("settings.watermark.scale", "默认字号倍率"),
    ("settings.watermark.color", "默认着色"),
    ("settings.watermark.color_theme", "跟随主题"),
    ("settings.reset_defaults", "恢复默认"),
    // Colors
    ("color.blue", "蓝"),
    ("color.indigo", "靛"),
    ("color.violet", "紫"),
    ("color.rose", "玫红"),
    ("color.amber", "琥珀"),
    ("color.emerald", "翠绿"),
    ("color.cyan", "青"),
    ("color.slate", "岩灰"),
    // Tab context menu
    ("menu.rename", "重命名标签页…"),
    ("menu.reset_title", "恢复自动标题"),
    ("menu.pin", "固定标签页"),
    ("menu.unpin", "取消固定"),
    ("menu.color", "标签页颜色"),
    ("menu.clear_color", "清除"),
    ("menu.custom_color", "自定义色值…"),
    ("menu.watermark", "会话水印"),
    ("menu.watermark_enable", "开启水印"),
    ("menu.watermark_disable", "关闭水印"),
    ("menu.watermark_configure", "配置水印…"),
    ("menu.duplicate", "复制标签页"),
    ("menu.detach_window", "移至新窗口"),
    ("menu.reopen_closed", "重新打开已关闭的标签页"),
    ("menu.group", "标签分组"),
    ("menu.new_group", "添加到新分组"),
    ("menu.remove_from_group", "移出分组"),
    ("menu.close", "关闭标签页"),
    ("menu.close_others", "关闭其他标签页"),
    ("menu.close_right", "关闭右侧标签页"),
    // Group context menu
    ("group.default_name", "分组 {n}"),
    ("group.rename", "重命名分组…"),
    ("group.color", "分组颜色"),
    ("group.collapse", "折叠分组"),
    ("group.expand", "展开分组"),
    ("group.ungroup_all", "解散分组"),
    ("group.close_group", "关闭整个分组"),
    // Rename modal
    ("rename.tab_title", "重命名标签页"),
    ("rename.group_title", "重命名标签分组"),
    ("rename.placeholder", "输入自定义名称…"),
    ("rename.custom_hex_title", "自定义标签页颜色"),
    ("rename.custom_hex_placeholder", "#3B82F6"),
    ("rename.save", "保存"),
    ("rename.cancel", "取消"),
    ("rename.reset", "恢复默认标题"),
    // Watermark modal
    ("watermark.modal_title", "配置会话水印"),
    (
        "watermark.modal_subtitle",
        "在当前终端会话背景中渲染低干扰水印，便于区分不同环境与任务。",
    ),
    ("watermark.enabled_label", "为当前会话启用水印"),
    ("watermark.text_label", "水印文字"),
    ("watermark.text_placeholder", "例如：生产主库 或 构建服务器"),
    ("watermark.color_label", "着色"),
    ("watermark.opacity_label", "不透明度"),
    ("watermark.opacity_subtle", "微弱"),
    ("watermark.opacity_default", "默认"),
    ("watermark.opacity_clear", "清晰"),
    ("watermark.opacity_bold", "醒目"),
    ("watermark.scale_label", "字体倍率"),
    ("watermark.preview_label", "效果预览"),
    ("watermark.clear_override", "清除覆盖"),
    // Sidebar tree view & titlebar tooltips
    ("sidebar.title", "标签与分组"),
    ("sidebar.pinned", "已固定"),
    ("sidebar.groups", "分组"),
    ("sidebar.ungrouped", "打开的标签页"),
    ("sidebar.new_tab", "新建本地标签页"),
    ("sidebar.new_group", "将当前标签页分组"),
    ("sidebar.collapse_all", "折叠全部分组"),
    ("sidebar.expand_all", "展开全部分组"),
    ("sidebar.toggle_tooltip", "切换标签树侧边栏"),
    ("sidebar.view_tree", "切换为树形视图"),
    ("sidebar.view_flat", "切换为平铺列表"),
    ("sidebar.unread_badge", "有更新"),
    ("tab.unread_tooltip", "后台会话有新输出"),
    ("tab.pinned_tooltip", "已固定标签页"),
];

pub const CMD_EN_ENTRIES: &[(&str, &str)] = &[
    ("tabs.toggle_sidebar.title", "Toggle Tabs Tree Sidebar"),
    (
        "tabs.toggle_sidebar.desc",
        "Show or hide the collapsible Tabs & Groups tree sidebar",
    ),
    ("tabs.pin_active.title", "Pin or Unpin Active Tab"),
    (
        "tabs.pin_active.desc",
        "Pin the focused tab to the left zone or unpin it",
    ),
    ("tabs.rename_active.title", "Rename Active Tab"),
    (
        "tabs.rename_active.desc",
        "Set a custom display title for the focused tab",
    ),
    ("tabs.new_group_active.title", "Add Active Tab to New Group"),
    (
        "tabs.new_group_active.desc",
        "Create a colored Chrome-like tab group for the focused tab",
    ),
    (
        "tabs.toggle_watermark_active.title",
        "Toggle Session Watermark",
    ),
    (
        "tabs.toggle_watermark_active.desc",
        "Enable or disable the subtle background watermark for the focused session",
    ),
    ("tabs.reopen_closed.title", "Reopen Closed Tab"),
    (
        "tabs.reopen_closed.desc",
        "Restore the most recently closed terminal tab and its split layout",
    ),
    ("tabs.detach_to_window.title", "Move Tab to New Window"),
    (
        "tabs.detach_to_window.desc",
        "Tear off the active tab into an independent Pawsh window without terminating sessions",
    ),
    ("tabs.open_settings.title", "Open Tabs Settings"),
    (
        "tabs.open_settings.desc",
        "Configure tab update hints, animations, and default watermarks",
    ),
];

pub const CMD_ZH_CN_ENTRIES: &[(&str, &str)] = &[
    ("tabs.toggle_sidebar.title", "切换标签树侧边栏"),
    (
        "tabs.toggle_sidebar.desc",
        "显示或隐藏左侧可折叠的标签与分组树形侧边栏",
    ),
    ("tabs.pin_active.title", "固定或取消固定当前标签页"),
    (
        "tabs.pin_active.desc",
        "将当前聚焦标签页固定到标签栏左侧或取消固定",
    ),
    ("tabs.rename_active.title", "重命名当前标签页"),
    (
        "tabs.rename_active.desc",
        "为当前聚焦标签页设置自定义显示名称",
    ),
    ("tabs.new_group_active.title", "将当前标签页添加到新分组"),
    (
        "tabs.new_group_active.desc",
        "为当前聚焦标签页创建彩色标签分组",
    ),
    ("tabs.toggle_watermark_active.title", "切换当前会话水印"),
    (
        "tabs.toggle_watermark_active.desc",
        "为当前聚焦终端会话开启或关闭背景水印",
    ),
    ("tabs.reopen_closed.title", "重新打开已关闭的标签页"),
    (
        "tabs.reopen_closed.desc",
        "恢复最近关闭的终端标签页及其分屏布局",
    ),
    ("tabs.detach_to_window.title", "将标签页移至新窗口"),
    (
        "tabs.detach_to_window.desc",
        "在不中断终端会话的情况下将当前标签页拆分为独立窗口",
    ),
    ("tabs.open_settings.title", "打开标签页设置"),
    (
        "tabs.open_settings.desc",
        "配置后台更新提示、动效与默认会话水印",
    ),
];

pub const BUNDLES: &[TranslationBundle] = &[
    TranslationBundle::new("tabs", Locale::En, EN_ENTRIES),
    TranslationBundle::new("tabs", Locale::ZhCn, ZH_CN_ENTRIES),
    TranslationBundle::new("cmd", Locale::En, CMD_EN_ENTRIES),
    TranslationBundle::new("cmd", Locale::ZhCn, CMD_ZH_CN_ENTRIES),
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, PluginId};
    use std::collections::BTreeSet;

    #[test]
    fn en_and_zh_cn_translation_keys_match_strictly() {
        let en_keys: BTreeSet<&str> = EN_ENTRIES.iter().map(|(k, _)| *k).collect();
        let zh_keys: BTreeSet<&str> = ZH_CN_ENTRIES.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys.len(), EN_ENTRIES.len(), "duplicate EN keys");
        assert_eq!(zh_keys.len(), ZH_CN_ENTRIES.len(), "duplicate ZH keys");
        assert_eq!(en_keys, zh_keys, "EN and ZH-CN keys must match 1:1");

        let cmd_en: BTreeSet<&str> = CMD_EN_ENTRIES.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_ZH_CN_ENTRIES.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en, cmd_zh, "CMD EN and ZH-CN keys must match 1:1");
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

        reg.set_locale(Locale::ZhCn);
        let zh = reg.snapshot();
        assert_eq!(zh.t("tabs.settings.tab_label"), "标签页");
        assert_eq!(zh.t("cmd.tabs.toggle_sidebar.title"), "切换标签树侧边栏");
    }
}
