//! Compile-time checked bilingual (`en` + `zh-CN`) translation catalogs for
//! `pawsh.ssh_tunnels`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI & message translation keys (`ssh_tunnels.*` namespace).
    pub catalog SshTunnelsKey (namespace = "ssh_tunnels") {
        // Titles & settings tab
        Title => "title" {
            en: "SSH Tunnels",
            zh_cn: "SSH 隧道",
        },
        SettingsTab => "settings_tab" {
            en: "SSH Tunnels",
            zh_cn: "SSH 隧道",
        },

        // KPIs
        KpiActive => "kpi.active" {
            en: "Active",
            zh_cn: "运行中",
        },
        KpiTotal => "kpi.total" {
            en: "Configured",
            zh_cn: "已配置",
        },
        KpiUpload => "kpi.upload" {
            en: "Upload (TX)",
            zh_cn: "上传速率 (TX)",
        },
        KpiDownload => "kpi.download" {
            en: "Download (RX)",
            zh_cn: "下载速率 (RX)",
        },
        KpiConnections => "kpi.connections" {
            en: "Connections",
            zh_cn: "活跃连接",
        },
        KpiConflicts => "kpi.conflicts" (fn kpi_conflicts(count)) {
            en: "{count, plural, one {# port conflict} other {# port conflicts}}",
            zh_cn: "{count} 个端口冲突",
        },

        // Filters
        FilterAll => "filter.all" {
            en: "All",
            zh_cn: "全部",
        },
        FilterLocal => "filter.local" {
            en: "Local -L",
            zh_cn: "本地 -L",
        },
        FilterRemote => "filter.remote" {
            en: "Remote -R",
            zh_cn: "远程 -R",
        },
        FilterDynamic => "filter.dynamic" {
            en: "Dynamic -D",
            zh_cn: "动态 -D",
        },
        FilterActive => "filter.active" {
            en: "Active",
            zh_cn: "运行中",
        },

        // Toolbar & card actions
        ActionNew => "action.new" {
            en: "New Tunnel",
            zh_cn: "新建隧道",
        },
        ActionImport => "action.import" {
            en: "Import ~/.ssh/config",
            zh_cn: "导入 ~/.ssh/config",
        },
        ActionStopAll => "action.stop_all" {
            en: "Stop All",
            zh_cn: "全部停止",
        },
        ActionReprobe => "action.reprobe" {
            en: "Check Ports",
            zh_cn: "检测端口",
        },
        ActionEnable => "action.enable" {
            en: "Enable",
            zh_cn: "启用",
        },
        ActionDisable => "action.disable" {
            en: "Disable",
            zh_cn: "停用",
        },
        ActionEdit => "action.edit" {
            en: "Edit",
            zh_cn: "编辑",
        },
        ActionDelete => "action.delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        ActionSave => "action.save" {
            en: "Save Tunnel",
            zh_cn: "保存隧道",
        },
        ActionCancel => "action.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ActionSwitchPort => "action.switch_port" (fn action_switch_port(port)) {
            en: "Switch to :{port}",
            zh_cn: "切换至 :{port}",
        },
        ActionOpenPage => "action.open_page" {
            en: "Open SSH Tunnels Page",
            zh_cn: "打开 SSH 隧道页面",
        },

        // Statuses
        StatusStopped => "status.stopped" {
            en: "Stopped",
            zh_cn: "已停止",
        },
        StatusStarting => "status.starting" {
            en: "Starting…",
            zh_cn: "启动中…",
        },
        StatusActive => "status.active" {
            en: "Active",
            zh_cn: "运行中",
        },
        StatusActivePort => "status.active_port" (fn status_active_port(port)) {
            en: "Active :{port}",
            zh_cn: "运行中 :{port}",
        },
        StatusReconnecting => "status.reconnecting" {
            en: "Reconnecting…",
            zh_cn: "重连中…",
        },
        StatusError => "status.error" {
            en: "Error",
            zh_cn: "异常",
        },

        // Badges & metadata
        BadgeLiveSession => "badge.live_session" {
            en: "Live Session",
            zh_cn: "复用活跃会话",
        },
        BadgeStandalone => "badge.standalone" {
            en: "Standalone",
            zh_cn: "独立连接",
        },
        BadgeAutoStart => "badge.auto_start" {
            en: "Auto-start",
            zh_cn: "自动启动",
        },
        BadgeUnassignedHost => "badge.unassigned_host" {
            en: "No SSH Host",
            zh_cn: "未绑定主机",
        },
        StatsTx => "stats.tx" {
            en: "TX",
            zh_cn: "发送",
        },
        StatsRx => "stats.rx" {
            en: "RX",
            zh_cn: "接收",
        },
        StatsConns => "stats.conns" {
            en: "Conns",
            zh_cn: "连接数",
        },
        StatsFailed => "stats.failed" {
            en: "Failed",
            zh_cn: "失败",
        },
        ConflictTitle => "conflict.title" {
            en: "Local Port Conflict",
            zh_cn: "本地端口冲突",
        },

        // Form fields
        FormTitleNew => "form.title_new" {
            en: "New SSH Tunnel",
            zh_cn: "新建 SSH 隧道",
        },
        FormTitleEdit => "form.title_edit" {
            en: "Edit SSH Tunnel",
            zh_cn: "编辑 SSH 隧道",
        },
        FormMode => "form.mode" {
            en: "Forwarding Mode",
            zh_cn: "转发模式",
        },
        FormName => "form.name" {
            en: "Tunnel Name",
            zh_cn: "隧道名称",
        },
        FormNamePlaceholder => "form.name_placeholder" {
            en: "e.g. Prod PostgreSQL",
            zh_cn: "例如：生产环境 PostgreSQL",
        },
        FormHostProfile => "form.host_profile" {
            en: "SSH Host Profile",
            zh_cn: "SSH 主机配置",
        },
        FormNoHosts => "form.no_hosts" {
            en: "No SSH profiles discovered yet. Add one in the SSH sidebar or ~/.ssh/config.",
            zh_cn: "尚未发现 SSH 主机，请在 SSH 侧边栏或 ~/.ssh/config 中添加。",
        },
        FormBindHost => "form.bind_host" {
            en: "Local Bind Host",
            zh_cn: "本地绑定地址",
        },
        FormLocalPort => "form.local_port" {
            en: "Local Port",
            zh_cn: "本地端口",
        },
        FormRemoteBindHost => "form.remote_bind_host" {
            en: "Remote Bind Host",
            zh_cn: "远程绑定地址",
        },
        FormRemotePort => "form.remote_port" {
            en: "Remote Port (0 = auto)",
            zh_cn: "远程端口 (0 = 自动分配)",
        },
        FormTargetHost => "form.target_host" {
            en: "Target Host",
            zh_cn: "目标主机",
        },
        FormTargetPort => "form.target_port" {
            en: "Target Port",
            zh_cn: "目标端口",
        },
        FormLocalTargetHost => "form.local_target_host" {
            en: "Local Target Host",
            zh_cn: "本地目标主机",
        },
        FormLocalTargetPort => "form.local_target_port" {
            en: "Local Target Port",
            zh_cn: "本地目标端口",
        },
        FormNotes => "form.notes" {
            en: "Notes (optional)",
            zh_cn: "备注（可选）",
        },
        FormAutoStart => "form.auto_start" {
            en: "Auto-start when SSH session connects",
            zh_cn: "SSH 会话连接时自动启动",
        },

        // Validation & notices
        ErrNameRequired => "err.name_required" {
            en: "Tunnel name cannot be empty.",
            zh_cn: "隧道名称不能为空。",
        },
        ErrHostRequired => "err.host_required" {
            en: "Please select an SSH host profile.",
            zh_cn: "请选择一个 SSH 主机配置。",
        },
        ErrInvalidLocalPort => "err.invalid_local_port" {
            en: "Local port must be between 0 and 65535.",
            zh_cn: "本地端口必须在 0 到 65535 之间。",
        },
        ErrInvalidTargetHost => "err.invalid_target_host" {
            en: "Target host cannot be empty.",
            zh_cn: "目标主机不能为空。",
        },
        ErrInvalidTargetPort => "err.invalid_target_port" {
            en: "Target port must be between 1 and 65535.",
            zh_cn: "目标端口必须在 1 到 65535 之间。",
        },
        ErrProfileMissing => "err.profile_missing" {
            en: "Matching SSH host profile not found.",
            zh_cn: "未找到匹配的 SSH 主机配置。",
        },
        NoticeImported => "notice.imported" (fn notice_imported(count)) {
            en: "Imported {count, plural, one {# tunnel} other {# tunnels}} from SSH config & profiles.",
            zh_cn: "已从 SSH 配置导入 {count} 条隧道。",
        },
        NoticeImportNone => "notice.import_none" {
            en: "No new port forwards found in ~/.ssh/config or saved SSH profiles.",
            zh_cn: "在 ~/.ssh/config 和已保存主机中未发现新的端口转发规则。",
        },
        NoticePortSwitched => "notice.port_switched" (fn notice_port_switched(port)) {
            en: "Switched tunnel port to :{port}.",
            zh_cn: "已将隧道端口切换至 :{port}。",
        },
        NoticeStoppedAll => "notice.stopped_all" {
            en: "Stopped all active SSH tunnels.",
            zh_cn: "已停止全部活跃的 SSH 隧道。",
        },

        // Empty states
        EmptyTitle => "empty.title" {
            en: "No SSH Tunnels Configured",
            zh_cn: "尚未配置 SSH 隧道",
        },
        EmptyFiltered => "empty.filtered" {
            en: "No tunnels match the selected filter.",
            zh_cn: "当前筛选条件下没有匹配的隧道。",
        },

        // Status bar & settings
        StatusBarActive => "status_bar.active" (fn status_bar_active(count)) {
            en: "Tunnels: {count}",
            zh_cn: "隧道: {count}",
        },
        StatusBarIdle => "status_bar.idle" {
            en: "Tunnels",
            zh_cn: "隧道",
        },
        SettingsSectionBehavior => "settings.section_behavior" {
            en: "Tunnel Behavior",
            zh_cn: "隧道行为",
        },
        SettingsAutoStartTitle => "settings.auto_start_title" {
            en: "Auto-start Host Tunnels",
            zh_cn: "连接时自动启动隧道",
        },
        SettingsConflictTitle => "settings.conflict_title" {
            en: "Port Conflict Detection",
            zh_cn: "端口冲突检测",
        },
        SettingsConflictDesc => "settings.conflict_desc" {
            en: "Suggest free ports for -L and -D tunnels",
            zh_cn: "为 -L 与 -D 隧道建议空闲端口",
        },
        SettingsStatusBarTitle => "settings.status_bar_title" {
            en: "Show Status Bar Indicator",
            zh_cn: "显示状态栏隧道指示器",
        },
        SettingsRefreshTitle => "settings.refresh_title" {
            en: "Traffic Sampler Interval",
            zh_cn: "流量统计采样间隔",
        },
        TooltipClose => "tooltip.close" {
            en: "Close",
            zh_cn: "关闭",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command palette & category translation keys (`cmd.*` namespace).
    pub catalog SshTunnelsCmdKey (namespace = "cmd") {
        OpenTitle => "pawsh.ssh_tunnels.open.title" {
            en: "Open SSH Tunnels",
            zh_cn: "打开 SSH 隧道",
        },
        OpenDesc => "pawsh.ssh_tunnels.open.desc" {
            en: "Manage Local (-L), Remote (-R), and Dynamic SOCKS5 (-D) port forwards",
            zh_cn: "管理本地 (-L)、远程 (-R) 与动态 SOCKS5 (-D) 端口转发",
        },
        StopAllTitle => "pawsh.ssh_tunnels.stop_all.title" {
            en: "Stop All SSH Tunnels",
            zh_cn: "停止所有 SSH 隧道",
        },
        StopAllDesc => "pawsh.ssh_tunnels.stop_all.desc" {
            en: "Stop every active SSH port-forwarding tunnel",
            zh_cn: "停止当前全部活跃的 SSH 端口转发隧道",
        },
        ImportConfigTitle => "pawsh.ssh_tunnels.import_config.title" {
            en: "Import Tunnels from ~/.ssh/config",
            zh_cn: "从 ~/.ssh/config 导入隧道",
        },
        ImportConfigDesc => "pawsh.ssh_tunnels.import_config.desc" {
            en: "Import LocalForward, RemoteForward, and DynamicForward rules",
            zh_cn: "导入 LocalForward、RemoteForward 与 DynamicForward 规则",
        },
        CategoryNetwork => "category.network" {
            en: "Network",
            zh_cn: "网络",
        },
    }
}

