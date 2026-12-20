//! Complete 1:1 English (`en`) and Simplified Chinese (`zh-CN`) localization bundles for
//! `pawsh.ssh_tunnels`.

use pawsh_core::{Locale, TranslationBundle};

pub const SSH_TUNNELS_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "",
    Locale::En,
    &[
        // Commands & titles
        ("ssh_tunnels.title", "SSH Tunnels"),
        (
            "ssh_tunnels.subtitle",
            "Local (-L), Remote (-R), and Dynamic SOCKS5 (-D) port forwarding",
        ),
        ("ssh_tunnels.settings_tab", "SSH Tunnels"),
        ("cmd.pawsh.ssh_tunnels.open.title", "Open SSH Tunnels"),
        (
            "cmd.pawsh.ssh_tunnels.open.desc",
            "Manage Local (-L), Remote (-R), and Dynamic SOCKS5 (-D) port forwards",
        ),
        (
            "cmd.pawsh.ssh_tunnels.stop_all.title",
            "Stop All SSH Tunnels",
        ),
        (
            "cmd.pawsh.ssh_tunnels.stop_all.desc",
            "Stop every active SSH port-forwarding tunnel",
        ),
        (
            "cmd.pawsh.ssh_tunnels.import_config.title",
            "Import Tunnels from ~/.ssh/config",
        ),
        (
            "cmd.pawsh.ssh_tunnels.import_config.desc",
            "Import LocalForward, RemoteForward, and DynamicForward rules",
        ),
        ("cmd.category.network", "Network"),
        // KPIs
        ("ssh_tunnels.kpi.active", "Active"),
        ("ssh_tunnels.kpi.total", "Configured"),
        ("ssh_tunnels.kpi.upload", "Upload (TX)"),
        ("ssh_tunnels.kpi.download", "Download (RX)"),
        ("ssh_tunnels.kpi.connections", "Connections"),
        ("ssh_tunnels.kpi.conflicts", "{count} port conflict(s)"),
        // Filters
        ("ssh_tunnels.filter.all", "All"),
        ("ssh_tunnels.filter.local", "Local -L"),
        ("ssh_tunnels.filter.remote", "Remote -R"),
        ("ssh_tunnels.filter.dynamic", "Dynamic -D"),
        ("ssh_tunnels.filter.active", "Active"),
        // Toolbar & card actions
        ("ssh_tunnels.action.new", "New Tunnel"),
        ("ssh_tunnels.action.import", "Import ~/.ssh/config"),
        ("ssh_tunnels.action.stop_all", "Stop All"),
        ("ssh_tunnels.action.reprobe", "Check Ports"),
        ("ssh_tunnels.action.enable", "Enable"),
        ("ssh_tunnels.action.disable", "Disable"),
        ("ssh_tunnels.action.edit", "Edit"),
        ("ssh_tunnels.action.delete", "Delete"),
        ("ssh_tunnels.action.save", "Save Tunnel"),
        ("ssh_tunnels.action.cancel", "Cancel"),
        ("ssh_tunnels.action.switch_port", "Switch to :{port}"),
        ("ssh_tunnels.action.open_page", "Open SSH Tunnels Page"),
        // Statuses
        ("ssh_tunnels.status.stopped", "Stopped"),
        ("ssh_tunnels.status.starting", "Starting…"),
        ("ssh_tunnels.status.active", "Active"),
        ("ssh_tunnels.status.active_port", "Active :{port}"),
        ("ssh_tunnels.status.reconnecting", "Reconnecting…"),
        ("ssh_tunnels.status.error", "Error"),
        // Badges & metadata
        ("ssh_tunnels.badge.live_session", "Live Session"),
        ("ssh_tunnels.badge.standalone", "Standalone"),
        ("ssh_tunnels.badge.auto_start", "Auto-start"),
        ("ssh_tunnels.badge.unassigned_host", "No SSH Host"),
        ("ssh_tunnels.stats.tx", "TX"),
        ("ssh_tunnels.stats.rx", "RX"),
        ("ssh_tunnels.stats.conns", "Conns"),
        ("ssh_tunnels.stats.failed", "Failed"),
        ("ssh_tunnels.conflict.title", "Local Port Conflict"),
        // Form fields
        ("ssh_tunnels.form.title_new", "New SSH Tunnel"),
        ("ssh_tunnels.form.title_edit", "Edit SSH Tunnel"),
        ("ssh_tunnels.form.mode", "Forwarding Mode"),
        ("ssh_tunnels.form.name", "Tunnel Name"),
        ("ssh_tunnels.form.name_placeholder", "e.g. Prod PostgreSQL"),
        ("ssh_tunnels.form.host_profile", "SSH Host Profile"),
        (
            "ssh_tunnels.form.no_hosts",
            "No SSH profiles discovered yet. Add one in the SSH sidebar or ~/.ssh/config.",
        ),
        ("ssh_tunnels.form.bind_host", "Local Bind Host"),
        ("ssh_tunnels.form.local_port", "Local Port"),
        ("ssh_tunnels.form.remote_bind_host", "Remote Bind Host"),
        ("ssh_tunnels.form.remote_port", "Remote Port (0 = auto)"),
        ("ssh_tunnels.form.target_host", "Target Host"),
        ("ssh_tunnels.form.target_port", "Target Port"),
        ("ssh_tunnels.form.local_target_host", "Local Target Host"),
        ("ssh_tunnels.form.local_target_port", "Local Target Port"),
        ("ssh_tunnels.form.notes", "Notes (optional)"),
        (
            "ssh_tunnels.form.auto_start",
            "Auto-start when SSH session connects",
        ),
        (
            "ssh_tunnels.form.auto_start_desc",
            "Automatically start this tunnel whenever its host connects",
        ),
        // Validation & notices
        (
            "ssh_tunnels.err.name_required",
            "Tunnel name cannot be empty.",
        ),
        (
            "ssh_tunnels.err.host_required",
            "Please select an SSH host profile.",
        ),
        (
            "ssh_tunnels.err.invalid_local_port",
            "Local port must be between 0 and 65535.",
        ),
        (
            "ssh_tunnels.err.invalid_target_host",
            "Target host cannot be empty.",
        ),
        (
            "ssh_tunnels.err.invalid_target_port",
            "Target port must be between 1 and 65535.",
        ),
        (
            "ssh_tunnels.err.profile_missing",
            "Matching SSH host profile not found.",
        ),
        (
            "ssh_tunnels.notice.imported",
            "Imported {count} tunnel(s) from SSH config & profiles.",
        ),
        (
            "ssh_tunnels.notice.import_none",
            "No new port forwards found in ~/.ssh/config or saved SSH profiles.",
        ),
        (
            "ssh_tunnels.notice.port_switched",
            "Switched tunnel port to :{port}.",
        ),
        (
            "ssh_tunnels.notice.stopped_all",
            "Stopped all active SSH tunnels.",
        ),
        // Empty states
        ("ssh_tunnels.empty.title", "No SSH Tunnels Configured"),
        (
            "ssh_tunnels.empty.desc",
            "Create a Local (-L), Remote (-R), or Dynamic SOCKS5 (-D) tunnel, or import existing forwards from ~/.ssh/config.",
        ),
        (
            "ssh_tunnels.empty.filtered",
            "No tunnels match the selected filter.",
        ),
        // Status bar & settings
        ("ssh_tunnels.status_bar.active", "Tunnels: {count}"),
        ("ssh_tunnels.status_bar.idle", "Tunnels"),
        ("ssh_tunnels.settings.section_behavior", "Tunnel Behavior"),
        (
            "ssh_tunnels.settings.auto_start_title",
            "Auto-start Host Tunnels",
        ),
        (
            "ssh_tunnels.settings.auto_start_desc",
            "Automatically start auto-start tunnels when their matching SSH session connects",
        ),
        (
            "ssh_tunnels.settings.conflict_title",
            "Proactive Port Conflict Detection",
        ),
        (
            "ssh_tunnels.settings.conflict_desc",
            "Check local listening ports for -L and -D tunnels and suggest nearby free ports",
        ),
        (
            "ssh_tunnels.settings.status_bar_title",
            "Show Status Bar Indicator",
        ),
        (
            "ssh_tunnels.settings.status_bar_desc",
            "Display active tunnel count and live throughput in the bottom status bar",
        ),
        (
            "ssh_tunnels.settings.refresh_title",
            "Traffic Sampler Interval",
        ),
        ("ssh_tunnels.tooltip.close", "Close"),
    ],
);

