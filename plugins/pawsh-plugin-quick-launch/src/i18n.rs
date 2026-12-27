//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.quick_launch`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI & OS right-click menu translation keys for `pawsh.quick_launch` (`quick_launch.*`).
    pub catalog QuickLaunchKey (namespace = "quick_launch") {
        PluginName => "plugin.name" {
            en: "Taskbar & Dock Quick Launch",
            zh_cn: "任务栏与程序坞快捷历史",
        },
        PluginDescription => "plugin.description" {
            en: "Publish recent & pinned folders and remote sessions to Windows Taskbar Jump Lists, macOS Dock menus, and Linux desktop quicklists.",
            zh_cn: "将最近与固定的目录和远程会话同步至 Windows 任务栏跳转列表、macOS 程序坞右键菜单与 Linux 桌面快捷操作。",
        },
        TabTitle => "tab.title" {
            en: "Quick Launch",
            zh_cn: "快捷历史",
        },

        // OS Right-Click Menu Labels
        OsCategoryPinned => "os.category.pinned" {
            en: "Pinned",
            zh_cn: "已固定",
        },
        OsCategoryRecent => "os.category.recent" {
            en: "Recent Sessions",
            zh_cn: "最近会话",
        },
        OsCategoryLaunchConfigs => "os.category.launch_configs" {
            en: "Launch Configs",
            zh_cn: "启动配置",
        },
        OsLaunchConfigDesc => "os.launch_config.desc" (fn os_launch_config_desc(name, tabs, panes)) {
            en: "Launch {name} ({tabs} tabs · {panes} panes)",
            zh_cn: "启动 {name}（{tabs} 个标签页 · {panes} 个窗格）",
        },
        OsLaunchConfigDescWithSummary => "os.launch_config.desc_with_summary" (fn os_launch_config_desc_with_summary(desc, tabs, panes)) {
            en: "{desc} ({tabs} tabs · {panes} panes)",
            zh_cn: "{desc}（{tabs} 个标签页 · {panes} 个窗格）",
        },
        OsTaskNewWindow => "os.task.new_window" {
            en: "New Window",
            zh_cn: "新建窗口",
        },
        OsTaskNewWindowDesc => "os.task.new_window_desc" {
            en: "Open a new Pawsh terminal window",
            zh_cn: "打开一个新的 Pawsh 终端窗口",
        },
        OsTaskNewTab => "os.task.new_tab" {
            en: "New Local Tab",
            zh_cn: "新建本地标签页",
        },
        OsTaskNewTabDesc => "os.task.new_tab_desc" {
            en: "Open a new local terminal tab in Pawsh",
            zh_cn: "在 Pawsh 中打开一个新的本地终端标签页",
        },
        OsTaskClearHistory => "os.task.clear_history" {
            en: "Clear Recent History",
            zh_cn: "清除最近历史",
        },

        // Settings Tab Sections & Controls
        SettingsSectionGeneral => "settings.section.general" {
            en: "TASKBAR & DOCK",
            zh_cn: "任务栏与程序坞",
        },
        SettingsEnabledTitle => "settings.enabled.title" {
            en: "Taskbar & Dock History",
            zh_cn: "启用任务栏与程序坞历史",
        },
        SettingsEnabledSubtitle => "settings.enabled.subtitle" {
            en: "Right-click Pawsh's pinned taskbar or dock icon to reopen recent folders and sessions",
            zh_cn: "右键点击固定在任务栏或程序坞中的 Pawsh 图标即可快速打开历史目录和会话",
        },
        SettingsPlatformWindows => "settings.platform.windows" {
            en: "Windows Taskbar Jump List",
            zh_cn: "Windows 任务栏跳转列表",
        },
        SettingsPlatformMacos => "settings.platform.macos" {
            en: "macOS Dock Menu & Recents",
            zh_cn: "macOS 程序坞右键菜单与最近项",
        },
        SettingsPlatformLinux => "settings.platform.linux" {
            en: "Linux XDG Desktop Quicklist",
            zh_cn: "Linux XDG 桌面快捷列表",
        },
        SettingsPlatformFlatpakHint => "settings.platform.flatpak_hint" {
            en: "Flatpak sandbox restricts host menu edits; in-app history still works.",
            zh_cn: "Flatpak 沙箱限制修改系统菜单，应用内历史仍可用。",
        },
        SettingsPlatformHintWindows => "settings.platform.hint.windows" {
            en: "Pin Pawsh to the Windows taskbar and right-click its icon to launch pinned or recent sessions even when Pawsh is closed.",
            zh_cn: "将 Pawsh 固定到 Windows 任务栏后，即使软件未运行，右键点击图标也能快速打开已固定或最近的会话。",
        },
        SettingsPlatformHintMacos => "settings.platform.hint.macos" {
            en: "Right-click Pawsh in the macOS Dock to jump directly to recent directories, SSH hosts, and containers.",
            zh_cn: "右键点击 macOS 程序坞中的 Pawsh 图标，即可快速直达最近目录、SSH 主机与容器会话。",
        },
        SettingsPlatformHintLinux => "settings.platform.hint.linux" {
            en: "Updates ~/.local/share/applications/pawsh.desktop actions for GNOME Dash, KDE Plasma Task Manager, Cinnamon, XFCE, and Plank.",
            zh_cn: "自动更新 ~/.local/share/applications/pawsh.desktop 快捷操作，兼容 GNOME、KDE Plasma、Cinnamon、XFCE 与 Plank。",
        },

        SettingsSectionBehavior => "settings.section.behavior" {
            en: "LAUNCH BEHAVIOR & LIMITS",
            zh_cn: "打开方式与数量上限",
        },
        SettingsOpenBehaviorTitle => "settings.open_behavior.title" {
            en: "Open Action",
            zh_cn: "打开方式",
        },
        SettingsOpenBehaviorReuse => "settings.open_behavior.reuse" {
            en: "New Tab in Active Window",
            zh_cn: "在当前窗口新建标签页",
        },
        SettingsOpenBehaviorNewWindow => "settings.open_behavior.new_window" {
            en: "New Window",
            zh_cn: "打开新窗口",
        },
        SettingsMaxItemsTitle => "settings.max_items.title" {
            en: "Max History Entries",
            zh_cn: "历史条数上限",
        },
        SettingsQuickTasksTitle => "settings.quick_tasks.title" {
            en: "Show Quick Tasks",
            zh_cn: "显示快捷任务",
        },
        SettingsShowLaunchConfigsTitle => "settings.show_launch_configs.title" {
            en: "Show Launch Configs",
            zh_cn: "显示启动配置",
        },
        SettingsSectionLaunchConfigs => "settings.section.launch_configs" {
            en: "LAUNCH CONFIGS & WORKSPACES",
            zh_cn: "启动配置与项目工作区",
        },
        SettingsLaunchConfigsEmpty => "settings.launch_configs.empty" {
            en: "No launch configs saved yet",
            zh_cn: "暂未保存启动配置",
        },
        SettingsLaunchConfigsSaveCurrent => "settings.launch_configs.save_current" {
            en: "Save Current Layout…",
            zh_cn: "保存当前布局…",
        },
        SettingsLaunchConfigsOpenTooltip => "settings.launch_configs.open_tooltip" {
            en: "Open launch config",
            zh_cn: "打开此启动配置",
        },
        SettingsLaunchConfigsRepoBadge => "settings.launch_configs.repo_badge" {
            en: "Project",
            zh_cn: "项目",
        },
        SettingsLaunchConfigsTrustedBadge => "settings.launch_configs.trusted_badge" {
            en: "Trusted",
            zh_cn: "已信任",
        },
        SettingsLaunchConfigsUntrustedBadge => "settings.launch_configs.untrusted_badge" {
            en: "Untrusted",
            zh_cn: "未信任",
        },
        SettingsLaunchConfigsTabsMeta => "settings.launch_configs.tabs_meta" (fn settings_launch_configs_tabs_meta(tabs, panes)) {
            en: "{tabs} tabs · {panes} panes",
            zh_cn: "{tabs} 个标签 · {panes} 个窗格",
        },

        SettingsSectionSources => "settings.section.sources" {
            en: "TRACKED SESSION SOURCES",
            zh_cn: "记录的会话来源",
        },
        SettingsTrackLocalTitle => "settings.track.local.title" {
            en: "Local Folders & Shells",
            zh_cn: "本地目录与 Shell",
        },
        SettingsTrackLocalSubtitle => "settings.track.local.subtitle" {
            en: "Track opened workspace folders and OSC 7 directory changes",
            zh_cn: "记录打开的工作目录及 OSC 7 目录切换",
        },
        SettingsTrackSshTitle => "settings.track.ssh.title" {
            en: "SSH Hosts",
            zh_cn: "SSH 主机",
        },
        SettingsTrackSshSubtitle => "settings.track.ssh.subtitle" {
            en: "Remember recently connected SSH servers (credentials stay in OS Vault)",
            zh_cn: "记录最近连接的 SSH 服务器（凭据始终保存在系统钥匙串）",
        },
        SettingsTrackOtherTitle => "settings.track.other.title" {
            en: "Other Transports",
            zh_cn: "其他传输协议",
        },
        SettingsTrackOtherSubtitle => "settings.track.other.subtitle" {
            en: "Include Docker, Podman, Kubernetes, serial ports, and remote multiplexers",
            zh_cn: "包含 Docker、Podman、Kubernetes、串口与远程复用器会话",
        },

        SettingsSectionHistory => "settings.section.history" {
            en: "QUICK-LAUNCH HISTORY",
            zh_cn: "快捷启动历史",
        },
        SettingsHistoryCount => "settings.history.count" (fn settings_history_count(count)) {
            en: "{count} saved",
            zh_cn: "共 {count} 条",
        },
        SettingsHistoryEmptyTitle => "settings.history.empty.title" {
            en: "No quick-launch history yet",
            zh_cn: "暂无快捷启动历史",
        },
        SettingsHistoryEmptyDesc => "settings.history.empty.desc" {
            en: "Open a local folder, SSH host, or container session and it will appear here and in your OS taskbar/dock right-click menu.",
            zh_cn: "打开任意本地目录、SSH 主机或容器会话后，条目将自动出现在这里以及系统任务栏/程序坞的右键菜单中。",
        },
        SettingsHistoryPinnedBadge => "settings.history.pinned" {
            en: "Pinned",
            zh_cn: "已固定",
        },
        SettingsHistoryOpenTooltip => "settings.history.open_tooltip" {
            en: "Open session",
            zh_cn: "打开会话",
        },
        SettingsHistoryPinTooltip => "settings.history.pin_tooltip" {
            en: "Pin to menu",
            zh_cn: "固定到菜单",
        },
        SettingsHistoryUnpinTooltip => "settings.history.unpin_tooltip" {
            en: "Unpin entry",
            zh_cn: "取消固定",
        },
        SettingsHistoryRemoveTooltip => "settings.history.remove_tooltip" {
            en: "Remove from history",
            zh_cn: "从历史中移除",
        },
        SettingsHistoryClear => "settings.history.clear" {
            en: "Clear",
            zh_cn: "清空",
        },
        SettingsSyncNow => "settings.sync_now" {
            en: "Sync Menu",
            zh_cn: "同步系统菜单",
        },
        SettingsSyncedBadge => "settings.synced_badge" {
            en: "Synced",
            zh_cn: "已同步",
        },
        SettingsReset => "settings.reset" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },
    }
}

/// Combined English (`en`) and Simplified Chinese (`zh-CN`) bundles for `pawsh.quick_launch`.
pub const BUNDLES: &[TranslationBundle] = QuickLaunchKey::BUNDLES;
