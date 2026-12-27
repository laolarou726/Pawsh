//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.containers`.

use pawsh_core::{FormattedMessage, TranslationBundle};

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
        SidebarFilterNerdctl => "sidebar.filter_nerdctl" {
            en: "nerdctl",
            zh_cn: "nerdctl",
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
        SidebarSectionNerdctl => "sidebar.section_nerdctl" {
            en: "nerdctl",
            zh_cn: "nerdctl",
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

        // Lifecycle, inspect, stats & port-forward actions
        ActionStart => "action.start" {
            en: "Start",
            zh_cn: "启动",
        },
        ActionStop => "action.stop" {
            en: "Stop",
            zh_cn: "停止",
        },
        ActionRestart => "action.restart" {
            en: "Restart",
            zh_cn: "重启",
        },
        ActionRemove => "action.remove" {
            en: "Remove",
            zh_cn: "移除",
        },
        ActionDeletePod => "action.delete_pod" {
            en: "Delete Pod",
            zh_cn: "删除 Pod",
        },
        ActionInspect => "action.inspect" {
            en: "Inspect",
            zh_cn: "详情",
        },
        ActionStats => "action.stats" {
            en: "Stats",
            zh_cn: "监控",
        },
        ActionPorts => "action.ports" {
            en: "Ports",
            zh_cn: "端口",
        },
        ActionPortForward => "action.port_forward" {
            en: "Port Forward",
            zh_cn: "端口转发",
        },
        ActionOpenBrowser => "action.open_browser" {
            en: "Open in Browser",
            zh_cn: "在浏览器中打开",
        },
        ActionCopyUrl => "action.copy_url" {
            en: "Copy URL",
            zh_cn: "复制链接",
        },
        ActionCopyAddress => "action.copy_address" {
            en: "Copy Address",
            zh_cn: "复制地址",
        },
        ActionCopyJson => "action.copy_json" {
            en: "Copy JSON",
            zh_cn: "复制 JSON",
        },
        ActionStartForward => "action.start_forward" {
            en: "Start Forward",
            zh_cn: "开始转发",
        },
        ActionStopForward => "action.stop_forward" {
            en: "Stop Forward",
            zh_cn: "停止转发",
        },
        ActionWorking => "action.working" {
            en: "Working…",
            zh_cn: "处理中…",
        },

        // Action & operation feedback banners
        FeedbackStarted => "feedback.started" (fn feedback_started(name)) {
            en: "Started {name}",
            zh_cn: "已启动 {name}",
        },
        FeedbackStopped => "feedback.stopped" (fn feedback_stopped(name)) {
            en: "Stopped {name}",
            zh_cn: "已停止 {name}",
        },
        FeedbackRestarted => "feedback.restarted" (fn feedback_restarted(name)) {
            en: "Restarted {name}",
            zh_cn: "已重启 {name}",
        },
        FeedbackRemoved => "feedback.removed" (fn feedback_removed(name)) {
            en: "Removed {name}",
            zh_cn: "已移除 {name}",
        },
        FeedbackDeletedPod => "feedback.deleted_pod" (fn feedback_deleted_pod(name)) {
            en: "Deleted pod {name}",
            zh_cn: "已删除 Pod {name}",
        },
        FeedbackActionFailed => "feedback.action_failed" (fn feedback_action_failed(action, name, error)) {
            en: "{action} {name} failed: {error}",
            zh_cn: "{action} {name} 失败：{error}",
        },
        FeedbackCopied => "feedback.copied" (fn feedback_copied(value)) {
            en: "Copied {value}",
            zh_cn: "已复制 {value}",
        },
        FeedbackCopiedInspectJson => "feedback.copied_inspect_json" {
            en: "Copied inspect JSON",
            zh_cn: "已复制详情 JSON",
        },
        FeedbackBrowserFailed => "feedback.browser_failed" (fn feedback_browser_failed(error)) {
            en: "Failed to open browser: {error}",
            zh_cn: "打开浏览器失败：{error}",
        },
        FeedbackForwardStarted => "feedback.forward_started" (fn feedback_forward_started(local, remote)) {
            en: "Forwarding 127.0.0.1:{local} -> {remote}",
            zh_cn: "正在转发 127.0.0.1:{local} -> {remote}",
        },
        FeedbackForwardStopped => "feedback.forward_stopped" (fn feedback_forward_stopped(pod)) {
            en: "Stopped port-forward for {pod}",
            zh_cn: "已停止 {pod} 的端口转发",
        },
        FeedbackForwardStoppedAll => "feedback.forward_stopped_all" (fn feedback_forward_stopped_all(count)) {
            en: "{count, plural, one {Stopped # port-forward} other {Stopped # port-forwards}}",
            zh_cn: "已停止 {count} 个端口转发",
        },
        FeedbackForwardFailed => "feedback.forward_failed" (fn feedback_forward_failed(error)) {
            en: "Port-forward failed: {error}",
            zh_cn: "端口转发失败：{error}",
        },

        // Remove confirmation modal
        RemoveModalTitleContainer => "remove_modal.title_container" {
            en: "Remove Container",
            zh_cn: "移除容器",
        },
        RemoveModalTitlePod => "remove_modal.title_pod" {
            en: "Delete Kubernetes Pod",
            zh_cn: "删除 Kubernetes Pod",
        },
        RemoveModalWarnContainer => "remove_modal.warn_container" (fn remove_modal_warn_container(name)) {
            en: "Remove container \"{name}\"? This action cannot be undone.",
            zh_cn: "确定要移除容器 \"{name}\" 吗？此操作无法撤销。",
        },
        RemoveModalWarnPod => "remove_modal.warn_pod" (fn remove_modal_warn_pod(name, namespace)) {
            en: "Delete pod \"{name}\" in namespace \"{namespace}\"? Managing controllers may recreate it.",
            zh_cn: "确定要删除命名空间 \"{namespace}\" 中的 Pod \"{name}\" 吗？控制器可能会重新创建它。",
        },
        RemoveModalForceLabel => "remove_modal.force_label" {
            en: "Force remove (kill if running)",
            zh_cn: "强制移除（若正在运行则立即终止）",
        },
        RemoveModalForcePodLabel => "remove_modal.force_pod_label" {
            en: "Force delete immediately (grace-period=0)",
            zh_cn: "立即强制删除（grace-period=0）",
        },
        RemoveModalTargetLabel => "remove_modal.target_label" {
            en: "Target",
            zh_cn: "目标",
        },
        RemoveModalRuntimeLabel => "remove_modal.runtime_label" {
            en: "Runtime",
            zh_cn: "运行时",
        },
        RemoveModalScopeLabel => "remove_modal.scope_label" {
            en: "Host",
            zh_cn: "主机",
        },
        RemoveModalStateLabel => "remove_modal.state_label" {
            en: "State",
            zh_cn: "状态",
        },

        // Inspect modal
        InspectModalTitle => "inspect_modal.title" (fn inspect_modal_title(name)) {
            en: "Inspect · {name}",
            zh_cn: "详情 · {name}",
        },
        InspectSearchPlaceholder => "inspect_modal.search_placeholder" {
            en: "Filter JSON keys or values…",
            zh_cn: "筛选 JSON 键或值…",
        },
        InspectLoading => "inspect_modal.loading" {
            en: "Loading inspect metadata…",
            zh_cn: "正在加载详情元数据…",
        },
        InspectTruncatedBanner => "inspect_modal.truncated_banner" (fn inspect_truncated_banner(mb)) {
            en: "Output exceeded the {mb} MiB safety cap and was truncated.",
            zh_cn: "输出超过了 {mb} MiB 安全上限，已自动截断。",
        },
        InspectLinesCount => "inspect_modal.lines_count" (fn inspect_lines_count(matched, total)) {
            en: "{matched} / {total} lines",
            zh_cn: "{matched} / {total} 行",
        },
        InspectRenderCapped => "inspect_modal.render_capped" (fn inspect_render_capped(shown, total)) {
            en: "Showing first {shown} of {total} matching lines. Refine search or copy full JSON.",
            zh_cn: "仅显示前 {shown} / {total} 条匹配行，请缩小搜索范围或复制完整 JSON。",
        },
        InspectNoMatches => "inspect_modal.no_matches" {
            en: "No lines match the current filter",
            zh_cn: "没有匹配当前筛选条件的行",
        },
        InspectMetaImage => "inspect_modal.meta_image" {
            en: "Image",
            zh_cn: "镜像",
        },
        InspectMetaStatus => "inspect_modal.meta_status" {
            en: "Status",
            zh_cn: "状态",
        },
        InspectMetaIp => "inspect_modal.meta_ip" {
            en: "IP",
            zh_cn: "IP 地址",
        },
        InspectMetaCreated => "inspect_modal.meta_created" {
            en: "Created",
            zh_cn: "创建时间",
        },
        InspectMetaRestarts => "inspect_modal.meta_restarts" {
            en: "Restarts",
            zh_cn: "重启次数",
        },
        InspectMetaEnvMounts => "inspect_modal.meta_env_mounts" (fn inspect_meta_env_mounts(env, mounts)) {
            en: "{env} env · {mounts} mounts",
            zh_cn: "{env} 环境变量 · {mounts} 挂载",
        },

        // Live stats modal
        StatsModalTitle => "stats_modal.title" (fn stats_modal_title(name)) {
            en: "Live Stats · {name}",
            zh_cn: "实时监控 · {name}",
        },
        StatsLiveBadge => "stats_modal.live_badge" {
            en: "Live · 2s",
            zh_cn: "实时 · 2秒",
        },
        StatsLoading => "stats_modal.loading" {
            en: "Collecting resource metrics…",
            zh_cn: "正在采集资源指标…",
        },
        StatsCpuLabel => "stats_modal.cpu_label" {
            en: "CPU",
            zh_cn: "CPU",
        },
        StatsMemoryLabel => "stats_modal.memory_label" {
            en: "Memory",
            zh_cn: "内存",
        },
        StatsNetIoLabel => "stats_modal.net_io_label" {
            en: "Network I/O",
            zh_cn: "网络 I/O",
        },
        StatsBlockIoLabel => "stats_modal.block_io_label" {
            en: "Block I/O",
            zh_cn: "磁盘 I/O",
        },
        StatsPidsLabel => "stats_modal.pids_label" {
            en: "PIDs",
            zh_cn: "进程数",
        },
        StatsKubeHint => "stats_modal.kube_hint" {
            en: "Metrics via kubectl top pod (requires cluster metrics-server).",
            zh_cn: "指标来自 kubectl top pod（需集群安装 metrics-server）。",
        },
        StatsPollingStoppedHint => "stats_modal.polling_stopped_hint" {
            en: "Polling stops automatically when this dialog closes.",
            zh_cn: "关闭此窗口后将自动停止轮询。",
        },

        // Published ports & kubectl port-forward modal
        PortsModalTitle => "ports_modal.title" (fn ports_modal_title(name)) {
            en: "Ports · {name}",
            zh_cn: "端口 · {name}",
        },
        PortForwardModalTitle => "port_forward.title" (fn port_forward_title(name)) {
            en: "Port Forward · {name}",
            zh_cn: "端口转发 · {name}",
        },
        PortsEmpty => "ports_modal.empty" {
            en: "No published host ports on this container.",
            zh_cn: "此容器没有发布到主机的端口。",
        },
        PortsPublishedHeader => "ports_modal.published_header" {
            en: "PUBLISHED PORTS",
            zh_cn: "已发布端口",
        },
        PortForwardActiveHeader => "port_forward.active_header" {
            en: "ACTIVE PORT FORWARDS",
            zh_cn: "活动端口转发",
        },
        PortForwardNewHeader => "port_forward.new_header" {
            en: "NEW KUBECTL PORT-FORWARD",
            zh_cn: "新建 kubectl 端口转发",
        },
        PortForwardLocalPort => "port_forward.local_port" {
            en: "Local Port",
            zh_cn: "本地端口",
        },
        PortForwardRemotePort => "port_forward.remote_port" {
            en: "Pod Port",
            zh_cn: "Pod 端口",
        },
        PortForwardLocalPlaceholder => "port_forward.local_placeholder" {
            en: "8080 (0 = auto)",
            zh_cn: "8080（0 为自动）",
        },
        PortForwardRemotePlaceholder => "port_forward.remote_placeholder" {
            en: "80",
            zh_cn: "80",
        },
        PortForwardStateStarting => "port_forward.state_starting" {
            en: "Starting…",
            zh_cn: "启动中…",
        },
        PortForwardStateActive => "port_forward.state_active" {
            en: "Forwarding",
            zh_cn: "转发中",
        },
        PortForwardStateFailed => "port_forward.state_failed" {
            en: "Failed",
            zh_cn: "失败",
        },
        PortForwardStateStopped => "port_forward.state_stopped" {
            en: "Stopped",
            zh_cn: "已停止",
        },
        PortForwardNoActive => "port_forward.no_active" {
            en: "No active port-forward tunnels for this pod.",
            zh_cn: "此 Pod 当前没有活动的端口转发隧道。",
        },
        PortForwardRemoteUnsupported => "port_forward.remote_unsupported" {
            en: "Managed kubectl port-forward binds local loopback ports and is only available for Local kubeconfig sessions.",
            zh_cn: "托管 kubectl 端口转发绑定本地回环端口，仅适用于本地 kubeconfig 会话。",
        },
        PortForwardInvalidRemotePort => "port_forward.invalid_remote_port" {
            en: "Enter a valid pod port (1–65535).",
            zh_cn: "请输入有效的 Pod 端口（1–65535）。",
        },
        PortForwardInvalidLocalPort => "port_forward.invalid_local_port" {
            en: "Enter a valid local port (0–65535).",
            zh_cn: "请输入有效的本地端口（0–65535）。",
        },
        PortForwardStartupTimeout => "port_forward.startup_timeout" (fn port_forward_startup_timeout(secs)) {
            en: "Port-forward timed out after {secs}s waiting to become ready",
            zh_cn: "端口转发等待就绪超时（{secs} 秒）",
        },
        PortForwardStartupTimeoutDetail => "port_forward.startup_timeout_detail" (fn port_forward_startup_timeout_detail(secs, detail)) {
            en: "Port-forward timed out after {secs}s: {detail}",
            zh_cn: "端口转发等待就绪超时（{secs} 秒）：{detail}",
        },
        PortForwardErrKubectlMissing => "port_forward.err_kubectl_missing" (fn port_forward_err_kubectl_missing(binary)) {
            en: "'{binary}' was not found on PATH; install kubectl or configure its path in Preferences -> Containers",
            zh_cn: "未在 PATH 中找到 '{binary}'；请安装 kubectl 或在偏好设置 -> 容器中配置路径",
        },
        UrlErrEmpty => "url.err_empty" {
            en: "URL must not be empty",
            zh_cn: "URL 不能为空",
        },
        UrlErrScheme => "url.err_scheme" {
            en: "Only http:// and https:// URLs can be opened in browser",
            zh_cn: "仅支持在浏览器中打开 http:// 或 https:// 链接",
        },
        UrlErrInvalidChars => "url.err_invalid_chars" {
            en: "URL contains invalid control, whitespace, quote, or path characters",
            zh_cn: "URL 包含无效的控制字符、空白、引号或非法字符",
        },
        UrlErrInvalidAuthority => "url.err_invalid_authority" {
            en: "URL must include a valid host",
            zh_cn: "URL 必须包含有效的主机地址",
        },
        ErrBinaryMissing => "error.binary_missing" (fn err_binary_missing(binary)) {
            en: "'{binary}' was not found on PATH; install it or configure its path in Preferences -> Containers",
            zh_cn: "未在 PATH 中找到 '{binary}'；请安装或在偏好设置 -> 容器中配置路径",
        },
        ErrCommandTimeout => "error.command_timeout" (fn err_command_timeout(command, secs)) {
            en: "'{command}' timed out after {secs}s",
            zh_cn: "'{command}' 执行超时（{secs} 秒）",
        },
        ErrRemoteRunnerUnavailable => "error.remote_runner_unavailable" {
            en: "Remote SSH command runner is unavailable; enable the SSH plugin",
            zh_cn: "远程 SSH 命令执行器不可用，请启用 SSH 插件",
        },
        ErrRemoteSessionDisconnected => "error.remote_session_disconnected" {
            en: "Remote SSH session is not connected",
            zh_cn: "远程 SSH 会话未连接",
        },
        ErrPodLifecycleUnsupported => "error.pod_lifecycle_unsupported" (fn err_pod_lifecycle_unsupported(action)) {
            en: "{action} is not supported for Kubernetes pods; only Delete Pod is available",
            zh_cn: "Kubernetes Pod 不支持「{action}」，仅支持删除 Pod",
        },
        SidebarActiveForwardsTitle => "sidebar.active_forwards_title" {
            en: "Active Port Forwards",
            zh_cn: "活动端口转发",
        },
        SidebarStopAllForwards => "sidebar.stop_all_forwards" {
            en: "Stop All",
            zh_cn: "全部停止",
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

/// Resolves a typed [`ContainersKey`] outside of a GPUI render pass (e.g. validation errors,
/// action feedback banners) using the active global locale with compile-time static fallback.
#[inline]
pub fn localize(key: ContainersKey) -> String {
    pawsh_core::global_i18n().snapshot().msg(key).into_owned()
}

/// Formats a typed [`ContainersKey`] message outside of a GPUI render pass with locale-aware
/// CLDR pluralization and compile-time static fallback.
#[inline]
pub fn localize_fmt<const N: usize>(msg: FormattedMessage<'_, ContainersKey, N>) -> String {
    pawsh_core::global_i18n().snapshot().fmt(msg)
}

#[cfg(test)]
pub(crate) mod test_locale {
    use pawsh_core::Locale;
    use std::sync::OnceLock;
    use tokio::sync::{Mutex, MutexGuard};

    fn lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    pub(crate) struct TestLocaleGuard {
        prev: Locale,
        _guard: MutexGuard<'static, ()>,
    }

    impl Drop for TestLocaleGuard {
        fn drop(&mut self) {
            let _ = pawsh_core::set_global_locale(self.prev);
        }
    }

    pub(crate) fn set_blocking(locale: Locale) -> TestLocaleGuard {
        let guard = lock().blocking_lock();
        let prev = pawsh_core::current_locale();
        let _ = pawsh_core::set_global_locale(locale);
        TestLocaleGuard {
            prev,
            _guard: guard,
        }
    }

    pub(crate) async fn set_async(locale: Locale) -> TestLocaleGuard {
        let guard = lock().lock().await;
        let prev = pawsh_core::current_locale();
        let _ = pawsh_core::set_global_locale(locale);
        TestLocaleGuard {
            prev,
            _guard: guard,
        }
    }
}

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
        assert_eq!(
            ContainersKey::feedback_forward_stopped_all(1usize).format_static(Locale::En),
            "Stopped 1 port-forward"
        );
        assert_eq!(
            ContainersKey::feedback_forward_stopped_all(3usize).format_static(Locale::En),
            "Stopped 3 port-forwards"
        );
        assert_eq!(
            ContainersKey::feedback_forward_stopped_all(3usize).format_static(Locale::ZhCn),
            "已停止 3 个端口转发"
        );
    }
}