pub const SSH_TUNNELS_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "",
    Locale::ZhCn,
    &[
        // Commands & titles
        ("ssh_tunnels.title", "SSH 隧道"),
        (
            "ssh_tunnels.subtitle",
            "本地 (-L)、远程 (-R) 与动态 SOCKS5 (-D) 端口转发",
        ),
        ("ssh_tunnels.settings_tab", "SSH 隧道"),
        ("cmd.pawsh.ssh_tunnels.open.title", "打开 SSH 隧道"),
        (
            "cmd.pawsh.ssh_tunnels.open.desc",
            "管理本地 (-L)、远程 (-R) 与动态 SOCKS5 (-D) 端口转发",
        ),
        ("cmd.pawsh.ssh_tunnels.stop_all.title", "停止所有 SSH 隧道"),
        (
            "cmd.pawsh.ssh_tunnels.stop_all.desc",
            "停止当前全部活跃的 SSH 端口转发隧道",
        ),
        (
            "cmd.pawsh.ssh_tunnels.import_config.title",
            "从 ~/.ssh/config 导入隧道",
        ),
        (
            "cmd.pawsh.ssh_tunnels.import_config.desc",
            "导入 LocalForward、RemoteForward 与 DynamicForward 规则",
        ),
        ("cmd.category.network", "网络"),
        // KPIs
        ("ssh_tunnels.kpi.active", "运行中"),
        ("ssh_tunnels.kpi.total", "已配置"),
        ("ssh_tunnels.kpi.upload", "上传速率 (TX)"),
        ("ssh_tunnels.kpi.download", "下载速率 (RX)"),
        ("ssh_tunnels.kpi.connections", "活跃连接"),
        ("ssh_tunnels.kpi.conflicts", "{count} 个端口冲突"),
        // Filters
        ("ssh_tunnels.filter.all", "全部"),
        ("ssh_tunnels.filter.local", "本地 -L"),
        ("ssh_tunnels.filter.remote", "远程 -R"),
        ("ssh_tunnels.filter.dynamic", "动态 -D"),
        ("ssh_tunnels.filter.active", "运行中"),
        // Toolbar & card actions
        ("ssh_tunnels.action.new", "新建隧道"),
        ("ssh_tunnels.action.import", "导入 ~/.ssh/config"),
        ("ssh_tunnels.action.stop_all", "全部停止"),
        ("ssh_tunnels.action.reprobe", "检测端口"),
        ("ssh_tunnels.action.enable", "启用"),
        ("ssh_tunnels.action.disable", "停用"),
        ("ssh_tunnels.action.edit", "编辑"),
        ("ssh_tunnels.action.delete", "删除"),
        ("ssh_tunnels.action.save", "保存隧道"),
        ("ssh_tunnels.action.cancel", "取消"),
        ("ssh_tunnels.action.switch_port", "切换至 :{port}"),
        ("ssh_tunnels.action.open_page", "打开 SSH 隧道页面"),
        // Statuses
        ("ssh_tunnels.status.stopped", "已停止"),
        ("ssh_tunnels.status.starting", "启动中…"),
        ("ssh_tunnels.status.active", "运行中"),
        ("ssh_tunnels.status.active_port", "运行中 :{port}"),
        ("ssh_tunnels.status.reconnecting", "重连中…"),
        ("ssh_tunnels.status.error", "异常"),
        // Badges & metadata
        ("ssh_tunnels.badge.live_session", "复用活跃会话"),
        ("ssh_tunnels.badge.standalone", "独立连接"),
        ("ssh_tunnels.badge.auto_start", "自动启动"),
        ("ssh_tunnels.badge.unassigned_host", "未绑定主机"),
        ("ssh_tunnels.stats.tx", "发送"),
        ("ssh_tunnels.stats.rx", "接收"),
        ("ssh_tunnels.stats.conns", "连接数"),
        ("ssh_tunnels.stats.failed", "失败"),
        ("ssh_tunnels.conflict.title", "本地端口冲突"),
        // Form fields
        ("ssh_tunnels.form.title_new", "新建 SSH 隧道"),
        ("ssh_tunnels.form.title_edit", "编辑 SSH 隧道"),
        ("ssh_tunnels.form.mode", "转发模式"),
        ("ssh_tunnels.form.name", "隧道名称"),
        (
            "ssh_tunnels.form.name_placeholder",
            "例如：生产环境 PostgreSQL",
        ),
        ("ssh_tunnels.form.host_profile", "SSH 主机配置"),
        (
            "ssh_tunnels.form.no_hosts",
            "尚未发现 SSH 主机，请在 SSH 侧边栏或 ~/.ssh/config 中添加。",
        ),
        ("ssh_tunnels.form.bind_host", "本地绑定地址"),
        ("ssh_tunnels.form.local_port", "本地端口"),
        ("ssh_tunnels.form.remote_bind_host", "远程绑定地址"),
        ("ssh_tunnels.form.remote_port", "远程端口 (0 = 自动分配)"),
        ("ssh_tunnels.form.target_host", "目标主机"),
        ("ssh_tunnels.form.target_port", "目标端口"),
        ("ssh_tunnels.form.local_target_host", "本地目标主机"),
        ("ssh_tunnels.form.local_target_port", "本地目标端口"),
        ("ssh_tunnels.form.notes", "备注（可选）"),
        ("ssh_tunnels.form.auto_start", "SSH 会话连接时自动启动"),
        (
            "ssh_tunnels.form.auto_start_desc",
            "每当对应主机建立连接时自动开启此隧道",
        ),
        // Validation & notices
        ("ssh_tunnels.err.name_required", "隧道名称不能为空。"),
        ("ssh_tunnels.err.host_required", "请选择一个 SSH 主机配置。"),
        (
            "ssh_tunnels.err.invalid_local_port",
            "本地端口必须在 0 到 65535 之间。",
        ),
        ("ssh_tunnels.err.invalid_target_host", "目标主机不能为空。"),
        (
            "ssh_tunnels.err.invalid_target_port",
            "目标端口必须在 1 到 65535 之间。",
        ),
        (
            "ssh_tunnels.err.profile_missing",
            "未找到匹配的 SSH 主机配置。",
        ),
        (
            "ssh_tunnels.notice.imported",
            "已从 SSH 配置导入 {count} 条隧道。",
        ),
        (
            "ssh_tunnels.notice.import_none",
            "在 ~/.ssh/config 和已保存主机中未发现新的端口转发规则。",
        ),
        (
            "ssh_tunnels.notice.port_switched",
            "已将隧道端口切换至 :{port}。",
        ),
        (
            "ssh_tunnels.notice.stopped_all",
            "已停止全部活跃的 SSH 隧道。",
        ),
        // Empty states
        ("ssh_tunnels.empty.title", "尚未配置 SSH 隧道"),
        (
            "ssh_tunnels.empty.desc",
            "创建本地 (-L)、远程 (-R) 或动态 SOCKS5 (-D) 隧道，或从 ~/.ssh/config 一键导入。",
        ),
        (
            "ssh_tunnels.empty.filtered",
            "当前筛选条件下没有匹配的隧道。",
        ),
        // Status bar & settings
        ("ssh_tunnels.status_bar.active", "隧道: {count}"),
        ("ssh_tunnels.status_bar.idle", "隧道"),
        ("ssh_tunnels.settings.section_behavior", "隧道行为"),
        (
            "ssh_tunnels.settings.auto_start_title",
            "连接时自动启动隧道",
        ),
        (
            "ssh_tunnels.settings.auto_start_desc",
            "当对应 SSH 会话建立连接时自动开启标记为自动启动的隧道",
        ),
        (
            "ssh_tunnels.settings.conflict_title",
            "本地端口冲突主动检测",
        ),
        (
            "ssh_tunnels.settings.conflict_desc",
            "自动检测 -L 与 -D 本地监听端口占用并提供可用端口建议",
        ),
        (
            "ssh_tunnels.settings.status_bar_title",
            "显示状态栏隧道指示器",
        ),
        (
            "ssh_tunnels.settings.status_bar_desc",
            "在底部状态栏展示活跃隧道数与实时吞吐速率",
        ),
        ("ssh_tunnels.settings.refresh_title", "流量统计采样间隔"),
        ("ssh_tunnels.tooltip.close", "关闭"),
    ],
);

pub const SSH_TUNNELS_BUNDLES: &[TranslationBundle] =
    &[SSH_TUNNELS_BUNDLE_EN, SSH_TUNNELS_BUNDLE_ZH_CN];
