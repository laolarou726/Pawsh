//! Compile-time checked Core Command Palette translation catalog (`cmd.*` namespace).
//!
//! Covers all built-in Core commands (`cmd.core.*.{title,desc}`) and both canonical category
//! labels (`cmd.category.{terminal,preferences,view,window}`) and legacy `cmd.cat.*` aliases.

const OPEN_ABOUT_DESC_EN: &str = if cfg!(target_os = "linux") {
    "View Pawsh version, build details, and license"
} else {
    "View Pawsh version, build details, license, and update settings"
};

const OPEN_ABOUT_DESC_ZH_CN: &str = if cfg!(target_os = "linux") {
    "查看 Pawsh 版本、构建详情与开源协议"
} else {
    "查看 Pawsh 版本、构建详情、开源协议与更新设置"
};

pawsh_core::define_catalog! {
    /// Typed Core Command Palette translation keys under namespace `"cmd"`.
    pub catalog AppCmdKey (namespace = "cmd") {
        CoreNewTabTitle => "core.new_tab.title" {
            en: "New Local Terminal Tab",
            zh_cn: "新建本地终端标签页",
        },
        CoreNewTabDesc => "core.new_tab.desc" {
            en: "Open a fresh local shell tab",
            zh_cn: "打开一个新的本地 Shell 标签页",
        },
        CoreToggleLocalProfilesTitle => "core.toggle_local_profiles.title" {
            en: "Choose Terminal Profile…",
            zh_cn: "选择终端配置文件…",
        },
        CoreToggleLocalProfilesDesc => "core.toggle_local_profiles.desc" {
            en: "Open the local terminal profile switcher dropdown",
            zh_cn: "打开本地终端配置文件下拉菜单",
        },
        CoreRefreshLocalProfilesTitle => "core.refresh_local_profiles.title" {
            en: "Refresh Local Terminal Profiles",
            zh_cn: "刷新本地终端配置文件",
        },
        CoreRefreshLocalProfilesDesc => "core.refresh_local_profiles.desc" {
            en: "Re-scan Windows Terminal settings, Visual Studio, and WSL distributions",
            zh_cn: "重新扫描 Windows Terminal 设置、Visual Studio 与 WSL 发行版",
        },
        CoreOpenFolderTitle => "core.open_folder.title" {
            en: "Open Folder in New Tab…",
            zh_cn: "在新标签页中打开文件夹…",
        },
        CoreOpenFolderDesc => "core.open_folder.desc" {
            en: "Choose a local workspace folder to open in a new terminal tab",
            zh_cn: "选择一个本地工作区文件夹并在新终端标签页中打开",
        },
        CoreNewWindowTitle => "core.new_window.title" {
            en: "New Window",
            zh_cn: "新建窗口",
        },
        CoreNewWindowDesc => "core.new_window.desc" {
            en: "Open a fresh Pawsh terminal window",
            zh_cn: "打开一个新的 Pawsh 终端窗口",
        },
        CoreCloseTabTitle => "core.close_tab.title" {
            en: "Close Current Tab",
            zh_cn: "关闭当前标签页",
        },
        CoreCloseTabDesc => "core.close_tab.desc" {
            en: "Close the active terminal tab",
            zh_cn: "关闭当前活动的终端标签页",
        },
        CoreToggleSettingsTitle => "core.toggle_settings.title" {
            en: "Open Preferences",
            zh_cn: "打开偏好设置",
        },
        CoreToggleSettingsDesc => "core.toggle_settings.desc" {
            en: "Configure language, typography, cursor, logging, scrollback, and plugins",
            zh_cn: "配置语言、字体、光标、日志、回滚行数与插件",
        },
        CoreOpenPluginsTitle => "core.open_plugins.title" {
            en: "Manage Plugins",
            zh_cn: "管理插件",
        },
        CoreOpenPluginsDesc => "core.open_plugins.desc" {
            en: "Enable or disable individual Pawsh plugins live",
            zh_cn: "实时启用或禁用单个 Pawsh 插件",
        },
        CoreOpenLogsTitle => "core.open_logs.title" {
            en: "Open Logs Folder",
            zh_cn: "打开日志目录",
        },
        CoreOpenLogsDesc => "core.open_logs.desc" {
            en: "Reveal Pawsh rotating application log files in your file manager",
            zh_cn: "在文件管理器中显示 Pawsh 滚动应用日志文件",
        },
        CoreOpenOobeTitle => "core.open_oobe.title" {
            en: "Run Setup Wizard…",
            zh_cn: "运行初始设置向导…",
        },
        CoreOpenOobeDesc => "core.open_oobe.desc" {
            en: "Launch the guided language, theme, color, and plugin setup wizard",
            zh_cn: "启动语言、主题配色与插件组合的引导式初始设置向导",
        },
        CoreCheckUpdatesTitle => "core.check_updates.title" {
            en: "Check for Updates…",
            zh_cn: "检查更新…",
        },
        CoreCheckUpdatesDesc => "core.check_updates.desc" {
            en: "Check GitHub Releases for a newer version of Pawsh",
            zh_cn: "从 GitHub Releases 检查 Pawsh 是否有新版本",
        },
        CoreOpenAboutTitle => "core.open_about.title" {
            en: "About Pawsh",
            zh_cn: "关于 Pawsh",
        },
        CoreOpenAboutDesc => "core.open_about.desc" {
            en: OPEN_ABOUT_DESC_EN,
            zh_cn: OPEN_ABOUT_DESC_ZH_CN,
        },
        CoreClearScrollbackTitle => "core.clear_scrollback.title" {
            en: "Clear Scrollback",
            zh_cn: "清空回滚缓冲区",
        },
        CoreClearScrollbackDesc => "core.clear_scrollback.desc" {
            en: "Clear scrollback history in the focused terminal",
            zh_cn: "清空当前焦点终端的历史回滚输出",
        },
        CoreCopySelectionTitle => "core.copy_selection.title" {
            en: "Copy Selection",
            zh_cn: "复制选中文本",
        },
        CoreCopySelectionDesc => "core.copy_selection.desc" {
            en: "Copy selected text from the focused terminal to the clipboard",
            zh_cn: "将当前焦点终端中选中的文本复制到剪贴板",
        },
        CorePasteClipboardTitle => "core.paste_clipboard.title" {
            en: "Paste Clipboard",
            zh_cn: "粘贴剪贴板内容",
        },
        CorePasteClipboardDesc => "core.paste_clipboard.desc" {
            en: "Paste clipboard text into the focused terminal",
            zh_cn: "将剪贴板中的文本粘贴到当前焦点终端",
        },
        CoreSelectAllTitle => "core.select_all.title" {
            en: "Select All",
            zh_cn: "全选终端内容",
        },
        CoreSelectAllDesc => "core.select_all.desc" {
            en: "Select all visible and scrollback lines in the focused terminal",
            zh_cn: "选中当前焦点终端的全部可见与回滚历史文本",
        },
        CoreFontZoomInTitle => "core.font_zoom_in.title" {
            en: "Zoom In Font",
            zh_cn: "放大字体",
        },
        CoreFontZoomInDesc => "core.font_zoom_in.desc" {
            en: "Increase terminal font size",
            zh_cn: "增大终端字体大小",
        },
        CoreFontZoomOutTitle => "core.font_zoom_out.title" {
            en: "Zoom Out Font",
            zh_cn: "缩小字体",
        },
        CoreFontZoomOutDesc => "core.font_zoom_out.desc" {
            en: "Decrease terminal font size",
            zh_cn: "减小终端字体大小",
        },
        CoreFontZoomResetTitle => "core.font_zoom_reset.title" {
            en: "Reset Font Zoom",
            zh_cn: "重置字体缩放",
        },
        CoreFontZoomResetDesc => "core.font_zoom_reset.desc" {
            en: "Restore baseline terminal font size",
            zh_cn: "恢复默认基准终端字体大小",
        },
        CoreNextTabTitle => "core.next_tab.title" {
            en: "Next Tab",
            zh_cn: "下一个标签页",
        },
        CoreNextTabDesc => "core.next_tab.desc" {
            en: "Switch to the next workspace tab",
            zh_cn: "切换到下一个工作区标签页",
        },
        CorePrevTabTitle => "core.prev_tab.title" {
            en: "Previous Tab",
            zh_cn: "上一个标签页",
        },
        CorePrevTabDesc => "core.prev_tab.desc" {
            en: "Switch to the previous workspace tab",
            zh_cn: "切换到上一个工作区标签页",
        },
        CoreSelectTab1To9Title => "core.select_tab_1_9.title" {
            en: "Switch to Tab 1–9",
            zh_cn: "切换到标签页 1–9",
        },
        CoreSelectTab1To9Desc => "core.select_tab_1_9.desc" {
            en: "Jump directly to workspace tab 1 through 9",
            zh_cn: "直接跳转到第 1 至第 9 个工作区标签页",
        },
        CoreScrollPageUpTitle => "core.scroll_page_up.title" {
            en: "Scroll Page Up",
            zh_cn: "向上翻页",
        },
        CoreScrollPageUpDesc => "core.scroll_page_up.desc" {
            en: "Scroll terminal scrollback up by one page",
            zh_cn: "将终端回滚缓冲区向上滚动一页",
        },
        CoreScrollPageDownTitle => "core.scroll_page_down.title" {
            en: "Scroll Page Down",
            zh_cn: "向下翻页",
        },
        CoreScrollPageDownDesc => "core.scroll_page_down.desc" {
            en: "Scroll terminal scrollback down by one page",
            zh_cn: "将终端回滚缓冲区向下滚动一页",
        },
        CoreScrollToBottomTitle => "core.scroll_to_bottom.title" {
            en: "Scroll to Bottom",
            zh_cn: "滚动到底部",
        },
        CoreScrollToBottomDesc => "core.scroll_to_bottom.desc" {
            en: "Jump terminal viewport back to the live bottom line",
            zh_cn: "将终端视口跳转回最新输出底部",
        },
        CoreQuitTitle => "core.quit.title" {
            en: "Quit Pawsh",
            zh_cn: "退出 Pawsh",
        },
        CoreQuitDesc => "core.quit.desc" {
            en: "Close all windows and exit Pawsh",
            zh_cn: "关闭所有窗口并退出 Pawsh",
        },
        CoreReopenClosedTabTitle => "core.reopen_closed_tab.title" {
            en: "Reopen Closed Tab",
            zh_cn: "重新打开已关闭的标签页",
        },
        CoreReopenClosedTabDesc => "core.reopen_closed_tab.desc" {
            en: "Restore the most recently closed tab with its split layout and working directory",
            zh_cn: "恢复最近关闭的标签页及其分屏布局和工作目录",
        },
        CoreOpenKeybindingsTitle => "core.open_keybindings.title" {
            en: "Edit Keybindings…",
            zh_cn: "编辑快捷键…",
        },
        CoreOpenKeybindingsDesc => "core.open_keybindings.desc" {
            en: "Customize keyboard shortcuts and resolve conflicts",
            zh_cn: "自定义键盘快捷键并排查按键冲突",
        },
        CoreToggleAlwaysOnTopTitle => "core.toggle_always_on_top.title" {
            en: "Toggle Always on Top",
            zh_cn: "切换窗口置顶",
        },
        CoreToggleAlwaysOnTopDesc => "core.toggle_always_on_top.desc" {
            en: "Pin or unpin the current Pawsh window above other windows",
            zh_cn: "将当前 Pawsh 窗口置顶或取消置顶",
        },
        CoreToggleQuakeWindowTitle => "core.toggle_quake_window.title" {
            en: "Toggle Quake Visor Window",
            zh_cn: "切换 Quake 下拉终端",
        },
        CoreToggleQuakeWindowDesc => "core.toggle_quake_window.desc" {
            en: "Show or hide the Quake edge-docked drop-down terminal window",
            zh_cn: "显示或隐藏停靠在屏幕边缘的 Quake 下拉终端窗口",
        },
        CoreMinimizeToTrayTitle => "core.minimize_to_tray.title" {
            en: "Minimize to System Tray",
            zh_cn: "最小化到系统托盘",
        },
        CoreMinimizeToTrayDesc => "core.minimize_to_tray.desc" {
            en: "Minimize this window into the OS system tray",
            zh_cn: "将当前窗口最小化至操作系统托盘",
        },

        // Canonical Command Palette categories (queried as `cmd.category.<lower>` by palette search)
        CategoryTerminal => "category.terminal" {
            en: "Terminal",
            zh_cn: "终端",
        },
        CategoryPreferences => "category.preferences" {
            en: "Preferences",
            zh_cn: "偏好设置",
        },
        CategoryView => "category.view" {
            en: "View",
            zh_cn: "视图",
        },
        CategoryWindow => "category.window" {
            en: "Window",
            zh_cn: "窗口",
        },

        // Legacy category aliases (`cmd.cat.*`) preserved for backward compatibility
        CatTerminal => "cat.terminal" {
            en: "Terminal",
            zh_cn: "终端",
        },
        CatPreferences => "cat.preferences" {
            en: "Preferences",
            zh_cn: "偏好设置",
        },
        CatView => "cat.view" {
            en: "View",
            zh_cn: "视图",
        },
        CatWindow => "cat.window" {
            en: "Window",
            zh_cn: "窗口",
        },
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
    }
}
