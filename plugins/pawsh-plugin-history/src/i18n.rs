//! Compile-time checked bilingual (`en` + `zh-CN`) catalog for `pawsh.history`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys under namespace `"history_panel"`.
    pub catalog HistoryPanelKey (namespace = "history_panel") {
        PanelTitle => "panel.title" {
            en: "History",
            zh_cn: "命令历史",
        },
        TooltipTogglePanel => "tooltip.toggle_panel" {
            en: "Toggle History Side Panel",
            zh_cn: "切换命令历史侧边栏",
        },
        TooltipMoveLeft => "tooltip.move_left" {
            en: "Move panel to Left",
            zh_cn: "移至左侧边栏",
        },
        TooltipMoveRight => "tooltip.move_right" {
            en: "Move panel to Right",
            zh_cn: "移至右侧边栏",
        },
        TooltipFetchRemote => "tooltip.fetch_remote" {
            en: "Fetch Remote Shell History",
            zh_cn: "拉取远程 Shell 历史",
        },
        TooltipFetchingRemote => "tooltip.fetching_remote" {
            en: "Fetching remote shell history…",
            zh_cn: "正在拉取远程 Shell 历史…",
        },
        TooltipClose => "tooltip.close" {
            en: "Close History Side Panel",
            zh_cn: "关闭命令历史侧边栏",
        },
        SearchPlaceholder => "search.placeholder" {
            en: "Search local & remote commands…",
            zh_cn: "搜索本地与远程命令…",
        },
        ClearSearch => "search.clear" {
            en: "Clear search",
            zh_cn: "清空搜索",
        },
        ScopeAll => "scope.all" {
            en: "All",
            zh_cn: "全部",
        },
        ScopeLocal => "scope.local" {
            en: "Local",
            zh_cn: "本地",
        },
        ScopeRemote => "scope.remote" {
            en: "Remote",
            zh_cn: "远程",
        },
        ScopeThisHost => "scope.this_host" {
            en: "This Host",
            zh_cn: "当前主机",
        },
        ScopeThisCwd => "scope.this_cwd" {
            en: "This CWD",
            zh_cn: "当前目录",
        },
        ScopeFailed => "scope.failed" {
            en: "Failed",
            zh_cn: "仅失败",
        },
        DateAll => "date.all" {
            en: "All Time",
            zh_cn: "全部时间",
        },
        DateToday => "date.today" {
            en: "Today",
            zh_cn: "今天",
        },
        Date7d => "date.7d" {
            en: "7d",
            zh_cn: "7 天",
        },
        Date30d => "date.30d" {
            en: "30d",
            zh_cn: "30 天",
        },
        SessionLocalBadge => "session.local_badge" {
            en: "Local",
            zh_cn: "本地",
        },
        SessionRemoteBadge => "session.remote_badge" {
            en: "Remote",
            zh_cn: "远程",
        },
        SessionNoActive => "session.none" {
            en: "No active session",
            zh_cn: "无活动会话",
        },
        ActionInsert => "action.insert" {
            en: "Insert into prompt (Enter)",
            zh_cn: "插入到提示符 (Enter)",
        },
        ActionRun => "action.run" {
            en: "Run command (Alt+Enter, guarded)",
            zh_cn: "运行命令 (Alt+Enter，受安全保护)",
        },
        ActionCopy => "action.copy" {
            en: "Copy command",
            zh_cn: "复制命令",
        },
        ActionDelete => "action.delete" {
            en: "Delete entry",
            zh_cn: "删除记录",
        },
        EmptyTitle => "empty.title" {
            en: "No matching commands",
            zh_cn: "暂无匹配的历史命令",
        },
        EmptyDesc => "empty.desc" {
            en: "Run commands in local or remote terminals, or fetch remote shell history from an active SSH session.",
            zh_cn: "在本地或远程终端执行命令，或从当前 SSH 会话拉取远程 Shell 历史。",
        },
        EmptyFetchRemoteAction => "empty.fetch_remote" {
            en: "Fetch Remote History",
            zh_cn: "拉取远程历史",
        },
        BannerFetching => "banner.fetching" (fn banner_fetching(host)) {
            en: "Fetching shell history from {host}…",
            zh_cn: "正在从 {host} 拉取 Shell 历史…",
        },
        ToastCopied => "toast.copied" {
            en: "Command copied to clipboard",
            zh_cn: "已复制命令到剪贴板",
        },
        ToastRemoteFetched => "toast.remote_fetched" (fn toast_remote_fetched(imported, host)) {
            en: "Imported {imported} commands from {host}",
            zh_cn: "已从 {host} 导入 {imported} 条历史命令",
        },
        ToastRemoteFetchedWithDedup => "toast.remote_fetched_dedup" (fn toast_remote_fetched_dedup(imported, dedup, host)) {
            en: "Imported {imported} commands from {host} ({dedup} already stored)",
            zh_cn: "已从 {host} 导入 {imported} 条历史命令（{dedup} 条已存在）",
        },
        ToastRemoteUpToDate => "toast.remote_up_to_date" (fn toast_remote_up_to_date(host)) {
            en: "Remote history for {host} is already up to date",
            zh_cn: "{host} 的远程历史已是最新",
        },
        ToastRemoteEmpty => "toast.remote_empty" (fn toast_remote_empty(host)) {
            en: "No shell history entries found on {host}",
            zh_cn: "在 {host} 上未找到 Shell 历史记录",
        },
        ToastRemoteUnavailable => "toast.remote_unavailable" {
            en: "Active session does not support remote history import (connect via SSH first)",
            zh_cn: "当前会话不支持拉取远程历史（请先连接 SSH 会话）",
        },
        ToastRemoteDisabled => "toast.remote_disabled" {
            en: "Remote history import is disabled in History Panel preferences",
            zh_cn: "已在历史侧栏设置中禁用远程历史拉取",
        },
        ToastRemoteFailed => "toast.remote_failed" (fn toast_remote_failed(host, error)) {
            en: "Failed to fetch remote history from {host}: {error}",
            zh_cn: "无法从 {host} 拉取远程历史：{error}",
        },
        ToastDeleteFailed => "toast.delete_failed" (fn toast_delete_failed(error)) {
            en: "Failed to delete history entry: {error}",
            zh_cn: "删除历史记录失败：{error}",
        },
        FooterHint => "footer.hint" {
            en: "Enter insert · Alt+Enter guarded run",
            zh_cn: "Enter 插入 · Alt+Enter 安全执行",
        },

        // Settings tab
        SettingsTabLabel => "settings.tab" {
            en: "History Panel",
            zh_cn: "命令历史侧栏",
        },
        SettingsSectionLayout => "settings.section.layout" {
            en: "Side Panel Layout & Defaults",
            zh_cn: "侧边栏布局与默认项",
        },
        SettingsDockSideTitle => "settings.dock_side.title" {
            en: "Dock Position",
            zh_cn: "停靠位置",
        },
        SettingsDockSideDesc => "settings.dock_side.desc" {
            en: "Choose whether the History side panel docks on the Left or Right side of the workspace",
            zh_cn: "选择命令历史侧边栏停靠在工作区的左侧还是右侧",
        },
        DockLeft => "dock.left" {
            en: "Left",
            zh_cn: "左侧",
        },
        DockRight => "dock.right" {
            en: "Right",
            zh_cn: "右侧",
        },
        SettingsDefaultScopeTitle => "settings.default_scope.title" {
            en: "Default Scope Filter",
            zh_cn: "默认筛选范围",
        },
        SettingsDefaultScopeDesc => "settings.default_scope.desc" {
            en: "Initial scope selected when opening the History side panel",
            zh_cn: "打开命令历史侧边栏时默认选中的筛选范围",
        },
        SettingsMaxRowsTitle => "settings.max_rows.title" {
            en: "Maximum Visible Entries",
            zh_cn: "最大显示条目数",
        },
        SettingsMaxRowsDesc => "settings.max_rows.desc" {
            en: "Maximum number of history entries rendered in the side panel list",
            zh_cn: "命令历史侧边栏列表中最多展示的历史记录条数",
        },
        SettingsSectionRemote => "settings.section.remote" {
            en: "Remote Session History",
            zh_cn: "远程会话历史",
        },
        SettingsRemoteFetchTitle => "settings.remote_fetch.title" {
            en: "Allow On-Demand Remote Shell History Import",
            zh_cn: "允许按需拉取远程 Shell 历史",
        },
        SettingsRemoteFetchDesc => "settings.remote_fetch.desc" {
            en: "Enable bounded read-only import of ~/.zsh_history, ~/.bash_history, and fish_history from active SSH sessions with mandatory secret redaction",
            zh_cn: "允许从当前 SSH 会话安全只读拉取 ~/.zsh_history、~/.bash_history 与 fish_history，并强制执行密钥脱敏",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command Palette metadata translations under namespace `"cmd"`.
    pub catalog HistoryPanelCmdKey (namespace = "cmd") {
        TogglePanelTitle => "pawsh.history.toggle_panel.title" {
            en: "Toggle History Side Panel",
            zh_cn: "切换命令历史侧边栏",
        },
        TogglePanelDesc => "pawsh.history.toggle_panel.desc" {
            en: "Show or hide the dockable local & remote command history side panel",
            zh_cn: "显示或隐藏可停靠的本地与远程命令历史侧边栏",
        },
        FetchRemoteTitle => "pawsh.history.fetch_remote.title" {
            en: "Fetch Remote Session History",
            zh_cn: "拉取远程会话历史",
        },
        FetchRemoteDesc => "pawsh.history.fetch_remote.desc" {
            en: "Import bounded shell history from the active SSH session with secret redaction",
            zh_cn: "从当前 SSH 会话安全拉取远程 Shell 历史并强制脱敏",
        },
        DockLeftTitle => "pawsh.history.dock_left.title" {
            en: "Move History Panel to Left Side",
            zh_cn: "将命令历史侧栏移至左侧",
        },
        DockLeftDesc => "pawsh.history.dock_left.desc" {
            en: "Dock the History side panel on the left edge of the workspace",
            zh_cn: "将命令历史侧边栏停靠在工作区左侧",
        },
        DockRightTitle => "pawsh.history.dock_right.title" {
            en: "Move History Panel to Right Side",
            zh_cn: "将命令历史侧栏移至右侧",
        },
        DockRightDesc => "pawsh.history.dock_right.desc" {
            en: "Dock the History side panel on the right edge of the workspace",
            zh_cn: "将命令历史侧边栏停靠在工作区右侧",
        },
        ToggleDockTitle => "pawsh.history.toggle_dock.title" {
            en: "Toggle History Panel Left / Right Position",
            zh_cn: "切换命令历史侧栏左/右停靠位置",
        },
        ToggleDockDesc => "pawsh.history.toggle_dock.desc" {
            en: "Switch the History side panel between the left and right edges",
            zh_cn: "在左侧与右侧之间切换命令历史侧边栏停靠位置",
        },
        OpenSettingsTitle => "pawsh.history.open_settings.title" {
            en: "History Side Panel Settings",
            zh_cn: "命令历史侧栏设置",
        },
        OpenSettingsDesc => "pawsh.history.open_settings.desc" {
            en: "Configure dock position, scope filters, visible row cap, and remote history import",
            zh_cn: "配置停靠位置、筛选范围、显示条目上限与远程历史拉取",
        },
    }
}

/// Combined bilingual bundles registered during `HistorySidePanelPlugin::init`.
pub const HISTORY_PANEL_BUNDLES: &[TranslationBundle] = &[
    HistoryPanelKey::BUNDLE_EN,
    HistoryPanelKey::BUNDLE_ZH_CN,
    HistoryPanelCmdKey::BUNDLE_EN,
    HistoryPanelCmdKey::BUNDLE_ZH_CN,
];
