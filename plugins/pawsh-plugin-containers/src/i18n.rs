//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.containers`.

use pawsh_core::{FormattedMessage, TranslationBundle};

pawsh_core::define_catalog! {
    /// Typed translation catalog for `"pawsh.containers"` (`containers.*` namespace).
    pub catalog ContainersKey (namespace = "containers", catalog = "containers") {
        // Sidebar header & filters
        SidebarTitle => "sidebar.title",
        SidebarSearchPlaceholder => "sidebar.search_placeholder",
        SidebarFilterAll => "sidebar.filter_all",
        SidebarFilterDocker => "sidebar.filter_docker",
        SidebarFilterPodman => "sidebar.filter_podman",
        SidebarFilterNerdctl => "sidebar.filter_nerdctl",
        SidebarFilterK8s => "sidebar.filter_k8s",
        SidebarRefreshing => "sidebar.refreshing",
        SidebarSectionDocker => "sidebar.section_docker",
        SidebarSectionPodman => "sidebar.section_podman",
        SidebarSectionNerdctl => "sidebar.section_nerdctl",
        SidebarSectionK8s => "sidebar.section_k8s",
        SidebarComposeGroup => "sidebar.compose_group" (fn sidebar_compose_group(project)),
        SidebarUngrouped => "sidebar.ungrouped",
        SidebarKubeContext => "sidebar.kube_context",
        SidebarKubeNamespace => "sidebar.kube_namespace",
        SidebarAllNamespaces => "sidebar.all_namespaces",
        SidebarDefaultNamespace => "sidebar.default_namespace",
        SidebarActionExec => "sidebar.action_exec",
        SidebarActionLogs => "sidebar.action_logs",
        SidebarContainersCount => "sidebar.containers_count" (fn sidebar_containers_count(count)),
        SidebarNotInstalled => "sidebar.not_installed" (fn sidebar_not_installed(cli)),
        SidebarDaemonOffline => "sidebar.daemon_offline" (fn sidebar_daemon_offline(cli, error)),
        SidebarNoContainers => "sidebar.no_containers",
        SidebarNoContexts => "sidebar.no_contexts",
        SidebarNoPods => "sidebar.no_pods",
        SidebarNoMatches => "sidebar.no_matches" (fn sidebar_no_matches(query)),
        SidebarEmptyTitle => "sidebar.empty_title",
        SidebarEmptyDesc => "sidebar.empty_desc",
        SidebarSourceLocal => "sidebar.source_local",
        SidebarSourceAuto => "sidebar.source_auto",
        SidebarRemoteBanner => "sidebar.remote_banner" (fn sidebar_remote_banner(host)),
        SidebarRemoteNotInstalled => "sidebar.remote_not_installed" (fn sidebar_remote_not_installed(cli)),
        SidebarRemoteEmptyTitle => "sidebar.remote_empty_title",
        SidebarRemoteEmptyDesc => "sidebar.remote_empty_desc" (fn sidebar_remote_empty_desc(host)),

        // States
        StateRunning => "state.running",
        StatePaused => "state.paused",
        StateRestarting => "state.restarting",
        StateCreated => "state.created",
        StateExited => "state.exited",
        StateDead => "state.dead",
        StatePending => "state.pending",
        StateSucceeded => "state.succeeded",
        StateFailed => "state.failed",
        StateUnknown => "state.unknown",

        // Tooltips
        TooltipToggleSidebar => "tooltip.toggle_sidebar",
        TooltipRefresh => "tooltip.refresh",
        TooltipClose => "tooltip.close",
        TooltipClear => "tooltip.clear",
        TooltipExecShell => "tooltip.exec_shell",
        TooltipSwitchExecShell => "tooltip.switch_exec_shell",
        TooltipStreamLogs => "tooltip.stream_logs",
        TooltipSwitchLogs => "tooltip.switch_logs",
        TooltipExecSplit => "tooltip.exec_split",

        // Settings tab
        SettingsTabLabel => "settings.tab_label",
        SettingsSecRuntimes => "settings.sec_runtimes",
        SettingsSecExec => "settings.sec_exec",
        SettingsSecDiscovery => "settings.sec_discovery",
        SettingsBadgeAvailable => "settings.badge_available",
        SettingsBadgeMissing => "settings.badge_missing",
        SettingsBadgeError => "settings.badge_error",
        SettingsRefreshNow => "settings.refresh_now",
        SettingsDefaultShellTitle => "settings.default_shell_title",
        SettingsLogTailTitle => "settings.log_tail_title",
        SettingsLogTimestampsTitle => "settings.log_timestamps_title",
        SettingsAutoRefreshTitle => "settings.auto_refresh_title",
        SettingsAutoRefreshOff => "settings.auto_refresh_off",
        SettingsShowStoppedTitle => "settings.show_stopped_title",
        SettingsAllNamespacesTitle => "settings.all_namespaces_title",
        SettingsRemoteDiscoveryTitle => "settings.remote_discovery_title",
        SettingsFollowRemoteTitle => "settings.follow_remote_title",
        MenuOpenContainers => "menu.open_containers",
        MenuOpenContainersDesc => "menu.open_containers_desc",

        // Lifecycle, inspect, stats & port-forward actions
        ActionStart => "action.start",
        ActionStop => "action.stop",
        ActionRestart => "action.restart",
        ActionRemove => "action.remove",
        ActionDeletePod => "action.delete_pod",
        ActionInspect => "action.inspect",
        ActionStats => "action.stats",
        ActionPorts => "action.ports",
        ActionPortForward => "action.port_forward",
        ActionOpenBrowser => "action.open_browser",
        ActionCopyUrl => "action.copy_url",
        ActionCopyAddress => "action.copy_address",
        ActionCopyJson => "action.copy_json",
        ActionStartForward => "action.start_forward",
        ActionStopForward => "action.stop_forward",
        ActionWorking => "action.working",

        // Action & operation feedback banners
        FeedbackStarted => "feedback.started" (fn feedback_started(name)),
        FeedbackStopped => "feedback.stopped" (fn feedback_stopped(name)),
        FeedbackRestarted => "feedback.restarted" (fn feedback_restarted(name)),
        FeedbackRemoved => "feedback.removed" (fn feedback_removed(name)),
        FeedbackDeletedPod => "feedback.deleted_pod" (fn feedback_deleted_pod(name)),
        FeedbackActionFailed => "feedback.action_failed" (fn feedback_action_failed(action, name, error)),
        FeedbackCopied => "feedback.copied" (fn feedback_copied(value)),
        FeedbackCopiedInspectJson => "feedback.copied_inspect_json",
        FeedbackBrowserFailed => "feedback.browser_failed" (fn feedback_browser_failed(error)),
        FeedbackForwardStarted => "feedback.forward_started" (fn feedback_forward_started(local, remote)),
        FeedbackForwardStopped => "feedback.forward_stopped" (fn feedback_forward_stopped(pod)),
        FeedbackForwardStoppedAll => "feedback.forward_stopped_all" (fn feedback_forward_stopped_all(count)),
        FeedbackForwardFailed => "feedback.forward_failed" (fn feedback_forward_failed(error)),

        // Remove confirmation modal
        RemoveModalTitleContainer => "remove_modal.title_container",
        RemoveModalTitlePod => "remove_modal.title_pod",
        RemoveModalWarnContainer => "remove_modal.warn_container" (fn remove_modal_warn_container(name)),
        RemoveModalWarnPod => "remove_modal.warn_pod" (fn remove_modal_warn_pod(name, namespace)),
        RemoveModalForceLabel => "remove_modal.force_label",
        RemoveModalForcePodLabel => "remove_modal.force_pod_label",
        RemoveModalTargetLabel => "remove_modal.target_label",
        RemoveModalRuntimeLabel => "remove_modal.runtime_label",
        RemoveModalScopeLabel => "remove_modal.scope_label",
        RemoveModalStateLabel => "remove_modal.state_label",

        // Inspect modal
        InspectModalTitle => "inspect_modal.title" (fn inspect_modal_title(name)),
        InspectSearchPlaceholder => "inspect_modal.search_placeholder",
        InspectLoading => "inspect_modal.loading",
        InspectTruncatedBanner => "inspect_modal.truncated_banner" (fn inspect_truncated_banner(mb)),
        InspectLinesCount => "inspect_modal.lines_count" (fn inspect_lines_count(matched, total)),
        InspectRenderCapped => "inspect_modal.render_capped" (fn inspect_render_capped(shown, total)),
        InspectNoMatches => "inspect_modal.no_matches",
        InspectMetaImage => "inspect_modal.meta_image",
        InspectMetaStatus => "inspect_modal.meta_status",
        InspectMetaIp => "inspect_modal.meta_ip",
        InspectMetaCreated => "inspect_modal.meta_created",
        InspectMetaRestarts => "inspect_modal.meta_restarts",
        InspectMetaEnvMounts => "inspect_modal.meta_env_mounts" (fn inspect_meta_env_mounts(env, mounts)),

        // Live stats modal
        StatsModalTitle => "stats_modal.title" (fn stats_modal_title(name)),
        StatsLiveBadge => "stats_modal.live_badge",
        StatsLoading => "stats_modal.loading",
        StatsCpuLabel => "stats_modal.cpu_label",
        StatsMemoryLabel => "stats_modal.memory_label",
        StatsNetIoLabel => "stats_modal.net_io_label",
        StatsBlockIoLabel => "stats_modal.block_io_label",
        StatsPidsLabel => "stats_modal.pids_label",
        StatsKubeHint => "stats_modal.kube_hint",
        StatsPollingStoppedHint => "stats_modal.polling_stopped_hint",

        // Published ports & kubectl port-forward modal
        PortsModalTitle => "ports_modal.title" (fn ports_modal_title(name)),
        PortForwardModalTitle => "port_forward.title" (fn port_forward_title(name)),
        PortsEmpty => "ports_modal.empty",
        PortsPublishedHeader => "ports_modal.published_header",
        PortForwardActiveHeader => "port_forward.active_header",
        PortForwardNewHeader => "port_forward.new_header",
        PortForwardLocalPort => "port_forward.local_port",
        PortForwardRemotePort => "port_forward.remote_port",
        PortForwardLocalPlaceholder => "port_forward.local_placeholder",
        PortForwardRemotePlaceholder => "port_forward.remote_placeholder",
        PortForwardStateStarting => "port_forward.state_starting",
        PortForwardStateActive => "port_forward.state_active",
        PortForwardStateFailed => "port_forward.state_failed",
        PortForwardStateStopped => "port_forward.state_stopped",
        PortForwardNoActive => "port_forward.no_active",
        PortForwardRemoteUnsupported => "port_forward.remote_unsupported",
        PortForwardInvalidRemotePort => "port_forward.invalid_remote_port",
        PortForwardInvalidLocalPort => "port_forward.invalid_local_port",
        PortForwardStartupTimeout => "port_forward.startup_timeout" (fn port_forward_startup_timeout(secs)),
        PortForwardStartupTimeoutDetail => "port_forward.startup_timeout_detail" (fn port_forward_startup_timeout_detail(secs, detail)),
        PortForwardErrKubectlMissing => "port_forward.err_kubectl_missing" (fn port_forward_err_kubectl_missing(binary)),
        UrlErrEmpty => "url.err_empty",
        UrlErrScheme => "url.err_scheme",
        UrlErrInvalidChars => "url.err_invalid_chars",
        UrlErrInvalidAuthority => "url.err_invalid_authority",
        ErrBinaryMissing => "error.binary_missing" (fn err_binary_missing(binary)),
        ErrCommandTimeout => "error.command_timeout" (fn err_command_timeout(command, secs)),
        ErrRemoteRunnerUnavailable => "error.remote_runner_unavailable",
        ErrRemoteSessionDisconnected => "error.remote_session_disconnected",
        ErrPodLifecycleUnsupported => "error.pod_lifecycle_unsupported" (fn err_pod_lifecycle_unsupported(action)),
        SidebarActiveForwardsTitle => "sidebar.active_forwards_title",
        SidebarStopAllForwards => "sidebar.stop_all_forwards",
    }
}

pawsh_core::define_catalog! {
    /// Command-palette translation catalog for `"pawsh.containers"` (`cmd.*` namespace).
    pub catalog ContainersCmdKey (namespace = "cmd", catalog = "cmd") {
        CategoryContainers => "category.containers",
        ToggleSidebarTitle => "pawsh.containers.toggle_sidebar.title",
        ToggleSidebarDesc => "pawsh.containers.toggle_sidebar.desc",
        RefreshTitle => "pawsh.containers.refresh.title",
        RefreshDesc => "pawsh.containers.refresh.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = ContainersKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = ContainersKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = ContainersCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = ContainersCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(ContainersKey::BUNDLES, ContainersCmdKey::BUNDLES);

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
