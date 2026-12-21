//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.containers`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "containers",
    Locale::En,
    &[
        // Sidebar header & filters
        ("sidebar.title", "Containers"),
        ("sidebar.search_placeholder", "Filter containers & pods…"),
        ("sidebar.filter_all", "All"),
        ("sidebar.filter_docker", "Docker"),
        ("sidebar.filter_podman", "Podman"),
        ("sidebar.filter_k8s", "Kubernetes"),
        ("sidebar.refreshing", "Refreshing…"),
        ("sidebar.section_docker", "Docker"),
        ("sidebar.section_podman", "Podman"),
        ("sidebar.section_k8s", "Kubernetes"),
        ("sidebar.compose_group", "Compose: {project}"),
        ("sidebar.ungrouped", "Standalone"),
        ("sidebar.kube_context", "Context"),
        ("sidebar.kube_namespace", "Namespace"),
        ("sidebar.all_namespaces", "All NS"),
        ("sidebar.default_namespace", "Default"),
        ("sidebar.action_exec", "Exec"),
        ("sidebar.action_logs", "Logs"),
        ("sidebar.containers_count", "{count} container(s)"),
        ("sidebar.not_installed", "{cli} CLI not found on PATH"),
        ("sidebar.daemon_offline", "{cli}: {error}"),
        ("sidebar.no_containers", "No containers found"),
        ("sidebar.no_contexts", "No kubeconfig contexts found"),
        ("sidebar.no_pods", "No pods found in this namespace"),
        (
            "sidebar.no_matches",
            "No containers or pods match \"{query}\"",
        ),
        ("sidebar.empty_title", "No container runtimes detected"),
        (
            "sidebar.empty_desc",
            "Install Docker, Podman, or kubectl.",
        ),
        ("sidebar.source_local", "Local"),
        ("sidebar.source_auto", "Auto"),
        ("sidebar.remote_banner", "Remote: {host}"),
        (
            "sidebar.remote_not_installed",
            "{cli} CLI not found on remote host",
        ),
        (
            "sidebar.remote_empty_title",
            "No container runtimes on remote host",
        ),
        (
            "sidebar.remote_empty_desc",
            "Docker, Podman, and kubectl were not found on {host}. Install one on the remote host or switch back to Local.",
        ),
        // States
        ("state.running", "Running"),
        ("state.paused", "Paused"),
        ("state.restarting", "Restarting"),
        ("state.created", "Created"),
        ("state.exited", "Exited"),
        ("state.dead", "Dead"),
        ("state.pending", "Pending"),
        ("state.succeeded", "Succeeded"),
        ("state.failed", "Failed"),
        ("state.unknown", "Unknown"),
        // Tooltips
        ("tooltip.toggle_sidebar", "Toggle Containers Sidebar"),
        ("tooltip.refresh", "Refresh Containers & Pods"),
        ("tooltip.close", "Close"),
        ("tooltip.clear", "Clear"),
        ("tooltip.exec_shell", "Open interactive shell (exec -it)"),
        ("tooltip.stream_logs", "Stream live logs (logs -f)"),
        ("tooltip.exec_split", "Open shell in split pane"),
        // Settings tab
        ("settings.tab_label", "Containers"),
        ("settings.sec_runtimes", "DETECTED RUNTIMES"),
        ("settings.sec_exec", "INTERACTIVE EXEC & LOGS"),
        ("settings.sec_discovery", "DISCOVERY & FILTERING"),
        ("settings.badge_available", "Detected"),
        ("settings.badge_missing", "Not Found"),
        ("settings.badge_error", "Offline"),
        ("settings.refresh_now", "Refresh Now"),
        ("settings.default_shell_title", "Default Shell"),
        ("settings.log_tail_title", "Initial Log Tail Lines"),
        ("settings.log_timestamps_title", "Show Log Timestamps"),
        ("settings.auto_refresh_title", "Auto-Refresh Interval"),
        ("settings.auto_refresh_off", "Manual"),
        ("settings.show_stopped_title", "Show Stopped Containers"),
        (
            "settings.all_namespaces_title",
            "Query All Kubernetes Namespaces",
        ),
        (
            "settings.remote_discovery_title",
            "Remote SSH Container Discovery",
        ),
        (
            "settings.follow_remote_title",
            "Follow Active Remote Session",
        ),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "containers",
    Locale::ZhCn,
    &[
        // Sidebar header & filters
        ("sidebar.title", "容器"),
        ("sidebar.search_placeholder", "筛选容器与 Pod…"),
        ("sidebar.filter_all", "全部"),
        ("sidebar.filter_docker", "Docker"),
        ("sidebar.filter_podman", "Podman"),
        ("sidebar.filter_k8s", "Kubernetes"),
        ("sidebar.refreshing", "正在刷新…"),
        ("sidebar.section_docker", "Docker"),
        ("sidebar.section_podman", "Podman"),
        ("sidebar.section_k8s", "Kubernetes"),
        ("sidebar.compose_group", "Compose：{project}"),
        ("sidebar.ungrouped", "独立容器"),
        ("sidebar.kube_context", "集群上下文"),
        ("sidebar.kube_namespace", "命名空间"),
        ("sidebar.all_namespaces", "全部命名空间"),
        ("sidebar.default_namespace", "默认"),
        ("sidebar.action_exec", "终端"),
        ("sidebar.action_logs", "日志"),
        ("sidebar.containers_count", "{count} 个容器"),
        ("sidebar.not_installed", "未在 PATH 中检测到 {cli}"),
        ("sidebar.daemon_offline", "{cli}：{error}"),
        ("sidebar.no_containers", "未发现容器"),
        ("sidebar.no_contexts", "未发现 kubeconfig 上下文"),
        ("sidebar.no_pods", "当前命名空间下暂无 Pod"),
        (
            "sidebar.no_matches",
            "未找到与 \"{query}\" 匹配的容器或 Pod",
        ),
        ("sidebar.empty_title", "未检测到容器运行时"),
        (
            "sidebar.empty_desc",
            "请先安装 Docker、Podman 或 kubectl。",
        ),
        ("sidebar.source_local", "本地"),
        ("sidebar.source_auto", "自动"),
        ("sidebar.remote_banner", "远程：{host}"),
        (
            "sidebar.remote_not_installed",
            "未在远程主机上检测到 {cli}",
        ),
        (
            "sidebar.remote_empty_title",
            "远程主机上未检测到容器运行时",
        ),
        (
            "sidebar.remote_empty_desc",
            "未在 {host} 上检测到 Docker、Podman 或 kubectl。请在远程主机安装或切换回本地。",
        ),
        // States
        ("state.running", "运行中"),
        ("state.paused", "已暂停"),
        ("state.restarting", "重启中"),
        ("state.created", "已创建"),
        ("state.exited", "已停止"),
        ("state.dead", "已失效"),
        ("state.pending", "等待中"),
        ("state.succeeded", "已完成"),
        ("state.failed", "失败"),
        ("state.unknown", "未知"),
        // Tooltips
        ("tooltip.toggle_sidebar", "切换容器侧边栏"),
        ("tooltip.refresh", "刷新容器与 Pod 列表"),
        ("tooltip.close", "关闭"),
        ("tooltip.clear", "清除"),
        ("tooltip.exec_shell", "打开交互式容器终端 (exec -it)"),
        ("tooltip.stream_logs", "实时查看容器日志 (logs -f)"),
        ("tooltip.exec_split", "在分屏中打开容器终端"),
        // Settings tab
        ("settings.tab_label", "容器"),
        ("settings.sec_runtimes", "已检测运行时"),
        ("settings.sec_exec", "交互式终端与日志"),
        ("settings.sec_discovery", "自动发现与筛选"),
        ("settings.badge_available", "已检测"),
        ("settings.badge_missing", "未安装"),
        ("settings.badge_error", "未连接"),
        ("settings.refresh_now", "立即刷新"),
        ("settings.default_shell_title", "默认 Shell"),
        ("settings.log_tail_title", "初始日志行数"),
        ("settings.log_timestamps_title", "显示日志时间戳"),
        ("settings.auto_refresh_title", "自动刷新间隔"),
        ("settings.auto_refresh_off", "仅手动"),
        ("settings.show_stopped_title", "显示已停止容器"),
        (
            "settings.all_namespaces_title",
            "查询所有 Kubernetes 命名空间",
        ),
        (
            "settings.remote_discovery_title",
            "远程 SSH 会话容器发现",
        ),
        (
            "settings.follow_remote_title",
            "跟随当前活动远程会话",
        ),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("category.containers", "Containers"),
        (
            "pawsh.containers.toggle_sidebar.title",
            "Toggle Containers Sidebar",
        ),
        (
            "pawsh.containers.toggle_sidebar.desc",
            "Show or hide the Docker, Podman & Kubernetes containers sidebar",
        ),
        (
            "pawsh.containers.refresh.title",
            "Refresh Containers & Pods",
        ),
        (
            "pawsh.containers.refresh.desc",
            "Re-scan Docker, Podman, and Kubernetes contexts and pods",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("category.containers", "容器"),
        ("pawsh.containers.toggle_sidebar.title", "切换容器侧边栏"),
        (
            "pawsh.containers.toggle_sidebar.desc",
            "显示或隐藏 Docker、Podman 与 Kubernetes 容器侧边栏",
        ),
        ("pawsh.containers.refresh.title", "刷新容器与 Pod"),
        (
            "pawsh.containers.refresh.desc",
            "重新扫描 Docker、Podman 与 Kubernetes 集群上下文和 Pod",
        ),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn en_and_zh_cn_translation_bundles_have_exact_key_parity() {
        let en_keys: BTreeSet<&str> = BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        let zh_keys: BTreeSet<&str> = BUNDLE_ZH_CN.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys, zh_keys, "containers EN/ZH keys must match 1:1");
        assert_eq!(en_keys.len(), BUNDLE_EN.entries.len());
        assert_eq!(zh_keys.len(), BUNDLE_ZH_CN.entries.len());
        assert!(BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));

        let cmd_en: BTreeSet<&str> = CMD_BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_BUNDLE_ZH_CN.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en, cmd_zh, "containers cmd EN/ZH keys must match 1:1");
        assert_eq!(cmd_en.len(), CMD_BUNDLE_EN.entries.len());
        assert_eq!(cmd_zh.len(), CMD_BUNDLE_ZH_CN.entries.len());
        assert!(CMD_BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(CMD_BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));
    }
}
