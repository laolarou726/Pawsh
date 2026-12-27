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
            en: "Open a new local terminal tab",
            zh_cn: "打开新的本地终端标签页",
        },
        CoreToggleLocalProfilesTitle => "core.toggle_local_profiles.title" {
            en: "Choose Terminal Profile…",
            zh_cn: "选择终端配置文件…",
        },
        CoreToggleLocalProfilesDesc => "core.toggle_local_profiles.desc" {
            en: "Open the local profile switcher",
            zh_cn: "打开本地配置文件切换菜单",
        },
        CoreRefreshLocalProfilesTitle => "core.refresh_local_profiles.title" {
            en: "Refresh Local Terminal Profiles",
            zh_cn: "刷新本地终端配置文件",
        },
        CoreRefreshLocalProfilesDesc => "core.refresh_local_profiles.desc" {
            en: "Re-scan installed shells and profiles",
            zh_cn: "重新扫描系统 Shell 与配置文件",
        },
        CoreOpenFolderTitle => "core.open_folder.title" {
            en: "Open Folder in New Tab…",
            zh_cn: "在新标签页中打开文件夹…",
        },
        CoreOpenFolderDesc => "core.open_folder.desc" {
            en: "Choose a local workspace folder to open in a new terminal tab",
            zh_cn: "选择一个本地工作区文件夹并在新终端标签页中打开",
        },
        CoreOpenFolderSplitTitle => "core.open_folder_split.title" {
            en: "Open Folder in Split Pane…",
            zh_cn: "在分屏中打开文件夹…",
        },
        CoreOpenFolderSplitDesc => "core.open_folder_split.desc" {
            en: "Choose a local workspace folder to open in a split terminal pane",
            zh_cn: "选择一个本地工作区文件夹并在分屏终端中打开",
        },
        CoreNewTabInCurrentFolderTitle => "core.new_tab_in_current_folder.title" {
            en: "New Local Tab in Current Folder",
            zh_cn: "在当前目录新建本地标签页",
        },
        CoreNewTabInCurrentFolderDesc => "core.new_tab_in_current_folder.desc" {
            en: "Open a new local terminal tab in the active tab's working folder",
            zh_cn: "在当前活动标签页所在目录打开新的本地终端标签页",
        },
        CoreNewWindowTitle => "core.new_window.title" {
            en: "New Window",
            zh_cn: "新建窗口",
        },
        CoreNewWindowDesc => "core.new_window.desc" {
            en: "Open a new terminal window",
            zh_cn: "打开新的终端窗口",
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
            en: "Open application preferences",
            zh_cn: "打开应用偏好设置",
        },
        CoreOpenPluginsTitle => "core.open_plugins.title" {
            en: "Manage Plugins",
            zh_cn: "管理插件",
        },
        CoreOpenPluginsDesc => "core.open_plugins.desc" {
            en: "Enable or disable built-in plugins",
            zh_cn: "启用或禁用内置插件",
        },
        CoreOpenLogsTitle => "core.open_logs.title" {
            en: "Open Logs Folder",
            zh_cn: "打开日志目录",
        },
        CoreOpenLogsDesc => "core.open_logs.desc" {
            en: "Reveal log files in your file manager",
            zh_cn: "在文件管理器中打开日志目录",
        },
        CoreRemoveLegacyShellIntegrationTitle => "core.remove_legacy_shell_integration.title" {
            en: "Remove Old Shell Integration RC Patches…",
            zh_cn: "清理旧版 Shell 集成 RC 补丁…",
        },
        CoreRemoveLegacyShellIntegrationDesc => "core.remove_legacy_shell_integration.desc" {
            en: "Scan and safely remove legacy Pawsh OSC 133 blocks from ~/.zshrc, ~/.bashrc, and other shell profiles",
            zh_cn: "扫描并安全移除 ~/.zshrc、~/.bashrc 等配置文件中旧版 Pawsh OSC 133 集成代码块",
        },
        CoreOpenOobeTitle => "core.open_oobe.title" {
            en: "Run Setup Wizard…",
            zh_cn: "运行初始设置向导…",
        },
        CoreOpenOobeDesc => "core.open_oobe.desc" {
            en: "Run the initial setup wizard again",
            zh_cn: "重新打开初始配置向导",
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
            zh_cn: "清空滚动历史",
        },
        CoreClearScrollbackDesc => "core.clear_scrollback.desc" {
            en: "Clear scrollback history in the active terminal",
            zh_cn: "清空当前终端的滚动历史",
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
            en: "Reset terminal font size to default",
            zh_cn: "恢复默认终端字体大小",
        },
        CoreUiScaleInTitle => "core.ui_scale_in.title" {
            en: "Increase UI Scale",
            zh_cn: "放大界面缩放",
        },
        CoreUiScaleInDesc => "core.ui_scale_in.desc" {
            en: "Scale the overall interface up (status bar, settings, tooltips, and command block pills)",
            zh_cn: "放大整体界面（状态栏、设置、提示框与命令块操作按钮）",
        },
        CoreUiScaleOutTitle => "core.ui_scale_out.title" {
            en: "Decrease UI Scale",
            zh_cn: "缩小界面缩放",
        },
        CoreUiScaleOutDesc => "core.ui_scale_out.desc" {
            en: "Scale the overall interface down (status bar, settings, tooltips, and command block pills)",
            zh_cn: "缩小整体界面（状态栏、设置、提示框与命令块操作按钮）",
        },
        CoreUiScaleResetTitle => "core.ui_scale_reset.title" {
            en: "Reset UI Scale (100%)",
            zh_cn: "重置界面缩放 (100%)",
        },
        CoreUiScaleResetDesc => "core.ui_scale_reset.desc" {
            en: "Reset overall interface scaling back to 100%",
            zh_cn: "将整体界面缩放重置为 100%",
        },
        CoreUiDensityToggleTitle => "core.ui_density_toggle.title" {
            en: "Toggle Compact UI Density",
            zh_cn: "切换紧凑界面风格",
        },
        CoreUiDensityToggleDesc => "core.ui_density_toggle.desc" {
            en: "Switch between Comfortable and Compact UI density",
            zh_cn: "在标准与紧凑界面风格之间切换",
        },
        CoreUiDensityComfortableTitle => "core.ui_density_comfortable.title" {
            en: "Switch to Comfortable UI",
            zh_cn: "切换为标准界面风格",
        },
        CoreUiDensityComfortableDesc => "core.ui_density_comfortable.desc" {
            en: "Use generous Comfortable spacing for bars, controls, and dialogs",
            zh_cn: "在顶栏、状态栏、控件与弹窗中使用舒适的标准间距",
        },
        CoreUiDensityCompactTitle => "core.ui_density_compact.title" {
            en: "Switch to Compact UI",
            zh_cn: "切换为紧凑界面风格",
        },
        CoreUiDensityCompactDesc => "core.ui_density_compact.desc" {
            en: "Use tighter Compact spacing for bars, controls, and dialogs",
            zh_cn: "在顶栏、状态栏、控件与弹窗中使用更紧凑的间距",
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
            en: "Scroll up one page",
            zh_cn: "向上翻页",
        },
        CoreScrollPageDownTitle => "core.scroll_page_down.title" {
            en: "Scroll Page Down",
            zh_cn: "向下翻页",
        },
        CoreScrollPageDownDesc => "core.scroll_page_down.desc" {
            en: "Scroll down one page",
            zh_cn: "向下翻页",
        },
        CoreScrollToBottomTitle => "core.scroll_to_bottom.title" {
            en: "Scroll to Bottom",
            zh_cn: "滚动到底部",
        },
        CoreScrollToBottomDesc => "core.scroll_to_bottom.desc" {
            en: "Jump to the latest output",
            zh_cn: "跳回最新输出底部",
        },
        CorePrevPromptTitle => "core.prev_prompt.title" {
            en: "Jump to Previous Prompt",
            zh_cn: "跳转到上一个命令提示符",
        },
        CorePrevPromptDesc => "core.prev_prompt.desc" {
            en: "Scroll up to the previous OSC 133 shell prompt mark",
            zh_cn: "向上滚动到上一个 OSC 133 命令提示符标记",
        },
        CoreNextPromptTitle => "core.next_prompt.title" {
            en: "Jump to Next Prompt",
            zh_cn: "跳转到下一个命令提示符",
        },
        CoreNextPromptDesc => "core.next_prompt.desc" {
            en: "Scroll down to the next OSC 133 shell prompt mark or bottom",
            zh_cn: "向下滚动到下一个 OSC 133 命令提示符标记或回到底部",
        },
        CoreSelectLastOutputTitle => "core.select_last_output.title" {
            en: "Select Last Command Output",
            zh_cn: "选中上一条命令的输出",
        },
        CoreSelectLastOutputDesc => "core.select_last_output.desc" {
            en: "Select the output text range of the last completed command",
            zh_cn: "选中最近一次已完成命令的输出文本区域",
        },
        CoreCopyLastOutputTitle => "core.copy_last_output.title" {
            en: "Copy Last Command Output",
            zh_cn: "复制上一条命令的输出",
        },
        CoreCopyLastOutputDesc => "core.copy_last_output.desc" {
            en: "Copy the output of the last completed command to the clipboard",
            zh_cn: "将最近一次已完成命令的输出复制到剪贴板",
        },
        CoreCopyLastCommandTitle => "core.copy_last_command.title" {
            en: "Copy Last Command",
            zh_cn: "复制上一条命令",
        },
        CoreCopyLastCommandDesc => "core.copy_last_command.desc" {
            en: "Copy the last executed shell command text to the clipboard",
            zh_cn: "将最近一次执行的命令文本复制到剪贴板",
        },
        CoreRerunLastCommandTitle => "core.rerun_last_command.title" {
            en: "Rerun Last Command",
            zh_cn: "重新执行上一条命令",
        },
        CoreRerunLastCommandDesc => "core.rerun_last_command.desc" {
            en: "Re-execute the last command in the active terminal (checked by command guard)",
            zh_cn: "在当前终端重新执行上一条命令（受高危命令保护检查）",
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
            en: "Pin or unpin the current window above others",
            zh_cn: "将当前窗口置顶或取消置顶",
        },
        CoreToggleQuakeWindowTitle => "core.toggle_quake_window.title" {
            en: "Toggle Quake Drop-Down",
            zh_cn: "切换 Quake 下拉窗口",
        },
        CoreToggleQuakeWindowDesc => "core.toggle_quake_window.desc" {
            en: "Show or hide the drop-down terminal window",
            zh_cn: "显示或隐藏屏幕边缘下拉终端",
        },
        CoreExitQuakeModeTitle => "core.exit_quake_mode.title" {
            en: "Exit Quake Drop-Down",
            zh_cn: "退出 Quake 下拉模式",
        },
        CoreExitQuakeModeDesc => "core.exit_quake_mode.desc" {
            en: "Disable Quake mode and restore the normal window",
            zh_cn: "关闭 Quake 下拉模式并恢复为普通窗口",
        },
        CoreQuakeSwapBarsTitle => "core.quake_swap_bars.title" {
            en: "Quake: Swap Tab Bar & Status Bar",
            zh_cn: "Quake：互换标签栏与状态栏",
        },
        CoreQuakeSwapBarsDesc => "core.quake_swap_bars.desc" {
            en: "Swap top and bottom chrome bars in Quake mode",
            zh_cn: "在 Quake 模式下互换顶部与底部栏位置",
        },
        CoreQuakeToggleCompactBarsTitle => "core.quake_toggle_compact_bars.title" {
            en: "Quake: Toggle Compact Bars",
            zh_cn: "Quake：切换紧凑栏高度",
        },
        CoreQuakeToggleCompactBarsDesc => "core.quake_toggle_compact_bars.desc" {
            en: "Toggle compact tab bar and status bar heights in Quake mode",
            zh_cn: "切换 Quake 模式下的紧凑标签栏与状态栏高度",
        },
        CoreQuakeToggleZenTitle => "core.quake_toggle_zen.title" {
            en: "Quake: Toggle Zen Layout",
            zh_cn: "Quake：切换专注布局",
        },
        CoreQuakeToggleZenDesc => "core.quake_toggle_zen.desc" {
            en: "Hide or restore chrome bars and sidebars in Quake mode",
            zh_cn: "在 Quake 模式下隐藏或恢复所有边框栏与侧栏",
        },
        CoreQuakeCycleEdgeTitle => "core.quake_cycle_edge.title" {
            en: "Quake: Cycle Screen Edge",
            zh_cn: "Quake：切换停靠边缘",
        },
        CoreQuakeCycleEdgeDesc => "core.quake_cycle_edge.desc" {
            en: "Move the Quake drop-down visor to the next screen edge",
            zh_cn: "将 Quake 下拉窗口切换到下一个屏幕边缘",
        },
        CoreQuakeToggleKeepOpenTitle => "core.quake_toggle_keep_open.title" {
            en: "Quake: Toggle Keep Visor Open",
            zh_cn: "Quake：保持下拉窗打开",
        },
        CoreQuakeToggleKeepOpenDesc => "core.quake_toggle_keep_open.desc" {
            en: "Temporarily pause hide-on-blur for the active Quake visor",
            zh_cn: "临时暂停当前 Quake 下拉窗的失焦自动隐藏",
        },
        CoreMinimizeToTrayTitle => "core.minimize_to_tray.title" {
            en: "Minimize to System Tray",
            zh_cn: "最小化到系统托盘",
        },
        CoreMinimizeToTrayDesc => "core.minimize_to_tray.desc" {
            en: "Minimize this window to the system tray",
            zh_cn: "将窗口最小化到系统托盘",
        },
        CoreOptionAsAltCycleTitle => "core.option_as_alt_cycle.title" {
            en: "Cycle Option as Alt Mode",
            zh_cn: "切换 Option 作为 Alt 模式",
        },
        CoreOptionAsAltCycleDesc => "core.option_as_alt_cycle.desc" {
            en: "Cycle macOS Option-as-Alt mode (Off → Left → Right → Both)",
            zh_cn: "循环切换 macOS Option 作为 Alt 模式（关闭 → 左 Option → 右 Option → 两侧）",
        },
        CoreOptionAsAltNoneTitle => "core.option_as_alt_none.title" {
            en: "Option as Alt: Off (Compose Symbols)",
            zh_cn: "Option 作为 Alt：关闭（组合符号）",
        },
        CoreOptionAsAltNoneDesc => "core.option_as_alt_none.desc" {
            en: "Keep both macOS Option keys for composing layout characters (@, €, [, ], \\, |, ~)",
            zh_cn: "保留两侧 Option 键用于非美式键盘符号组合（@、€、[、]、\\、|、~ 等）",
        },
        CoreOptionAsAltLeftTitle => "core.option_as_alt_left.title" {
            en: "Option as Alt: Left Option",
            zh_cn: "Option 作为 Alt：左 Option",
        },
        CoreOptionAsAltLeftDesc => "core.option_as_alt_left.desc" {
            en: "Use Left Option as Meta/Alt and Right Option for composing layout characters",
            zh_cn: "将左 Option 作为 Meta/Alt，右 Option 保留字符组合",
        },
        CoreOptionAsAltRightTitle => "core.option_as_alt_right.title" {
            en: "Option as Alt: Right Option",
            zh_cn: "Option 作为 Alt：右 Option",
        },
        CoreOptionAsAltRightDesc => "core.option_as_alt_right.desc" {
            en: "Use Right Option as Meta/Alt and Left Option for composing layout characters",
            zh_cn: "将右 Option 作为 Meta/Alt，左 Option 保留字符组合",
        },
        CoreOptionAsAltBothTitle => "core.option_as_alt_both.title" {
            en: "Option as Alt: Both Option Keys",
            zh_cn: "Option 作为 Alt：两侧 Option",
        },
        CoreOptionAsAltBothDesc => "core.option_as_alt_both.desc" {
            en: "Treat both macOS Option keys as Meta/Alt escape modifiers",
            zh_cn: "将两侧 Option 键均作为 Meta/Alt 转义修饰键",
        },
        CoreHistorySearchTitle => "core.history_search.title" {
            en: "Search Command History",
            zh_cn: "搜索命令历史",
        },
        CoreHistorySearchDesc => "core.history_search.desc" {
            en: "Fuzzy-search Pawsh command history with directory, host, failed, and date filters",
            zh_cn: "按目录、主机、失败状态与日期模糊搜索 Pawsh 命令历史",
        },
        CoreClearHistoryTitle => "core.clear_history.title" {
            en: "Clear Command History…",
            zh_cn: "清空命令历史…",
        },
        CoreClearHistoryDesc => "core.clear_history.desc" {
            en: "Permanently remove all recorded commands from Pawsh's local history store",
            zh_cn: "永久清除 Pawsh 本地历史存储中的所有已记录命令",
        },
        CoreHistoryCtrlRToggleTitle => "core.history_ctrl_r_toggle.title" {
            en: "Toggle Ctrl+R History Interception",
            zh_cn: "切换 Ctrl+R 历史搜索拦截",
        },
        CoreHistoryCtrlRToggleDesc => "core.history_ctrl_r_toggle.desc" {
            en: "Switch Ctrl+R between Pawsh's fuzzy history overlay and passing through to the shell",
            zh_cn: "在 Pawsh 模糊历史面板与透传至 Shell 之间切换 Ctrl+R 行为",
        },
        CoreSaveLaunchConfigTitle => "core.save_launch_config.title" {
            en: "Save Current Layout as Launch Config…",
            zh_cn: "将当前布局保存为启动配置…",
        },
        CoreSaveLaunchConfigDesc => "core.save_launch_config.desc" {
            en: "Snapshot open tabs, split panes, working directories, and SSH targets as a reusable named launch config",
            zh_cn: "将当前打开的标签页、分屏布局、工作目录与 SSH 目标保存为可复用的命名启动配置",
        },
        CoreManageLaunchConfigsTitle => "core.manage_launch_configs.title" {
            en: "Manage Launch Configs & Workspaces…",
            zh_cn: "管理启动配置与项目工作区…",
        },
        CoreManageLaunchConfigsDesc => "core.manage_launch_configs.desc" {
            en: "Launch, delete, or revoke trust for saved launch configurations and `.pawsh/workspace.toml` project workspaces",
            zh_cn: "打开、删除已保存的启动配置，或管理 `.pawsh/workspace.toml` 项目工作区的信任状态",
        },

        // Canonical Command Palette categories (queried as `cmd.category.<lower>` by palette search)
        CategoryTerminal => "category.terminal" {
            en: "Terminal",
            zh_cn: "终端",
        },
        CategoryWorkspace => "category.workspace" {
            en: "Workspace",
            zh_cn: "工作区",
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