pub const SSH_TUNNELS_BUNDLE_EN: TranslationBundle = SshTunnelsKey::BUNDLE_EN;
pub const SSH_TUNNELS_BUNDLE_ZH_CN: TranslationBundle = SshTunnelsKey::BUNDLE_ZH_CN;

pub const SSH_TUNNELS_BUNDLES: &[TranslationBundle] = &[
    SshTunnelsKey::BUNDLE_EN,
    SshTunnelsKey::BUNDLE_ZH_CN,
    SshTunnelsCmdKey::BUNDLE_EN,
    SshTunnelsCmdKey::BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_pluralize_cleanly() {
        pawsh_core::assert_catalog_valid!(SshTunnelsKey);
        pawsh_core::assert_catalog_valid!(SshTunnelsCmdKey);

        assert_eq!(
            SshTunnelsKey::kpi_conflicts(1usize).format_static(Locale::En),
            "1 port conflict"
        );
        assert_eq!(
            SshTunnelsKey::kpi_conflicts(3usize).format_static(Locale::En),
            "3 port conflicts"
        );
        assert_eq!(
            SshTunnelsKey::notice_imported(1usize).format_static(Locale::En),
            "Imported 1 tunnel from SSH config & profiles."
        );
        assert_eq!(
            SshTunnelsKey::notice_imported(2usize).format_static(Locale::En),
            "Imported 2 tunnels from SSH config & profiles."
        );
    }
}
