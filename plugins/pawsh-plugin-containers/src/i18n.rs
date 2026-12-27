//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.containers`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation catalog for `"pawsh.containers"` (`containers.*` namespace).
    pub catalog ContainersKey (namespace = "containers") {
        // Sidebar header & filters
        SidebarTitle => "sidebar.title" {
            en: "Containers",
            zh_cn: "容器",
        },
        SidebarSearchPlaceholder => "sidebar.search_placeholder" {
            en: "Filter containers & pods…",
            zh_cn: "筛选容器与 Pod…",
        },
        SidebarFilterAll => "sidebar.filter_all" {
            en: "All",
            zh_cn: "全部",
        },
        SidebarFilterDocker => "sidebar.filter_docker" {
            en: "Docker",
            zh_cn: "Docker",
        },
        SidebarFilterPodman => "sidebar.filter_podman" {
            en: "Podman",
            zh_cn: "Podman",
        },
        SidebarFilterK8s => "sidebar.filter_k8s" {
            en: "Kubernetes",
            zh_cn: "Kubernetes",
        },
        SidebarRefreshing => "sidebar.refreshing" {
            en: "Refreshing…",
            zh_cn: "正在刷新…",
        },
        SidebarSectionDocker => "sidebar.section_docker" {
            en: "Docker",
            zh_cn: "Docker",
        },
        SidebarSectionPodman => "sidebar.section_podman" {
            en: "Podman",
            zh_cn: "Podman",
        },
        SidebarSectionK8s => "sidebar.section_k8s" {
            en: "Kubernetes",
            zh_cn: "Kubernetes",
        },
        SidebarComposeGroup => "sidebar.compose_group" (fn sidebar_compose_group(project)) {
            en: "Compose: {project}",
            zh_cn: "Compose：{project}",
        },
        SidebarUngrouped => "sidebar.ungrouped" {
            en: "Standalone",
            zh_cn: "独立容器",
        },
        SidebarKubeContext => "sidebar.kube_context" {
            en: "Context",
            zh_cn: "集群上下文",
        },
        SidebarKubeNamespace => "sidebar.kube_namespace" {
            en: "Namespace",
            zh_cn: "命名空间",
        },
        SidebarAllNamespaces => "sidebar.all_namespaces" {
            en: "All Namespaces",
            zh_cn: "全部命名空间",
        },
        SidebarDefaultNamespace => "sidebar.default_namespace" {
            en: "Default",
            zh_cn: "默认",
        },
        SidebarActionExec => "sidebar.action_exec" {
            en: "Exec",
            zh_cn: "终端",
        },
        SidebarActionLogs => "sidebar.action_logs" {
            en: "Logs",
            zh_cn: "日志",
        },
        SidebarContainersCount => "sidebar.containers_count" (fn sidebar_containers_count(count)) {
            en: "{count, plural, one {# container} other {# containers}}",
            zh_cn: "{count} 个容器",
        },
        SidebarNotInstalled => "sidebar.not_installed" (fn sidebar_not_installed(cli)) {
            en: "{cli} not found",
            zh_cn: "未检测到 {cli}",
        },
        SidebarDaemonOffline => "sidebar.daemon_offline" (fn sidebar_daemon_offline(cli, error)) {
            en: "{cli}: {error}",
            zh_cn: "{cli}：{error}",
        },
        SidebarNoContainers => "sidebar.no_containers" {
            en: "No containers found",
            zh_cn: "未发现容器",
        },
        SidebarNoContexts => "sidebar.no_contexts" {
            en: "No kubeconfig contexts found",
            zh_cn: "未发现 kubeconfig 上下文",
        },
        SidebarNoPods => "sidebar.no_pods" {
            en: "No pods found in this namespace",
            zh_cn: "当前命名空间下暂无 Pod",
        },
        SidebarNoMatches => "sidebar.no_matches" (fn sidebar_no_matches(query)) {
            en: "No containers or pods match \"{query}\"",
            zh_cn: "未找到与 \"{query}\" 匹配的容器或 Pod",
        },
        SidebarEmptyTitle => "sidebar.empty_title" {
            en: "No container runtimes detected",
            zh_cn: "未检测到容器运行时",
        },
        SidebarEmptyDesc => "sidebar.empty_desc" {
            en: "Install Docker, Podman, or kubectl.",
            zh_cn: "请先安装 Docker、Podman 或 kubectl。",
        },
        SidebarSourceLocal => "sidebar.source_local" {
            en: "Local",
            zh_cn: "本地",
        },
        SidebarSourceAuto => "sidebar.source_auto" {
            en: "Auto",
            zh_cn: "自动",
        },
        SidebarRemoteBanner => "sidebar.remote_banner" (fn sidebar_remote_banner(host)) {
            en: "Remote: {host}",
            zh_cn: "远程：{host}",
        },
        SidebarRemoteNotInstalled => "sidebar.remote_not_installed" (fn sidebar_remote_not_installed(cli)) {
            en: "{cli} not found on remote host",
            zh_cn: "远程主机未检测到 {cli}",
        },
        SidebarRemoteEmptyTitle => "sidebar.remote_empty_title" {
            en: "No container runtimes on remote host",
            zh_cn: "远程主机上未检测到容器运行时",
        },
        SidebarRemoteEmptyDesc => "sidebar.remote_empty_desc" (fn sidebar_remote_empty_desc(host)) {
            en: "No Docker, Podman, or kubectl found on {host}.",
            zh_cn: "{host} 未检测到 Docker、Podman 或 kubectl。",
        },

        // States
        StateRunning => "state.running" {
            en: "Running",
            zh_cn: "运行中",
        },
        StatePaused => "state.paused" {
            en: "Paused",
            zh_cn: "已暂停",
        },
        StateRestarting => "state.restarting" {
            en: "Restarting",
            zh_cn: "重启中",
        },
        StateCreated => "state.created" {
            en: "Created",
            zh_cn: "已创建",
        },
        StateExited => "state.exited" {
            en: "Exited",
            zh_cn: "已停止",
        },
        StateDead => "state.dead" {
            en: "Dead",
            zh_cn: "已失效",
        },
        StatePending => "state.pending" {
            en: "Pending",
            zh_cn: "等待中",
        },
        StateSucceeded => "state.succeeded" {
            en: "Succeeded",
            zh_cn: "已完成",
        },
        StateFailed => "state.failed" {
            en: "Failed",
            zh_cn: "失败",
        },
        StateUnknown => "state.unknown" {
            en: "Unknown",
            zh_cn: "未知",
        },

        // Tooltips
        TooltipToggleSidebar => "tooltip.toggle_sidebar" {
            en: "Toggle Containers Sidebar",
            zh_cn: "切换容器侧边栏",
        },
        TooltipRefresh => "tooltip.refresh" {
            en: "Refresh Containers & Pods",
            zh_cn: "刷新容器与 Pod 列表",
        },
        TooltipClose => "tooltip.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        TooltipClear => "tooltip.clear" {
            en: "Clear",
            zh_cn: "清除",
        },
        TooltipExecShell => "tooltip.exec_shell" {
            en: "Open Shell",
            zh_cn: "打开容器终端",
        },
        TooltipSwitchExecShell => "tooltip.switch_exec_shell" {
            en: "Switch to open shell",
            zh_cn: "切换到已打开的容器终端",
        },
        TooltipStreamLogs => "tooltip.stream_logs" {
            en: "View Logs",
            zh_cn: "查看容器日志",
        },
        TooltipSwitchLogs => "tooltip.switch_logs" {
            en: "Switch to open logs",
            zh_cn: "切换到已打开的容器日志",
        },
        TooltipExecSplit => "tooltip.exec_split" {
            en: "Open shell in split pane",
            zh_cn: "在分屏中打开容器终端",
        },

        // Settings tab
        SettingsTabLabel => "settings.tab_label" {
            en: "Containers",
            zh_cn: "容器",
        },
        SettingsSecRuntimes => "settings.sec_runtimes" {
            en: "DETECTED RUNTIMES",
            zh_cn: "已检测运行时",
        },
        SettingsSecExec => "settings.sec_exec" {
            en: "INTERACTIVE EXEC & LOGS",
            zh_cn: "交互式终端与日志",
        },
        SettingsSecDiscovery => "settings.sec_discovery" {
            en: "DISCOVERY & FILTERING",
            zh_cn: "自动发现与筛选",
        },
        SettingsBadgeAvailable => "settings.badge_available" {
            en: "Detected",
            zh_cn: "已检测",
        },
        SettingsBadgeMissing => "settings.badge_missing" {
            en: "Not Found",
            zh_cn: "未安装",
        },
        SettingsBadgeError => "settings.badge_error" {
            en: "Offline",
            zh_cn: "未连接",
        },
        SettingsRefreshNow => "settings.refresh_now" {
            en: "Refresh Now",
            zh_cn: "立即刷新",
        },
        SettingsDefaultShellTitle => "settings.default_shell_title" {
            en: "Default Shell",
            zh_cn: "默认 Shell",
        },
        SettingsLogTailTitle => "settings.log_tail_title" {
            en: "Log Tail Lines",
            zh_cn: "初始日志行数",
        },
        SettingsLogTimestampsTitle => "settings.log_timestamps_title" {
            en: "Show Log Timestamps",
            zh_cn: "显示日志时间戳",
        },
        SettingsAutoRefreshTitle => "settings.auto_refresh_title" {
            en: "Auto-Refresh Interval",
            zh_cn: "自动刷新间隔",
        },
        SettingsAutoRefreshOff => "settings.auto_refresh_off" {
            en: "Manual",
            zh_cn: "仅手动",
        },
        SettingsShowStoppedTitle => "settings.show_stopped_title" {
            en: "Show Stopped Containers",
            zh_cn: "显示已停止容器",
        },
        SettingsAllNamespacesTitle => "settings.all_namespaces_title" {
            en: "Show All Kubernetes Namespaces",
            zh_cn: "显示所有 Kubernetes 命名空间",
        },
        SettingsRemoteDiscoveryTitle => "settings.remote_discovery_title" {
            en: "Remote SSH Container Discovery",
            zh_cn: "远程 SSH 会话容器发现",
        },
        SettingsFollowRemoteTitle => "settings.follow_remote_title" {
            en: "Follow Active Remote Session",
            zh_cn: "跟随当前活动远程会话",
        },
        MenuOpenContainers => "menu.open_containers" {
            en: "Container / Kubernetes",
            zh_cn: "容器 / Kubernetes",
        },
        MenuOpenContainersDesc => "menu.open_containers_desc" {
            en: "Shell or logs for Docker, Podman & K8s",
            zh_cn: "打开 Docker、Podman 与 K8s 容器终端或日志",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command-palette translation catalog for `"pawsh.containers"` (`cmd.*` namespace).
    pub catalog ContainersCmdKey (namespace = "cmd") {
        CategoryContainers => "category.containers" {
            en: "Containers",
            zh_cn: "容器",
        },
        ToggleSidebarTitle => "pawsh.containers.toggle_sidebar.title" {
            en: "Toggle Containers Sidebar",
            zh_cn: "切换容器侧边栏",
        },
        ToggleSidebarDesc => "pawsh.containers.toggle_sidebar.desc" {
            en: "Show or hide the Docker, Podman & Kubernetes containers sidebar",
            zh_cn: "显示或隐藏 Docker、Podman 与 Kubernetes 容器侧边栏",
        },
        RefreshTitle => "pawsh.containers.refresh.title" {
            en: "Refresh Containers & Pods",
            zh_cn: "刷新容器与 Pod",
        },
        RefreshDesc => "pawsh.containers.refresh.desc" {
            en: "Re-scan Docker, Podman, and Kubernetes contexts and pods",
            zh_cn: "重新扫描 Docker、Podman 与 Kubernetes 集群上下文和 Pod",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = ContainersKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = ContainersKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = ContainersCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = ContainersCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_format_plurals() {
        pawsh_core::assert_catalog_valid!(ContainersKey);
        pawsh_core::assert_catalog_valid!(ContainersCmdKey);

        assert_eq!(
            ContainersKey::SettingsTabLabel.key(),
            "containers.settings.tab_label"
        );
        assert_eq!(
            ContainersKey::sidebar_containers_count(0usize).format_static(Locale::En),
            "0 containers"
        );
        assert_eq!(
            ContainersKey::sidebar_containers_count(1usize).format_static(Locale::En),
            "1 container"
        );
        assert_eq!(
            ContainersKey::sidebar_containers_count(5usize).format_static(Locale::En),
            "5 containers"
        );
        assert_eq!(
            ContainersKey::sidebar_containers_count(1usize).format_static(Locale::ZhCn),
            "1 个容器"
        );
    }
}
