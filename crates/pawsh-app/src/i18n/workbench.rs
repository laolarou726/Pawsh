//! Compile-time checked Workbench chrome, modal, toast, and Terminal Pane translation catalog
//! (`core.*` namespace).
//!
//! Absorbs all previously ad-hoc `match locale` strings from `terminal_pane/{hyperlinks,modes,
//! paste_guard,mod}.rs` alongside workbench titlebar tooltips, context menus, close confirmation,
//! command guard modal, config hot-reload toasts, and session recorder export feedback.

const LINK_MOD_CLICK_EN: &str = if cfg!(target_os = "macos") {
    "⌘+Click to open"
} else {
    "Ctrl+Click to open"
};

const LINK_MOD_CLICK_ZH_CN: &str = if cfg!(target_os = "macos") {
    "按住 ⌘ 点击打开"
} else {
    "按住 Ctrl 点击打开"
};

pawsh_core::define_catalog! {
    /// Typed Workbench chrome & Terminal Pane translation keys under namespace `"core"`.
    pub catalog WorkbenchKey (namespace = "core") {
        // Terminal right-click context menu
        ContextMenuCopy => "context_menu.copy" {
            en: "Copy",
            zh_cn: "复制",
        },
        ContextMenuPaste => "context_menu.paste" {
            en: "Paste",
            zh_cn: "粘贴",
        },
        ContextMenuSelectAll => "context_menu.select_all" {
            en: "Select All",
            zh_cn: "全选",
        },
        ContextMenuFind => "context_menu.find" {
            en: "Find…",
            zh_cn: "查找…",
        },
        ContextMenuClearScrollback => "context_menu.clear_scrollback" {
            en: "Clear Scrollback",
            zh_cn: "清空滚动历史",
        },

        // Window close confirmation modal
        CloseConfirmTitleWindow => "close_confirm.title_window" {
            en: "Close Window?",
            zh_cn: "关闭窗口？",
        },
        CloseConfirmTitleQuit => "close_confirm.title_quit" {
            en: "Quit Pawsh?",
            zh_cn: "退出 Pawsh？",
        },
        CloseConfirmSubtitleOne => "close_confirm.subtitle_one" {
            en: "1 active terminal session is still running",
            zh_cn: "当前有 1 个活动终端会话正在运行",
        },
        CloseConfirmSubtitleMany => "close_confirm.subtitle_many" (fn close_confirm_subtitle_many(count)) {
            en: "{count} active terminal sessions are still running",
            zh_cn: "当前有 {count} 个活动终端会话正在运行",
        },
        CloseConfirmSubtitle => "close_confirm.subtitle" (fn close_confirm_subtitle(count)) {
            en: "{count, plural, one {# running session} other {# running sessions}}",
            zh_cn: "{count} 个会话正在运行",
        },
        CloseConfirmBadgeSsh => "close_confirm.badge_ssh" {
            en: "SSH",
            zh_cn: "SSH",
        },
        CloseConfirmMoreSessions => "close_confirm.more_sessions" (fn close_confirm_more_sessions(count)) {
            en: "+{count} more active sessions",
            zh_cn: "另有 {count} 个活动会话",
        },
        CloseConfirmDontAskAgain => "close_confirm.dont_ask_again" {
            en: "Don't ask again",
            zh_cn: "不再询问",
        },
        CloseConfirmCancel => "close_confirm.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        CloseConfirmWindow => "close_confirm.confirm_window" {
            en: "Close Window",
            zh_cn: "关闭窗口",
        },
        CloseConfirmQuit => "close_confirm.confirm_quit" {
            en: "Quit Now",
            zh_cn: "立即退出",
        },

        // Workbench chrome & titlebar icon tooltips
        TooltipNewLocalTab => "tooltip.new_local_tab" {
            en: "New Local Tab",
            zh_cn: "新建本地终端标签页",
        },
        TooltipTerminalProfiles => "tooltip.terminal_profiles" {
            en: "Terminal Profiles",
            zh_cn: "终端配置文件",
        },
        TooltipPreferences => "tooltip.preferences" {
            en: "Preferences",
            zh_cn: "偏好设置",
        },
        TooltipCloseTab => "tooltip.close_tab" {
            en: "Close Tab",
            zh_cn: "关闭标签页",
        },
        TooltipDismiss => "tooltip.dismiss" {
            en: "Dismiss",
            zh_cn: "忽略",
        },
        TooltipMinimize => "tooltip.minimize" {
            en: "Minimize",
            zh_cn: "最小化",
        },
        TooltipMaximize => "tooltip.maximize" {
            en: "Maximize / Restore",
            zh_cn: "最大化 / 还原",
        },
        TooltipCloseWindow => "tooltip.close_window" {
            en: "Close Window",
            zh_cn: "关闭窗口",
        },
        TooltipRefreshProfiles => "tooltip.refresh_profiles" {
            en: "Refresh Local Profiles",
            zh_cn: "刷新本地终端配置",
        },
        TooltipOpenInSplit => "tooltip.open_in_split" {
            en: "Open in Split Pane",
            zh_cn: "在分屏中打开",
        },
        TooltipAlwaysOnTop => "tooltip.always_on_top" {
            en: "Always on Top",
            zh_cn: "窗口置顶",
        },
        TooltipUnpinAlwaysOnTop => "tooltip.unpin_always_on_top" {
            en: "Unpin Window",
            zh_cn: "取消置顶",
        },
        TooltipExitQuakeMode => "tooltip.exit_quake_mode" {
            en: "Exit Quake Visor Mode",
            zh_cn: "退出 Quake 下拉模式",
        },
        TooltipQuakeKeepOpenPin => "tooltip.quake_keep_open_pin" {
            en: "Keep Visor Open (Pause Auto-Hide)",
            zh_cn: "保持下拉窗显示（暂停失焦隐藏）",
        },
        TooltipQuakeKeepOpenUnpin => "tooltip.quake_keep_open_unpin" {
            en: "Resume Auto-Hide on Blur",
            zh_cn: "恢复失焦自动隐藏",
        },
        TooltipNewWindow => "tooltip.new_window" {
            en: "New Window",
            zh_cn: "新建窗口",
        },
        ProfilesNewWindow => "profiles.new_window" {
            en: "New Window",
            zh_cn: "新建窗口",
        },
        WorkspaceFoldersTitle => "workspace_folders.title" {
            en: "WORKSPACE FOLDERS",
            zh_cn: "工作区文件夹",
        },
        WorkspaceFoldersEmpty => "workspace_folders.empty" {
            en: "No recent folders yet",
            zh_cn: "暂无最近打开的文件夹",
        },
        WorkspaceFoldersOpenPicker => "workspace_folders.open_picker" {
            en: "Open Folder…",
            zh_cn: "打开文件夹…",
        },
        WorkspaceFoldersPin => "workspace_folders.pin" {
            en: "Pin Folder",
            zh_cn: "固定文件夹",
        },
        WorkspaceFoldersUnpin => "workspace_folders.unpin" {
            en: "Unpin Folder",
            zh_cn: "取消固定文件夹",
        },
        WorkspaceFoldersMissing => "workspace_folders.missing" (fn workspace_folders_missing(path)) {
            en: "Folder not found: {path}",
            zh_cn: "找不到文件夹：{path}",
        },
        WorkingFolderLabel => "working_folder.label" {
            en: "WORKING FOLDER",
            zh_cn: "工作目录",
        },
        WorkingFolderDefault => "working_folder.default" {
            en: "Default",
            zh_cn: "默认",
        },
        WorkingFolderCurrent => "working_folder.current" {
            en: "Current",
            zh_cn: "当前目录",
        },
        WorkingFolderBrowse => "working_folder.browse" {
            en: "Browse…",
            zh_cn: "浏览…",
        },
        WorkingFolderClear => "working_folder.clear" {
            en: "Reset to Default Folder",
            zh_cn: "恢复默认目录",
        },
        WorkingFolderCurrentTooltip => "working_folder.current_tooltip" (fn working_folder_current_tooltip(path)) {
            en: "Use active tab folder: {path}",
            zh_cn: "使用当前标签页目录：{path}",
        },
        WorkingFolderCurrentUnavailable => "working_folder.current_unavailable" {
            en: "Active tab has no local working folder",
            zh_cn: "当前标签页没有本地工作目录",
        },
        TooltipChooseWorkingFolder => "working_folder.choose_for_profile" {
            en: "Choose Working Folder…",
            zh_cn: "选择工作目录并打开…",
        },
        WorkingFolderPickerForProfile => "working_folder.picker_for_profile" (fn working_folder_picker_for_profile(profile)) {
            en: "Choose Working Folder — {profile}",
            zh_cn: "选择工作目录 — {profile}",
        },
        WorkingFolderOpenSplitPicker => "working_folder.open_split_picker" {
            en: "Open Folder in Split Pane…",
            zh_cn: "在分屏中打开文件夹…",
        },
        WorkingFolderUseForProfiles => "working_folder.use_for_profiles" {
            en: "Use as Working Folder",
            zh_cn: "设为目标工作目录",
        },
        WorkingFolderCustomMissing => "working_folder.custom_missing" (fn working_folder_custom_missing(path)) {
            en: "Configured working folder not found ({path}); opened default directory",
            zh_cn: "未找到配置的默认工作目录（{path}），已使用默认目录打开",
        },
        DragBadgeNewWindow => "drag.badge_new_window" {
            en: "↗ New Window",
            zh_cn: "↗ 新窗口",
        },
        DragBadgeMoveToWindow => "drag.badge_move_to_window" {
            en: "↘ Move Here",
            zh_cn: "↘ 移至此窗口",
        },
        DropOverlayMoveTab => "drop_overlay.move_tab" (fn drop_overlay_move_tab(title)) {
            en: "Drop to move \"{title}\" into this window",
            zh_cn: "松开以将 “{title}” 移至此窗口",
        },
        DropOverlayMoveGroup => "drop_overlay.move_group" (fn drop_overlay_move_group(name, count)) {
            en: "Drop to move group \"{name}\" ({count}) into this window",
            zh_cn: "松开以将分组 “{name}”（{count}）移至此窗口",
        },

        // Plugin tabs & standalone windows
        PluginViewUnavailable => "plugin_view.unavailable" {
            en: "This plugin view is no longer active.",
            zh_cn: "该插件视图已停用或不可用。",
        },
        NoticeDismiss => "notice.dismiss" {
            en: "Dismiss",
            zh_cn: "关闭",
        },

        // Production dangerous command guard modal (P0.5)
        CmdGuardTitle => "cmd_guard.title" {
            en: "Confirm High-Risk Command",
            zh_cn: "确认执行高危命令",
        },
        CmdGuardTitleBlocked => "cmd_guard.title_blocked" {
            en: "Command Blocked by Policy",
            zh_cn: "命令已被安全策略拦截",
        },
        CmdGuardSubtitle => "cmd_guard.subtitle" {
            en: "This session belongs to a protected environment",
            zh_cn: "当前会话属于受保护的环境",
        },
        CmdGuardSubtitleBlocked => "cmd_guard.subtitle_blocked" {
            en: "Execution is blocked by an active safety rule",
            zh_cn: "当前活动的安全规则禁止执行此命令",
        },
        CmdGuardCommandLabel => "cmd_guard.command_label" {
            en: "COMMAND",
            zh_cn: "命令",
        },
        CmdGuardSeverityCritical => "cmd_guard.severity.critical" {
            en: "Critical",
            zh_cn: "严重",
        },
        CmdGuardSeverityHigh => "cmd_guard.severity.high" {
            en: "High Risk",
            zh_cn: "高危",
        },
        CmdGuardSeverityWarning => "cmd_guard.severity.warning" {
            en: "Warning",
            zh_cn: "警告",
        },
        CmdGuardTypeToConfirm => "cmd_guard.type_to_confirm" (fn cmd_guard_type_to_confirm(phrase)) {
            en: "Type \"{phrase}\" to continue:",
            zh_cn: "输入 \"{phrase}\" 以继续：",
        },
        CmdGuardClearAndCancel => "cmd_guard.clear_and_cancel" {
            en: "Clear Line & Cancel",
            zh_cn: "清空命令行并取消",
        },
        CmdGuardCancel => "cmd_guard.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        CmdGuardExecute => "cmd_guard.execute" {
            en: "Execute Anyway",
            zh_cn: "仍然执行",
        },

        // External configuration hot-reload toasts (P0.7) & read-only recovery banner (P1.2)
        ConfigReloadReloaded => "config_reload.reloaded" {
            en: "Reloaded external configuration changes",
            zh_cn: "已热重载外部配置文件变更",
        },
        ConfigReloadFailed => "config_reload.failed" (fn config_reload_failed(file, error)) {
            en: "Config reload failed ({file}): {error}",
            zh_cn: "配置重新加载失败（{file}）：{error}",
        },
        ConfigRecoveryTitle => "config_recovery.title" {
            en: "Configuration error — read-only recovery mode",
            zh_cn: "配置文件错误 — 只读恢复模式",
        },
        ConfigRecoveryLocation => "config_recovery.location" (fn config_recovery_location(line, col)) {
            en: "Line {line}, Col {col}",
            zh_cn: "第 {line} 行，第 {col} 列",
        },
        ConfigRecoveryDetailWithBackup => "config_recovery.detail_with_backup" (fn config_recovery_detail_with_backup(error, backup)) {
            en: "{error} · Backup saved to {backup}",
            zh_cn: "{error} · 备份已保存至 {backup}",
        },
        ConfigRecoveryDetailNoBackup => "config_recovery.detail_no_backup" (fn config_recovery_detail_no_backup(error)) {
            en: "{error} · Auto-save paused until fixed or reset",
            zh_cn: "{error} · 在修复或重置前已暂停自动保存",
        },
        ConfigRecoveryOpenFile => "config_recovery.open_file" {
            en: "Open file",
            zh_cn: "打开文件",
        },
        ConfigRecoveryReload => "config_recovery.reload" {
            en: "Reload",
            zh_cn: "重新加载",
        },
        ConfigRecoveryReset => "config_recovery.reset" {
            en: "Reset to defaults",
            zh_cn: "恢复默认",
        },
        ConfigRecoveryReloadSuccess => "config_recovery.reload_success" {
            en: "Configuration reloaded successfully",
            zh_cn: "配置文件已成功重新加载",
        },
        ConfigRecoveryReloadFailed => "config_recovery.reload_failed" (fn config_recovery_reload_failed(error)) {
            en: "Config still has errors: {error}",
            zh_cn: "配置文件仍有错误：{error}",
        },
        ConfigRecoveryReloadFailedLoc => "config_recovery.reload_failed_loc" (fn config_recovery_reload_failed_loc(line, col, error)) {
            en: "Config error at line {line}, col {col}: {error}",
            zh_cn: "第 {line} 行第 {col} 列配置错误：{error}",
        },
        ConfigRecoveryResetSuccess => "config_recovery.reset_success" {
            en: "Configuration reset to defaults",
            zh_cn: "已恢复默认配置",
        },
        ConfigRecoveryResetSuccessWithBackup => "config_recovery.reset_success_with_backup" (fn config_recovery_reset_success_with_backup(backup)) {
            en: "Reset to defaults · Backup preserved as {backup}",
            zh_cn: "已恢复默认配置 · 备份文件保留为 {backup}",
        },
        ConfigRecoveryResetFailed => "config_recovery.reset_failed" (fn config_recovery_reset_failed(error)) {
            en: "Failed to reset configuration: {error}",
            zh_cn: "恢复默认配置失败：{error}",
        },
        ConfigRecoveryOpenFailed => "config_recovery.open_failed" (fn config_recovery_open_failed(error)) {
            en: "Unable to open config file: {error}",
            zh_cn: "无法打开配置文件：{error}",
        },
        ConfigRecoveryBannerA11y => "config_recovery.banner_a11y" (fn config_recovery_banner_a11y(detail)) {
            en: "Configuration recovery alert: {detail}",
            zh_cn: "配置恢复警告：{detail}",
        },

        // Session recorder export feedback
        RecorderExportSaved => "recorder.export.saved" (fn recorder_export_saved(format, path)) {
            en: "Exported terminal session ({format}) to {path}",
            zh_cn: "已将终端会话（{format}）导出至 {path}",
        },
        RecorderExportNoSession => "recorder.export.no_session" {
            en: "No active terminal session to export",
            zh_cn: "当前没有可导出的活动终端会话",
        },
        RecorderExportFailed => "recorder.export.failed" (fn recorder_export_failed(error)) {
            en: "Session export failed: {error}",
            zh_cn: "终端会话导出失败：{error}",
        },

        // OSC 133 prompt navigation & command action feedback (P2.1)
        PromptNavNoMarks => "prompt_nav.no_marks" {
            en: "No shell prompt marks found (enable shell integration)",
            zh_cn: "未找到命令提示符标记（请启用 Shell 集成）",
        },
        PromptNavAtFirst => "prompt_nav.at_first" {
            en: "Already at first prompt",
            zh_cn: "已在最早的命令提示符",
        },
        PromptNavAtLast => "prompt_nav.at_last" {
            en: "Already at latest prompt",
            zh_cn: "已在最新的命令提示符",
        },
        PromptNavNoCompletedOutput => "prompt_nav.no_completed_output" {
            en: "No completed command output found",
            zh_cn: "未找到已完成的命令输出",
        },
        PromptNavEmptyOutput => "prompt_nav.empty_output" {
            en: "Last command produced no output",
            zh_cn: "上一条命令没有输出",
        },
        PromptNavSelectedOutput => "prompt_nav.selected_output" {
            en: "Selected last command output",
            zh_cn: "已选中上一条命令的输出",
        },
        PromptNavCopiedOutput => "prompt_nav.copied_output" {
            en: "Copied last command output",
            zh_cn: "已复制上一条命令的输出",
        },
        PromptNavNoLastCommand => "prompt_nav.no_last_command" {
            en: "No previous command found",
            zh_cn: "未找到上一条命令",
        },
        PromptNavCopiedCommand => "prompt_nav.copied_command" {
            en: "Copied last command",
            zh_cn: "已复制上一条命令",
        },
        PromptNavRerunAltScreen => "prompt_nav.rerun_alt_screen" {
            en: "Cannot rerun command while in a full-screen terminal app",
            zh_cn: "全屏终端应用中无法重新执行命令",
        },

        // Terminal pane hyperlinks (absorbed from terminal_pane/hyperlinks.rs & mod.rs)
        PaneLinkHintClickOpen => "pane.link.hint_click_open" {
            en: "Click to open",
            zh_cn: "点击打开链接",
        },
        PaneLinkHintModClickOpen => "pane.link.hint_mod_click_open" {
            en: LINK_MOD_CLICK_EN,
            zh_cn: LINK_MOD_CLICK_ZH_CN,
        },
        PaneLinkOpen => "pane.link.open" {
            en: "Open Link",
            zh_cn: "打开链接",
        },
        PaneLinkCopy => "pane.link.copy" {
            en: "Copy Link",
            zh_cn: "复制链接地址",
        },
        PaneLinkOpenFailed => "pane.link.open_failed" (fn pane_link_open_failed(error)) {
            en: "Cannot open link: {error}",
            zh_cn: "无法打开链接：{error}",
        },

        // Terminal pane Vi / Copy Mode & Quick Select Hints (absorbed from terminal_pane/modes.rs & mod.rs)
        PaneViHelp => "pane.vi.help" {
            en: "hjkl move · v/V/Ctrl+v select · / search · y yank · Esc/q exit",
            zh_cn: "hjkl 移动 · v/V/Ctrl+v 选择 · / 搜索 · y 复制 · Esc/q 退出",
        },
        PaneViMenuLabel => "pane.vi.menu_label" {
            en: "Vi / Copy Mode",
            zh_cn: "Vi / 复制模式",
        },
        PaneViYankedBanner => "pane.vi.yanked_banner" {
            en: "Copied selection",
            zh_cn: "已复制选区",
        },
        PaneViSearchMatches => "pane.vi.search_matches" (fn pane_vi_search_matches(query, count)) {
            en: "/{query} ({count, plural, one {# match} other {# matches}})",
            zh_cn: "/{query} ({count} 项匹配)",
        },
        PaneViSearchNotFound => "pane.vi.search_not_found" (fn pane_vi_search_not_found(query)) {
            en: "/{query} (not found)",
            zh_cn: "/{query} (未找到)",
        },
        PaneHintsBadge => "pane.hints.badge" {
            en: "HINTS",
            zh_cn: "快速选择",
        },
        PaneHintsHelp => "pane.hints.help" {
            en: "Type label to copy · Shift+label to open · Esc cancel",
            zh_cn: "输入标签复制 · Shift+标签打开链接 · Esc 退出",
        },
        PaneHintsMenuLabel => "pane.hints.menu_label" {
            en: "Quick Select Hints",
            zh_cn: "快速选择提示",
        },
        PaneHintsNoneInViewport => "pane.hints.none_in_viewport" {
            en: "No selectable items in view",
            zh_cn: "当前视口无可选目标",
        },
        PaneHintsOpened => "pane.hints.opened" (fn pane_hints_opened(target)) {
            en: "Opened: {target}",
            zh_cn: "已打开：{target}",
        },
        PaneHintsCopied => "pane.hints.copied" (fn pane_hints_copied(target)) {
            en: "Copied: {target}",
            zh_cn: "已复制：{target}",
        },

        // Terminal pane OSC 52 clipboard-read prompt (absorbed from terminal_pane/modes.rs)
        PaneOsc52Title => "pane.osc52.title" {
            en: "Application requested clipboard read",
            zh_cn: "终端应用请求读取剪贴板",
        },
        PaneOsc52Subtitle => "pane.osc52.subtitle" {
            en: "A terminal program asked to read your system clipboard via OSC 52.",
            zh_cn: "当前终端中的程序通过 OSC 52 请求读取您的系统剪贴板内容。",
        },
        PaneOsc52AllowOnce => "pane.osc52.allow_once" {
            en: "Allow Once",
            zh_cn: "允许一次",
        },
        PaneOsc52Deny => "pane.osc52.deny" {
            en: "Deny",
            zh_cn: "拒绝",
        },

        // Terminal pane multi-line paste safety modal (absorbed from terminal_pane/paste_guard.rs)
        PanePasteGuardTitle => "pane.paste_guard.title" {
            en: "Confirm Multi-Line Paste",
            zh_cn: "确认多行粘贴",
        },
        PanePasteGuardSubtitleNormal => "pane.paste_guard.subtitle_normal" {
            en: "Multiple lines may run immediately.",
            zh_cn: "多行内容可能立即执行。",
        },
        PanePasteGuardSubtitleProtected => "pane.paste_guard.subtitle_protected" {
            en: "Review carefully before pasting.",
            zh_cn: "粘贴前请仔细核对。",
        },
        PanePasteGuardProtectedBadge => "pane.paste_guard.protected_badge" {
            en: "Protected Env",
            zh_cn: "受保护环境",
        },
        PanePasteGuardEditOff => "pane.paste_guard.edit_off" {
            en: "Edit",
            zh_cn: "编辑内容",
        },
        PanePasteGuardEditOn => "pane.paste_guard.edit_on" {
            en: "Done",
            zh_cn: "完成编辑",
        },
        PanePasteGuardSingleLineLabel => "pane.paste_guard.single_line_label" {
            en: "Single-line preview:",
            zh_cn: "单行预览：",
        },
        PanePasteGuardCancel => "pane.paste_guard.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        PanePasteGuardPasteSingle => "pane.paste_guard.paste_single" {
            en: "Paste Single Line",
            zh_cn: "合并单行粘贴",
        },
        PanePasteGuardPaste => "pane.paste_guard.paste" {
            en: "Paste",
            zh_cn: "直接粘贴",
        },
        PanePasteGuardLineCount => "pane.paste_guard.line_count" (fn pane_paste_guard_line_count(count)) {
            en: "{count, plural, one {# line} other {# lines}}",
            zh_cn: "{count} 行",
        },

        // Ctrl+R Pawsh Command History fuzzy search overlay (P2.4)
        HistoryOverlayTitle => "history.overlay.title" {
            en: "Command History",
            zh_cn: "命令历史搜索",
        },
        HistoryOverlayPlaceholder => "history.overlay.placeholder" {
            en: "Fuzzy search commands…",
            zh_cn: "模糊搜索历史命令…",
        },
        HistoryOverlayMatchCount => "history.overlay.match_count" (fn history_overlay_match_count(count)) {
            en: "{count, plural, one {# match} other {# matches}}",
            zh_cn: "{count} 条匹配",
        },
        HistoryFilterThisDir => "history.filter.this_dir" {
            en: "This directory",
            zh_cn: "当前目录",
        },
        HistoryFilterThisHost => "history.filter.this_host" {
            en: "This host",
            zh_cn: "当前主机",
        },
        HistoryFilterFailedOnly => "history.filter.failed_only" {
            en: "Failed only",
            zh_cn: "仅失败命令",
        },
        HistoryFilterDateAll => "history.filter.date.all" {
            en: "All time",
            zh_cn: "全部时间",
        },
        HistoryFilterDateToday => "history.filter.date.today" {
            en: "Today",
            zh_cn: "今天",
        },
        HistoryFilterDate7d => "history.filter.date.7d" {
            en: "Last 7 days",
            zh_cn: "最近 7 天",
        },
        HistoryFilterDate30d => "history.filter.date.30d" {
            en: "Last 30 days",
            zh_cn: "最近 30 天",
        },
        HistoryEmptyTitle => "history.empty.title" {
            en: "No matching commands",
            zh_cn: "没有匹配的命令记录",
        },
        HistoryEmptySubtitle => "history.empty.subtitle" {
            en: "Run commands in any shell or adjust your active filters.",
            zh_cn: "在终端中执行命令，或放宽当前筛选条件。",
        },
        HistoryDetailCommand => "history.detail.command" {
            en: "COMMAND",
            zh_cn: "完整命令",
        },
        HistoryDetailExitOk => "history.detail.exit_ok" {
            en: "Exit 0",
            zh_cn: "退出码 0",
        },
        HistoryDetailExitCode => "history.detail.exit_code" (fn history_detail_exit_code(code)) {
            en: "Exit {code}",
            zh_cn: "退出码 {code}",
        },
        HistoryDetailExitUnknown => "history.detail.exit_unknown" {
            en: "Exit —",
            zh_cn: "退出码 —",
        },
        HistoryActionInsert => "history.action.insert" {
            en: "Insert (Enter)",
            zh_cn: "插入 (Enter)",
        },
        HistoryActionRun => "history.action.run" {
            en: "Run (Alt+Enter)",
            zh_cn: "立即执行 (Alt+Enter)",
        },
        HistoryActionDelete => "history.action.delete" {
            en: "Delete Entry",
            zh_cn: "删除此条",
        },
        HistoryActionClose => "history.action.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        HistoryClearTitle => "history.clear_modal.title" {
            en: "Clear Command History?",
            zh_cn: "确认清空命令历史？",
        },
        HistoryClearBody => "history.clear_modal.body" {
            en: "This will permanently delete all recorded commands from Pawsh's local history database. Your shell's own history files will not be modified.",
            zh_cn: "此操作将永久删除 Pawsh 本地历史数据库中的所有已记录命令，不会修改系统 Shell 原有的历史文件。",
        },
        HistoryClearCancel => "history.clear_modal.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        HistoryClearConfirm => "history.clear_modal.confirm" {
            en: "Clear History",
            zh_cn: "确认清空",
        },
        HistoryClearedToast => "history.cleared.toast" {
            en: "Command history cleared",
            zh_cn: "已清空命令历史",
        },
        HistoryDeleteFailedToast => "history.delete.failed_toast" (fn history_delete_failed_toast(error)) {
            en: "Failed to delete history entry: {error}",
            zh_cn: "删除历史记录失败：{error}",
        },
        HistoryClearFailedToast => "history.clear.failed_toast" (fn history_clear_failed_toast(error)) {
            en: "Failed to clear command history: {error}",
            zh_cn: "清空命令历史失败：{error}",
        },
        HistoryCtrlRModeInterceptToast => "history.ctrl_r_mode.intercept_toast" {
            en: "Ctrl+R now opens Pawsh Command History",
            zh_cn: "Ctrl+R 已切换为打开 Pawsh 命令历史",
        },
        HistoryCtrlRModeOffToast => "history.ctrl_r_mode.off_toast" {
            en: "Ctrl+R now passes directly to the shell",
            zh_cn: "Ctrl+R 已切换为透传给 Shell",
        },
        // External Pawsh MCP Server approval modal (P3.4)
        McpApprovalTitle => "mcp.approval.title" {
            en: "External MCP Tool Request",
            zh_cn: "外部 MCP 工具调用请求",
        },
        McpApprovalSubtitle => "mcp.approval.subtitle" {
            en: "An external MCP client connected via `pawsh mcp` is requesting access to your terminal. Review carefully — unattended requests automatically expire to Deny.",
            zh_cn: "通过 `pawsh mcp` 连接的外部 MCP 客户端正在请求访问终端。请仔细核对内容——超时未处理将自动拒绝。",
        },
        McpApprovalTargetSession => "mcp.approval.target_session" {
            en: "Target Session",
            zh_cn: "目标会话",
        },
        McpApprovalParamsLabel => "mcp.approval.params" {
            en: "Parameters / Exact Payload Preview",
            zh_cn: "参数与完整内容预览",
        },
        McpApprovalSendEnterWarn => "mcp.approval.send_enter_warn" {
            en: "Warning: This request includes Enter (CR) and will submit the command to the terminal.",
            zh_cn: "警告：此请求包含回车（Enter），批准后将直接向终端提交执行。",
        },
        McpApprovalConfirmCheckbox => "mcp.approval.confirm_checkbox" {
            en: "I reviewed the exact text and target session above",
            zh_cn: "我已核对上方目标会话及完整文本内容",
        },
        McpApprovalCountdown => "mcp.approval.countdown" (fn mcp_approval_countdown(secs)) {
            en: "Auto-denies in {secs}s",
            zh_cn: "{secs} 秒后自动拒绝",
        },
        McpApprovalHazardLow => "mcp.approval.hazard.low" {
            en: "Low Risk · Metadata",
            zh_cn: "低风险 · 元数据",
        },
        McpApprovalHazardModerate => "mcp.approval.hazard.moderate" {
            en: "Moderate · Redacted Read",
            zh_cn: "中风险 · 脱敏读取",
        },
        McpApprovalHazardHigh => "mcp.approval.hazard.high" {
            en: "High Risk · Write Input",
            zh_cn: "高风险 · 终端写入",
        },
        McpApprovalHazardCritical => "mcp.approval.hazard.critical" {
            en: "Critical · Elevated / Execute",
            zh_cn: "极高风险 · 敏感环境 / 执行",
        },
        McpApprovalDeny => "mcp.approval.deny" {
            en: "Deny",
            zh_cn: "拒绝",
        },
        McpApprovalApprove => "mcp.approval.approve" {
            en: "Approve",
            zh_cn: "批准",
        },

        // In-band terminal file transfer progress modal (P4.1: ZMODEM & trzsz)
        TransferTitleUpload => "transfer.title_upload" {
            en: "Uploading Files",
            zh_cn: "正在上传文件",
        },
        TransferTitleDownload => "transfer.title_download" {
            en: "Downloading Files",
            zh_cn: "正在下载文件",
        },
        TransferSubtitleUpload => "transfer.subtitle_upload" {
            en: "Terminal stream paused while sending files",
            zh_cn: "文件上传期间终端输出流已暂停",
        },
        TransferSubtitleDownload => "transfer.subtitle_download" {
            en: "Terminal stream paused while receiving files",
            zh_cn: "文件下载期间终端输出流已暂停",
        },
        TransferBadgeUpload => "transfer.badge_upload" {
            en: "Upload",
            zh_cn: "上传",
        },
        TransferBadgeDownload => "transfer.badge_download" {
            en: "Download",
            zh_cn: "下载",
        },
        TransferBadgeResumed => "transfer.badge_resumed" {
            en: "Resumed",
            zh_cn: "断点续传",
        },
        TransferStageSelecting => "transfer.stage_selecting" {
            en: "Waiting for file selection…",
            zh_cn: "正在等待选择文件…",
        },
        TransferStageNegotiating => "transfer.stage_negotiating" {
            en: "Negotiating transfer…",
            zh_cn: "正在协商传输协议…",
        },
        TransferStageTransferring => "transfer.stage_transferring" {
            en: "Transferring…",
            zh_cn: "正在传输…",
        },
        TransferDropHint => "transfer.drop_hint" {
            en: "Drop files or folders here to upload, or choose from disk",
            zh_cn: "将文件或文件夹拖放到此处上传，或点击下方按钮选择",
        },
        TransferChooseFiles => "transfer.choose_files" {
            en: "Choose Files…",
            zh_cn: "选择文件…",
        },
        TransferPickerUploadPrompt => "transfer.picker_upload_prompt" {
            en: "Select file(s) to upload",
            zh_cn: "选择要上传的文件",
        },
        TransferPickerUploadDirPrompt => "transfer.picker_upload_dir_prompt" {
            en: "Select files or folders to upload (trzsz)",
            zh_cn: "选择要上传的文件或文件夹（trzsz）",
        },
        TransferPickerDownloadDirPrompt => "transfer.picker_download_dir_prompt" {
            en: "Select destination folder for download",
            zh_cn: "选择下载文件的保存目录",
        },
        TransferMetricTransferred => "transfer.metric_transferred" {
            en: "Transferred",
            zh_cn: "已传输",
        },
        TransferMetricSpeed => "transfer.metric_speed" {
            en: "Speed",
            zh_cn: "速度",
        },
        TransferMetricEta => "transfer.metric_eta" {
            en: "ETA",
            zh_cn: "预计剩余",
        },
        TransferEtaUnknown => "transfer.eta_unknown" {
            en: "Calculating…",
            zh_cn: "计算中…",
        },
        TransferFileCount => "transfer.file_count" (fn transfer_file_count(current, total)) {
            en: "File {current} of {total}",
            zh_cn: "第 {current} / {total} 个文件",
        },
        TransferCancel => "transfer.cancel" {
            en: "Cancel Transfer",
            zh_cn: "取消传输",
        },
        TransferToastCompleted => "transfer.toast_completed" (fn transfer_toast_completed(proto, files, size)) {
            en: "{proto} transfer completed: {files, plural, one {# file} other {# files}}, {size}",
            zh_cn: "{proto} 传输完成：共 {files} 个文件（{size}）",
        },
        TransferToastCancelled => "transfer.toast_cancelled" (fn transfer_toast_cancelled(proto)) {
            en: "{proto} transfer cancelled",
            zh_cn: "已取消 {proto} 传输",
        },
        TransferToastFailed => "transfer.toast_failed" (fn transfer_toast_failed(proto, error)) {
            en: "{proto} transfer failed: {error}",
            zh_cn: "{proto} 传输失败：{error}",
        },

        // Launch Configs & Project Workspaces (P5.1)
        LaunchSectionHeader => "launch.section.header" {
            en: "Launch Configs",
            zh_cn: "启动配置",
        },
        LaunchSaveCurrentBtn => "launch.save_current_btn" {
            en: "Save Layout…",
            zh_cn: "保存布局…",
        },
        LaunchManageBtn => "launch.manage_btn" {
            en: "Manage…",
            zh_cn: "管理…",
        },
        LaunchSourceUser => "launch.source.user" {
            en: "Saved",
            zh_cn: "已保存",
        },
        LaunchSourceRepo => "launch.source.repo" {
            en: "Project",
            zh_cn: "项目",
        },
        LaunchBadgeTrusted => "launch.badge.trusted" {
            en: "Trusted",
            zh_cn: "已信任",
        },
        LaunchBadgeUntrusted => "launch.badge.untrusted" {
            en: "Untrusted",
            zh_cn: "未信任",
        },
        LaunchBadgeDigestChanged => "launch.badge.digest_changed" {
            en: "Modified",
            zh_cn: "已变更",
        },
        LaunchTabsPanesSummary => "launch.tabs_panes_summary" (fn launch_tabs_panes_summary(tabs, panes)) {
            en: "{tabs, plural, one {# tab} other {# tabs}} · {panes, plural, one {# pane} other {# panes}}",
            zh_cn: "{tabs} 个标签 · {panes} 个窗格",
        },
        LaunchSaveTitle => "launch.save.title" {
            en: "Save Current Layout as Launch Config",
            zh_cn: "将当前布局保存为启动配置",
        },
        LaunchSaveSubtitle => "launch.save.subtitle" {
            en: "Capture all open tabs, split-pane ratios, working folders, and SSH host targets for one-click or `pawsh cli launch` reuse.",
            zh_cn: "保存当前全部标签页、分屏比例、工作目录与 SSH 目标，支持一键启动或通过 `pawsh cli launch` 快速恢复。",
        },
        LaunchSaveNameLabel => "launch.save.name_label" {
            en: "Configuration Name",
            zh_cn: "配置名称",
        },
        LaunchSaveNamePlaceholder => "launch.save.name_placeholder" {
            en: "e.g. dev, ops-cluster, backend",
            zh_cn: "例如 dev、ops-cluster、backend",
        },
        LaunchSaveDescLabel => "launch.save.desc_label" {
            en: "Description (Optional)",
            zh_cn: "描述（可选）",
        },
        LaunchSaveDescPlaceholder => "launch.save.desc_placeholder" {
            en: "Short summary of this workspace layout…",
            zh_cn: "简要说明此工作区布局的用途…",
        },
        LaunchSavePreviewLabel => "launch.save.preview_label" {
            en: "Captured Layout Snapshot",
            zh_cn: "当前捕获的布局快照",
        },
        LaunchSaveOverwriteWarn => "launch.save.overwrite_warn" (fn launch_save_overwrite_warn(name)) {
            en: "A launch config named '{name}' already exists and will be updated.",
            zh_cn: "已存在名为“{name}”的启动配置，保存后将覆盖更新。",
        },
        LaunchSaveEmptyError => "launch.save.empty_error" {
            en: "Please enter a non-empty configuration name.",
            zh_cn: "请输入非空的启动配置名称。",
        },
        LaunchSaveCancel => "launch.save.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        LaunchSaveSubmit => "launch.save.submit" {
            en: "Save Launch Config",
            zh_cn: "保存启动配置",
        },
        LaunchSaveSuccessToast => "launch.save.success_toast" (fn launch_save_success_toast(name)) {
            en: "Saved launch config '{name}'",
            zh_cn: "已保存启动配置“{name}”",
        },
        LaunchManageTitle => "launch.manage.title" {
            en: "Launch Configs & Project Workspaces",
            zh_cn: "启动配置与项目工作区",
        },
        LaunchManageSubtitle => "launch.manage.subtitle" {
            en: "Open named multi-tab layouts, save your current layout, or revoke trust for `.pawsh/workspace.toml` repositories.",
            zh_cn: "快速打开命名多标签布局、保存当前布局，或撤销 `.pawsh/workspace.toml` 项目仓库的信任授权。",
        },
        LaunchManageEmpty => "launch.manage.empty" {
            en: "No launch configs saved yet. Click Save Layout to capture your current tabs and splits.",
            zh_cn: "暂未保存任何启动配置。点击“保存布局”即可捕获当前标签页与分屏。",
        },
        LaunchManageTrustedTitle => "launch.manage.trusted_title" {
            en: "Trusted Project Workspaces",
            zh_cn: "已信任的项目工作区",
        },
        LaunchManageNoTrusted => "launch.manage.no_trusted" {
            en: "No repositories have been trusted yet.",
            zh_cn: "暂未信任任何项目仓库。",
        },
        LaunchManageOpenBtn => "launch.manage.open_btn" {
            en: "Launch",
            zh_cn: "启动",
        },
        LaunchManageDeleteBtn => "launch.manage.delete_btn" {
            en: "Delete",
            zh_cn: "删除",
        },
        LaunchManageRevokeBtn => "launch.manage.revoke_btn" {
            en: "Revoke Trust",
            zh_cn: "撤销信任",
        },
        LaunchManageCloseBtn => "launch.manage.close_btn" {
            en: "Close",
            zh_cn: "关闭",
        },
        WorkspaceTrustTitle => "workspace_trust.title" {
            en: "Trust Project Workspace?",
            zh_cn: "是否信任此项目工作区？",
        },
        WorkspaceTrustSubtitle => "workspace_trust.subtitle" {
            en: "This folder contains `.pawsh/workspace.toml`. Review the layout, environment overrides, and startup commands before trusting.",
            zh_cn: "该目录包含 `.pawsh/workspace.toml`。在授予信任前，请仔细核对其布局、环境变量覆盖和启动命令。",
        },
        WorkspaceTrustDigestChanged => "workspace_trust.digest_changed" {
            en: "Security Alert: `.pawsh/workspace.toml` was modified since you last trusted this repository. Re-approval is required before running startup commands or environment overrides.",
            zh_cn: "安全警示：`.pawsh/workspace.toml` 自上次信任以来已发生变更。执行启动命令或应用环境变量前必须重新确认信任。",
        },
        WorkspaceTrustRepoLabel => "workspace_trust.repo_label" {
            en: "Repository Path",
            zh_cn: "项目仓库路径",
        },
        WorkspaceTrustShaLabel => "workspace_trust.sha_label" (fn workspace_trust_sha_label(sha)) {
            en: "SHA-256: {sha}",
            zh_cn: "SHA-256 摘要：{sha}",
        },
        WorkspaceTrustTabsSection => "workspace_trust.tabs_section" {
            en: "Tabs & Targets",
            zh_cn: "标签页与目标",
        },
        WorkspaceTrustSshTargetsLabel => "workspace_trust.ssh_targets" (fn workspace_trust_ssh_targets(targets)) {
            en: "SSH targets: {targets}",
            zh_cn: "SSH 目标：{targets}",
        },
        WorkspaceTrustEnvSection => "workspace_trust.env_section" {
            en: "Environment Overrides",
            zh_cn: "环境变量覆盖",
        },
        WorkspaceTrustEnvRedactedNote => "workspace_trust.env_redacted" {
            en: "Sensitive values redacted",
            zh_cn: "敏感值已脱敏隐藏",
        },
        WorkspaceTrustCommandsSection => "workspace_trust.commands_section" {
            en: "Startup Commands to Execute",
            zh_cn: "将要执行的启动命令",
        },
        WorkspaceTrustNoCommands => "workspace_trust.no_commands" {
            en: "No startup commands or environment overrides declared.",
            zh_cn: "未声明任何启动命令或环境变量覆盖。",
        },
        WorkspaceTrustCancelBtn => "workspace_trust.cancel_btn" {
            en: "Cancel",
            zh_cn: "取消",
        },
        WorkspaceTrustRestrictedBtn => "workspace_trust.restricted_btn" {
            en: "Open Without Commands/Env",
            zh_cn: "受限打开（跳过命令与环境变量）",
        },
        WorkspaceTrustApproveBtn => "workspace_trust.approve_btn" {
            en: "Trust & Open",
            zh_cn: "信任并打开",
        },
        LaunchOpenedToast => "launch.opened_toast" (fn launch_opened_toast(name, tabs, panes)) {
            en: "Launched '{name}' ({tabs} tabs, {panes} panes)",
            zh_cn: "已打开启动配置“{name}”（{tabs} 个标签，{panes} 个窗格）",
        },
        LaunchRestrictedToast => "launch.restricted_toast" (fn launch_restricted_toast(name)) {
            en: "Opened '{name}' in Restricted Mode (skipped startup commands and env overrides)",
            zh_cn: "已以受限模式打开“{name}”（已跳过启动命令和环境变量覆盖）",
        },
        LaunchNotFoundToast => "launch.not_found_toast" (fn launch_not_found_toast(name)) {
            en: "Launch config '{name}' was not found",
            zh_cn: "未找到启动配置“{name}”",
        },
        LaunchDeletedToast => "launch.deleted_toast" (fn launch_deleted_toast(name)) {
            en: "Deleted launch config '{name}'",
            zh_cn: "已删除启动配置“{name}”",
        },
        LaunchSshDisabledToast => "launch.ssh_disabled_toast" (fn launch_ssh_disabled_toast(target)) {
            en: "Skipped SSH pane '{target}': SSH plugin is disabled",
            zh_cn: "已跳过 SSH 窗格“{target}”：SSH 插件未启用",
        },
        LaunchSshNotFoundToast => "launch.ssh_not_found_toast" (fn launch_ssh_not_found_toast(target)) {
            en: "Could not resolve SSH target '{target}'",
            zh_cn: "无法解析 SSH 目标“{target}”",
        },
        LaunchTrustRevokedToast => "launch.trust_revoked_toast" (fn launch_trust_revoked_toast(repo)) {
            en: "Revoked workspace trust for {repo}",
            zh_cn: "已撤销工作区信任：{repo}",
        },
        LaunchWorkspaceErrorToast => "launch.workspace_error_toast" (fn launch_workspace_error_toast(err)) {
            en: "Skipped `.pawsh/workspace.toml`: {err}",
            zh_cn: "已跳过 `.pawsh/workspace.toml`：{err}",
        },
        LaunchPersistErrorToast => "launch.persist_error_toast" (fn launch_persist_error_toast(err)) {
            en: "Failed to save launch configs: {err}",
            zh_cn: "保存启动配置失败：{err}",
        },
        LaunchTrustPersistErrorToast => "launch.trust_persist_error_toast" (fn launch_trust_persist_error_toast(err)) {
            en: "Failed to save workspace trust registry: {err}",
            zh_cn: "保存项目工作区信任记录失败：{err}",
        },
        LaunchStartupGuardBusyToast => "launch.startup_guard_busy_toast" (fn launch_startup_guard_busy_toast(cmd)) {
            en: "Paused guarded startup command while another confirmation dialog is open: {cmd}",
            zh_cn: "已有危险命令确认弹窗打开，已暂停执行启动命令：{cmd}",
        },
        LaunchPaletteTitle => "launch.palette.title" (fn launch_palette_title(name)) {
            en: "Launch: {name}",
            zh_cn: "启动配置：{name}",
        },
        LaunchPaletteRepoTitle => "launch.palette.repo_title" (fn launch_palette_repo_title(name, folder)) {
            en: "Launch: {name} ({folder})",
            zh_cn: "启动配置：{name}（{folder}）",
        },
        LaunchPaletteDescWithSummary => "launch.palette.desc_with_summary" (fn launch_palette_desc_with_summary(desc, summary)) {
            en: "{desc} ({summary})",
            zh_cn: "{desc}（{summary}）",
        },
        LaunchSaveTabFallback => "launch.save.tab_fallback" (fn launch_save_tab_fallback(index)) {
            en: "Tab {index}",
            zh_cn: "标签页 {index}",
        },
        LaunchSavePanesShort => "launch.save.panes_short" (fn launch_save_panes_short(panes)) {
            en: "{panes}p",
            zh_cn: "{panes} 窗格",
        },

        // Configurable Left / Right side-panel docking chrome & Command Palette labels (P5.7)
        PanelDockMoveLeft => "panel_dock.move_left" {
            en: "Move panel to Left",
            zh_cn: "移至左侧边栏",
        },
        PanelDockMoveRight => "panel_dock.move_right" {
            en: "Move panel to Right",
            zh_cn: "移至右侧边栏",
        },
        PanelDockMoveNamedLeft => "panel_dock.move_named_left" (fn panel_dock_move_named_left(panel)) {
            en: "Move {panel} to Left Side Panel",
            zh_cn: "将“{panel}”移至左侧边栏",
        },
        PanelDockMoveNamedRight => "panel_dock.move_named_right" (fn panel_dock_move_named_right(panel)) {
            en: "Move {panel} to Right Side Panel",
            zh_cn: "将“{panel}”移至右侧边栏",
        },
        PanelDockToggleNamed => "panel_dock.toggle_named" (fn panel_dock_toggle_named(panel)) {
            en: "Toggle {panel} Side Panel Position",
            zh_cn: "切换“{panel}”左右侧边栏位置",
        },
        PanelDockMoveLeftDesc => "panel_dock.move_left_desc" {
            en: "Dock this plugin panel on the left side of the workspace",
            zh_cn: "将该插件面板停靠在工作区左侧",
        },
        PanelDockMoveRightDesc => "panel_dock.move_right_desc" {
            en: "Dock this plugin panel on the right side of the workspace",
            zh_cn: "将该插件面板停靠在工作区右侧",
        },
        PanelDockToggleDesc => "panel_dock.toggle_desc" {
            en: "Switch this plugin panel between the left and right edges of the workspace",
            zh_cn: "在工作区左侧与右侧之间切换该插件面板的停靠位置",
        },

        // Post-update automatic rollback notice banner (P6.2)
        UpdateRollbackTitle => "update_rollback.title" {
            en: "Update Rolled Back Automatically",
            zh_cn: "更新已自动回滚",
        },
        UpdateRollbackBody => "update_rollback.body" (fn update_rollback_body(failed, restored)) {
            en: "Update to v{failed} did not start cleanly. Pawsh automatically restored v{restored}.",
            zh_cn: "更新至 v{failed} 后未能正常启动，Pawsh 已自动恢复至 v{restored}。",
        },
        UpdateRollbackBannerA11y => "update_rollback.banner_a11y" (fn update_rollback_banner_a11y(detail)) {
            en: "Automatic update rollback notice: {detail}",
            zh_cn: "自动更新回滚通知：{detail}",
        },
        UpdateRollbackViewReleases => "update_rollback.view_releases" {
            en: "View Releases",
            zh_cn: "查看发布页",
        },
        UpdateRollbackDismiss => "update_rollback.dismiss" {
            en: "Dismiss",
            zh_cn: "知道了",
        },

        // Unknown-keys & future-config-version non-fatal warning banner (P6.4)
        ConfigUnknownKeysTitle => "config_unknown_keys.title" {
            en: "Unknown keys in config.toml",
            zh_cn: "config.toml 包含未知配置项",
        },
        ConfigUnknownKeysFutureTitle => "config_unknown_keys.future_title" {
            en: "config.toml was saved by a newer version of Pawsh",
            zh_cn: "config.toml 由更新版本的 Pawsh 保存",
        },
        ConfigUnknownKeysCountBadge => "config_unknown_keys.count_badge" (fn config_unknown_keys_count_badge(count)) {
            en: "{count, plural, one {# unknown key} other {# unknown keys}}",
            zh_cn: "{count} 个未知配置项",
        },
        ConfigUnknownKeysFutureBadge => "config_unknown_keys.future_badge" (fn config_unknown_keys_future_badge(file_ver, supported_ver)) {
            en: "v{file_ver} > v{supported_ver}",
            zh_cn: "v{file_ver} > v{supported_ver}",
        },
        ConfigUnknownKeysDetail => "config_unknown_keys.detail" (fn config_unknown_keys_detail(keys)) {
            en: "Ignored for compatibility: {keys}",
            zh_cn: "已为兼容性忽略：{keys}",
        },
        ConfigUnknownKeysDetailMore => "config_unknown_keys.detail_more" (fn config_unknown_keys_detail_more(keys, remaining)) {
            en: "Ignored for compatibility: {keys} (+{remaining} more)",
            zh_cn: "已为兼容性忽略：{keys}（另有 {remaining} 项）",
        },
        ConfigUnknownKeysFutureDetail => "config_unknown_keys.future_detail" (fn config_unknown_keys_future_detail(file_ver, supported_ver)) {
            en: "Schema v{file_ver} exceeds v{supported_ver}; loaded best-effort without downgrading.",
            zh_cn: "配置版本 v{file_ver} 高于当前支持的 v{supported_ver}，已尽力加载且不会降级覆盖。",
        },
        ConfigUnknownKeysOpenConfig => "config_unknown_keys.open_config" {
            en: "Open config.toml",
            zh_cn: "打开 config.toml",
        },
        ConfigUnknownKeysDismiss => "config_unknown_keys.dismiss" {
            en: "Dismiss",
            zh_cn: "忽略",
        },
        ConfigUnknownKeysBannerA11y => "config_unknown_keys.banner_a11y" (fn config_unknown_keys_banner_a11y(detail)) {
            en: "Configuration warning: {detail}",
            zh_cn: "配置警告：{detail}",
        },

        // Settings bundle Export / Import / Reset feedback & file picker prompts (P6.4)
        SettingsBundleExportSuccess => "settings_bundle.export.success" (fn settings_bundle_export_success(path)) {
            en: "Settings exported to {path} (secrets excluded)",
            zh_cn: "配置已导出至 {path}（已排除敏感凭据）",
        },
        SettingsBundleExportSuccessRedacted => "settings_bundle.export.success_redacted" (fn settings_bundle_export_success_redacted(path, count)) {
            en: "Settings exported to {path} ({count, plural, one {# secret scrubbed} other {# secrets scrubbed}})",
            zh_cn: "配置已导出至 {path}（已脱敏 {count} 处敏感信息）",
        },
        SettingsBundleExportFailed => "settings_bundle.export.failed" (fn settings_bundle_export_failed(error)) {
            en: "Failed to export settings: {error}",
            zh_cn: "导出配置失败：{error}",
        },
        SettingsBundleImportPickerPrompt => "settings_bundle.import.picker_prompt" {
            en: "Select a Pawsh settings bundle (.zip) to import",
            zh_cn: "选择要导入的 Pawsh 配置包（.zip）",
        },
        SettingsBundleImportInspectFailed => "settings_bundle.import.inspect_failed" (fn settings_bundle_import_inspect_failed(error)) {
            en: "Invalid settings bundle: {error}",
            zh_cn: "无效的配置包：{error}",
        },
        SettingsBundleImportSuccess => "settings_bundle.import.success" (fn settings_bundle_import_success(count, backup)) {
            en: "Imported {count, plural, one {# file} other {# files}} · Backup saved to {backup}",
            zh_cn: "已导入 {count} 个配置文件 · 备份已保存至 {backup}",
        },
        SettingsBundleImportFailed => "settings_bundle.import.failed" (fn settings_bundle_import_failed(error)) {
            en: "Failed to import settings: {error}",
            zh_cn: "导入配置失败：{error}",
        },
        SettingsBundleResetSuccessWithBackup => "settings_bundle.reset.success_with_backup" (fn settings_bundle_reset_success_with_backup(backup)) {
            en: "All settings reset to defaults · Backup saved to {backup}",
            zh_cn: "所有设置已重置为默认值 · 备份已保存至 {backup}",
        },
        SettingsBundleResetSuccess => "settings_bundle.reset.success" {
            en: "All settings reset to defaults",
            zh_cn: "所有设置已重置为默认值",
        },
        SettingsBundleResetFailed => "settings_bundle.reset.failed" (fn settings_bundle_reset_failed(error)) {
            en: "Failed to reset settings: {error}",
            zh_cn: "重置设置失败：{error}",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn workbench_catalog_is_valid_and_covers_pane_modes() {
        pawsh_core::assert_catalog_valid!(WorkbenchKey);
        assert_eq!(
            WorkbenchKey::close_confirm_subtitle(1usize).format_static(Locale::En),
            "1 running session"
        );
        assert_eq!(
            WorkbenchKey::close_confirm_subtitle(4usize).format_static(Locale::En),
            "4 running sessions"
        );
        assert_eq!(
            WorkbenchKey::pane_paste_guard_line_count(1usize).format_static(Locale::En),
            "1 line"
        );
        assert_eq!(
            WorkbenchKey::pane_paste_guard_line_count(12usize).format_static(Locale::ZhCn),
            "12 行"
        );
        assert_eq!(
            WorkbenchKey::pane_vi_search_matches("err", 1usize).format_static(Locale::En),
            "/err (1 match)"
        );
        assert_eq!(
            WorkbenchKey::pane_vi_search_matches("err", 3usize).format_static(Locale::ZhCn),
            "/err (3 项匹配)"
        );
    }
}
